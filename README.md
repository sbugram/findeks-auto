# Findeks Credit Score Automation (Rust)

Automated Findeks credit score retrieval rewritten in Rust, supporting both **Serverless Mode** (GitHub Actions + Upstash Redis REST API) and **Local Server Mode** (Axum HTTP webhook server + local-timezone cron scheduler + JSON persistence).

---

## 1. Overview & Architecture

The Rust binary (`findeks-auto`) and library crate share a unified W3C WebDriver automation pipeline (`thirtyfour`) abstracted behind an async `BrowserSession` trait and an `OtpProvider` trait:

1. **Serverless Mode (`findeks-auto serverless`)**
   - Clears any stale `findeks_otp` key in Upstash Redis (`GET /del/findeks_otp` with automatic `NOPERM` fallback to `GET /set/findeks_otp/consumed`).
   - Launches Chrome via `thirtyfour` (or connects to `WEBDRIVER_URL`) with anti-detection flags (`--headless=new`, `--lang=tr-TR`, `excludeSwitches: ["enable-automation"]`, CDP `navigator.webdriver` override).
   - Executes the 3-step Findeks login, polls Upstash Redis REST API (`GET /get/findeks_otp`) for the 6-digit SMS OTP (`\b\d{6}\b`), accepts the two mandatory legal agreements via JS click, and extracts the credit score and optional label.
   - Saves a PNG screenshot to `ERROR_SHOTS_DIR` (`./errorShots` by default) on failure and exits non-zero.

2. **Local Server Mode (`findeks-auto server`)**
   - Starts an `axum` HTTP webhook server (`GET /health`, `POST /api/webhook/otp`, `GET /api/otp-status`) backed by a race-free `OtpHub` (`tokio::sync::watch` + generation-scoped waiter state so OTPs arriving immediately after login are never dropped, while `/api/otp-status` remains consume-once).
   - Runs a local-timezone cron scheduler (`0 0 9 * * Tue` default; supports both 5-field POSIX like `0 9 * * 2` and 6/7-field cron) with an RAII `AtomicBool` overlap guard so slow runs never overlap.
   - Persists retrieved scores as `{ timestamp, score, label }` in a pretty-printed JSON array (`./data/results.json` default) and ensures `<results_dir>/screenshots/` exists for error screenshots.

---

## 2. Project Layout

```text
├── Cargo.toml                        # Rust manifest (findeks-auto)
├── Cargo.lock                        # Locked dependencies
├── REWRITE_PLAN.md                   # Technical rewrite plan & reconciliation notes
├── .env.example                      # Full environment variable reference
├── .github/workflows/findeks.yml     # GitHub Actions workflow (Rust Serverless)
└── src/
    ├── lib.rs                        # Library crate exports
    ├── main.rs                       # CLI entrypoint (clap: serverless | server)
    ├── config.rs                     # Env loading, validation, defaults, selector overrides
    ├── error.rs                      # Domain errors (thiserror)
    ├── otp.rs                        # Shared \b\d{6}\b extractor & OtpProvider trait
    ├── upstash.rs                    # Upstash Redis REST client
    ├── automation.rs                 # Unified Findeks login + credit score extraction flow
    ├── persistence.rs                # JSON array result saver + screenshots dir setup
    ├── scheduler.rs                  # Local-TZ cron scheduler + 5->6 normalization + overlap guard
    ├── browser/
    │   ├── mod.rs                    # Async BrowserSession trait, Selector, DomDiagnostics
    │   └── thirtyfour_driver.rs      # ThirtyfourSession WebDriver implementation
    ├── server/
    │   ├── mod.rs                    # Axum webhook router & graceful server lifecycle
    │   └── state.rs                  # Race-free OtpHub state
    └── modes/
        ├── mod.rs
        ├── serverless.rs             # Serverless runner
        └── local_server.rs           # Local server + scheduler runner
```

---

## 3. CLI Usage

```bash
# Run once using Upstash Redis OTP polling (Serverless Mode)
cargo run -- serverless
# or compiled binary:
findeks-auto serverless

# Start HTTP webhook server + local-timezone cron scheduler (Local Server Mode)
cargo run -- server
# or compiled binary:
findeks-auto server

# Alternative mode selection via flag or environment variable
findeks-auto --mode serverless
FINDEKS_MODE=server findeks-auto
```

Mode resolution priority:
1. Subcommand (`serverless` or `server`)
2. `--mode <serverless|server>`
3. `FINDEKS_MODE` environment variable (`serverless` or `server`)
4. `CI=true` defaults to `serverless` (otherwise prints CLI usage and exits with code `2`)

---

## 4. Environment Variables

Copy `.env.example` to `.env` and fill in your credentials.

| Variable | Required | Default | Description |
|---|---|---|---|
| `FINDEKS_TC` / `FINDEKS_TC_ID` | Yes | — | 11-digit T.C. Kimlik No (`FINDEKS_TC` takes precedence) |
| `FINDEKS_PASSWORD` | Yes | — | Findeks account password (non-whitespace) |
| `FINDEKS_LOGIN_URL` | No | `https://isube.findeks.com/ers/login.xhtml` | Findeks login URL |
| `UPSTASH_URL` | Serverless | — | Upstash Redis REST base URL |
| `UPSTASH_TOKEN` | Serverless | — | Upstash Redis REST Bearer token |
| `OTP_TIMEOUT_MS` | No | `180000` | Max OTP wait time (ms) in both modes |
| `OTP_POLL_INTERVAL_MS` | No | `5000` | Upstash polling interval (ms) |
| `WEBHOOK_HOST` | No | `0.0.0.0` | HTTP bind host in Local Server mode |
| `WEBHOOK_PORT` | No | `3000` | HTTP bind port (`0` binds an ephemeral port) |
| `CRON_SCHEDULE` | No | `0 0 9 * * Tue` | Cron expression (5-field POSIX or 6/7-field) in local TZ |
| `RESULTS_FILE` | No | `./data/results.json` | JSON output array path |
| `ERROR_SHOTS_DIR` | No | `./errorShots` (Serverless) / `<results_dir>/screenshots` (Local) | Error PNG output directory |
| `WEBDRIVER_URL` | No | — | External WebDriver URL (e.g. `http://127.0.0.1:9515`); if unset, `thirtyfour` manages ChromeDriver |
| `HEADLESS` | No | `true` | Run Chrome with `--headless=new` (`true`/`false`) |
| `FINDEKS_MODE` | No | — | Fallback mode when no subcommand/`--mode` is given (`serverless`/`server`) |
| `FINDEKS_SCORE_SELECTORS` | No | built-in list | Comma-separated CSS or `xpath:`/`//` selectors for score |
| `FINDEKS_SCORE_LABEL_SELECTORS` | No | built-in list | Comma-separated selectors for score label |
| `FINDEKS_PROCEED_SELECTORS` | No | built-in list | Comma-separated selectors for final proceed button |

---

## 5. Local Server HTTP Webhook API

- **`GET /health`** -> `200 OK`
  ```json
  { "status": "ok", "timestamp": "2026-12-02T22:50:00.123Z" }
  ```
- **`POST /api/webhook/otp`**
  - Request:
    ```json
    { "message": "Giriş şifreniz: 123456" }
    ```
  - Responses:
    - `200 OK`: `{"success": true, "otp": "123456", "message": "OTP extracted and forwarded."}`
    - `400 Bad Request` (invalid JSON, missing/non-string/empty `message`): `{"success": false, "message": "Invalid payload. Expected { \"message\": \"<SMS message string>\" }"}`
    - `422 Unprocessable Entity` (no 6-digit `\b\d{6}\b` match): `{"success": false, "message": "No 6-digit OTP found in the provided message string."}`
- **`GET /api/otp-status`** -> `200 OK` (consume-once without stealing from active automation)
  - Ready: `{"ready": true, "otp": "123456"}`
  - Empty: `{"ready": false, "otp": null}`

Test with `curl`:

```bash
curl -X POST http://localhost:3000/api/webhook/otp \
  -H "Content-Type: application/json" \
  -d '{"message":"Giriş şifreniz: 123456"}'
```

---

## 6. Build, Offline Tests & Platform Notes

### Offline Unit & Integration Tests

All unit and module tests run 100% offline using local mocks (`wiremock`, `MockBrowserSession`, `tower::ServiceExt::oneshot`, `tempfile`):

```bash
cargo check --offline --all-targets
cargo test --offline
cargo clippy --offline --all-targets -- -D warnings
cargo build --offline
```

### Windows (`x86_64-pc-windows-gnu`) Notes

- The project uses `native-tls` (Schannel on Windows, OpenSSL on Linux) so Windows builds do not require CMake or NASM for `aws-lc-rs`.
- With the GNU Rust toolchain (`x86_64-pc-windows-gnu`), ensure `RUSTUP_HOME`, `CARGO_HOME`, and WinLibs MinGW-w64 `bin` (`gcc.exe`, `dlltool.exe`, `as.exe`) are on `PATH`. Keep toolchain paths ASCII-only if possible.
- Loopback URLs (`127.0.0.1`, `localhost`, `[::1]`) automatically bypass system HTTP proxies (`.no_proxy()`) in both `UpstashClient` and `ThirtyfourSession`.

### Linux & GitHub Actions CI Notes

- `.github/workflows/findeks.yml` runs every Tuesday at `07:00 UTC` (`cron: '0 7 * * 2'`) and on `workflow_dispatch`.
- On `ubuntu-latest`, `pkg-config` and `libssl-dev` are installed for `native-tls` (OpenSSL), Chrome & ChromeDriver are installed via `browser-actions/setup-chrome@v1`, `cargo test --locked` runs as a fast offline gate, `chromedriver --port=9515` is started with readiness polling and `trap` cleanup, and `cargo run --release --locked -- serverless` executes with `WEBDRIVER_URL=http://127.0.0.1:9515`.
- On failure, screenshots in `errorShots/` are uploaded as the `findeks-error-shots` artifact.
