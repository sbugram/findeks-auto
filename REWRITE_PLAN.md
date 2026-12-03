# `findeks-auto` Rust Rewrite Plan & Migration Roadmap

> **Source Repository**: `c:\Users\Satuk Buğra\Documents\FindeksAuto`
> **Target Crate**: `findeks-auto` (single Rust package providing library `src/lib.rs` + CLI binary `src/main.rs`)
> **Integrity Mode**: `demo` — clean-room Rust implementation (no code copied from external open-source projects)
> **Toolchain Verified**: `rustc 1.100.1 (20ddd0171 2026-11-25)` (`x86_64-pc-windows-gnu`), `cargo 1.100.1`

---

## 1. Executive Summary & Goals

`findeks-auto` currently exists as a Node.js + WebdriverIO automation codebase supporting two distinct execution modes:
1. **Serverless Mode** (`npm test` -> `wdio run wdio.conf.js` -> `test/findeks.test.js`): runs on GitHub Actions every Tuesday at `07:00 UTC`, polling the Upstash Redis REST API (`utils/upstash.js`) for the 6-digit SMS OTP.
2. **Local Server Mode** (`node index.js`): starts an Express webhook server (`src/server/webhookServer.js`) and a weekly `node-cron` scheduler (`src/scheduler/scheduler.js`) targeting Tuesdays at `09:00` local time, persisting credit scores to `./data/results.json` (`src/utils/resultSaver.js`).

Inspection of the existing Node.js codebase revealed **17 concrete discrepancies and runtime defects** between the two modes—most critically that Local Server Mode (`src/automation/findeksAutomation.js`) was never updated after the April 2026 live DOM verification (`LoginPage.js` / `CreditScorePage.js`), omits mandatory login/score steps, fails with a `TypeError` on a nonexistent `dashboardPage.takeScreenshot('success')` call, lacks declared `express`/`node-cron` dependencies in `package.json`, and suffers from an `EventEmitter` OTP race condition.

### Rewrite Goals
- **Unified Core Automation**: Consolidate both modes into a single Rust crate (`findeks-auto`) executing one canonical, reconciled 3-step login + 4-step credit score flow (`FindeksAutomation`) parameterized over an OTP provider.
- **100% External Contract Parity**: Preserve environment variable names, Upstash Redis REST endpoints (`findeks_otp`, `NOPERM` fallback), Local Server HTTP webhook routes/payloads/status codes, cron cadence, JSON output schema (`{ timestamp, score, label }`), and GitHub Actions CI trigger/artifact behavior.
- **Resilience & Loud Failure**: Eliminate silent `null` score persistence, race-condition OTP drops, pre-validation browser launches, and non-W3C WebDriver selector syntax (`button*=...`), while handling unverified Tuesday final score selectors via ordered fallbacks, env overrides, `<canvas>` diagnostics, guaranteed PNG error screenshots, and guaranteed WebDriver session cleanup.
- **100% Offline Testability**: Abstract browser calls behind an async `BrowserSession` trait (`MockBrowserSession` for unit tests) and honor `WEBDRIVER_URL` so the compiled binary can be verified completely offline against local W3C WebDriver and Upstash HTTP mocks without live Findeks credentials or Chrome.

---

## 2. Current Codebase Audit & Complete Discrepancy Reconciliation

All 17 discrepancies below were verified directly against the files in `c:\Users\Satuk Buğra\Documents\FindeksAuto`:

| # | Area | Serverless (`test/findeks.test.js`, `wdio.conf.js`, `utils/upstash.js`) | Local Server (`index.js`, `src/automation/findeksAutomation.js`, `src/`) | Impact / Bug | Rust Rewrite Resolution |
|---|---|---|---|---|---|
| **D1** | **Login Step 2 (`clickSecurityNext`)** | Calls `loginPage.clickSecurityNext()` (`test/findeks.test.js:39`) targeting `button#securityNextButton` (`src/pages/LoginPage.js:46-48, 106-111`). | **Omitted** (`src/automation/findeksAutomation.js:79-86` goes straight from `clickLogin()` to `waitForOtp()`). | Local Server never clicks the "Güvenlik Teyidi" button, so Findeks never dispatches the SMS OTP. | Unified `FindeksAutomation` always executes `click_security_next()` after `click_login()`. |
| **D2** | **OTP Field Wait (`waitForOtpField`)** | Calls `loginPage.waitForOtpField(30000)` (`test/findeks.test.js:43`) waiting for `input#otpGirilen` (`src/pages/LoginPage.js:57-59, 114-120`). | **Omitted** (`src/automation/findeksAutomation.js:83-90`). | Local Server waits for OTP without verifying the OTP screen rendered. | Unified `FindeksAutomation` always awaits `input#otpGirilen` (`30000ms`) before/alongside OTP wait. |
| **D3** | **Credit Score Navigation Flow** | Uses `CreditScorePage`: `navigateToKrediNotu()` -> `clickDevam()` -> `acceptAgreements()` -> `clickProceed()` -> `getCreditScore()` (`test/findeks.test.js:58-77`, `src/pages/CreditScorePage.js:19-160`). | Uses `DashboardPage`: `waitForLoad(30000)` -> `getCreditScore()` (`src/automation/findeksAutomation.js:94-99`, `src/pages/DashboardPage.js:13-88`). | Local Server never opens `a#cmdLnk_kendiKrediNotum` or accepts the two mandatory legal agreements; score is always `null`. | Unified `FindeksAutomation` executes the full 4-step `CreditScorePage` workflow in both modes. |
| **D4** | **Nonexistent `takeScreenshot` Method** | `wdio.conf.js:44-53` `afterTest` hook captures `./errorShots/${test.title}_error.png` on `!passed`. | Calls `await dashboardPage.takeScreenshot('success')` (`src/automation/findeksAutomation.js:107`), which **does not exist** on `DashboardPage` (`src/pages/DashboardPage.js:1-90`). | Throws `TypeError` on every Local Server run, jumping to `catch` and failing the scheduled job. | Implement `screenshot_png()` on `BrowserSession`; ensure parent directories exist via `create_dir_all`. |
| **D5** | **Silent `null` Score Persistence** | Asserts `expect(score).not.toBeNull(); expect(score).not.toBe('');` (`test/findeks.test.js:86-87`). | No assertion; logs `null` and passes `{ score: null, label: null }` to `saveResult` (`src/automation/findeksAutomation.js:98-104`). | Selector failures silently record `null` into `results.json` instead of failing. | Require `Some(score)` with non-empty trimmed text in **both** modes; fail loudly + save error screenshot on miss. |
| **D6** | **TC Credential Env Var Name** | `process.env.FINDEKS_TC \|\| process.env.FINDEKS_TC_ID` (`test/findeks.test.js:10`; `.github/workflows/findeks.yml:34` sets `FINDEKS_TC`). | `process.env.FINDEKS_TC_ID` only (`src/automation/findeksAutomation.js:12`; `.env.example:2` lists `FINDEKS_TC_ID`). | Configurations using `FINDEKS_TC` fail validation in Local Server Mode. | `config.rs` resolves `FINDEKS_TC` with fallback to `FINDEKS_TC_ID` in both modes. |
| **D7** | **Credential Validation Order** | Calls `clearOTP()` (`test/findeks.test.js:17`) and `loginPage.open(LOGIN_URL)` (`line 21`) **before** checking `TC`/`PASSWORD` (`lines 24-26`), confirmed in `test_output.txt:11-16`. | Validates `TC_ID` and `PASSWORD` before `remote()` (`src/automation/findeksAutomation.js:37-39`). | Wastes Upstash API calls, launches Chrome, and writes error screenshots on missing credentials. | `Config::from_env()` validates all required credentials and URLs **before** Upstash or WebDriver init. |
| **D8** | **`OTP_TIMEOUT_MS` Ignored in Serverless** | Hardcodes `waitForOTP(180000)` (`test/findeks.test.js:48`), ignoring `OTP_TIMEOUT_MS`. | Reads `process.env.OTP_TIMEOUT_MS \|\| '180000'` (`src/automation/findeksAutomation.js:10`, `.env.example:10`). | `OTP_TIMEOUT_MS` cannot tune Serverless timeout. | Both modes honor `OTP_TIMEOUT_MS` (default `180000`). |
| **D9** | **Missing Dependencies in `package.json`** | Declares `@wdio/*`, `dotenv`, `webdriverio` (`package.json:9-16`). | `require('express')` (`src/server/webhookServer.js:4`) and `require('node-cron')` (`src/scheduler/scheduler.js:3`) are **omitted** from `package.json`. | `node index.js` fails with `MODULE_NOT_FOUND` on a clean `npm install`. | Single `Cargo.toml` compiles and locks all dependencies for both modes. |
| **D10** | **Broken `curl` Example in Startup Banner** | N/A (`README.md:95` documents `{ "message": "..." }`). | `index.js:22` prints `-d '{"otp":"123456"}'` while `src/server/webhookServer.js:28-35` requires `{"message": "<SMS>"}`. | Running the printed command returns `400 Bad Request`. | Fix startup banner in `main.rs` and `README.md` to show `{"message":"Giriş şifreniz: 123456"}`. |
| **D11** | **`EventEmitter` OTP Race Condition** | Upstash Redis key persists across polling until cleared. | `otpEmitter.once('otpReceived', ...)` is registered **after** `clickLogin()` (`src/automation/findeksAutomation.js:25, 85`), and timeout calls `removeAllListeners('otpReceived')` (`line 21`). | Any SMS webhook arriving before `waitForOtp()` is entered is silently dropped forever. | Replace `EventEmitter` with `OtpHub` (`Mutex<Option<String>>` + `tokio::sync::watch` generation counter) cleared at run start so in-flight OTPs are never lost. |
| **D12** | **Chrome Anti-Bot Options Drift** | Uses `--headless=new` and `--user-agent=...Chrome/124...` (`wdio.conf.js:13, 22`). | Uses legacy `--headless` (`src/automation/findeksAutomation.js:50`) and omits `--user-agent`. | Local Server uses deprecated headless mode and weaker anti-bot fingerprint. | Unified `ChromeOptions` builder applies `--headless=new`, `--user-agent=...`, and all `wdio.conf.js` flags; omits deprecated `useAutomationExtension` (`test_output.txt:9-10`). |
| **D13** | **`navigator.webdriver` Override Timing** | Runs `Object.defineProperty(navigator, 'webdriver', ...)` **after** `browser.url(url)` (`src/pages/LoginPage.js:72-75`). | Same (`LoginPage.js`). | Page-load anti-bot scripts inspect `navigator.webdriver` before post-load `execute()` runs. | Inject via CDP `Page.addScriptToEvaluateOnNewDocument` prior to navigation when supported, plus post-load `execute` fallback. |
| **D14** | **WebdriverIO-Only `*=` Selector Syntax** | Uses `button*=Devam` (`src/pages/CreditScorePage.js:34, 64`) and `button*=Ödemeyi Gerçekleştir` (`line 66`). | Same (`CreditScorePage.js`). | `*=` is WDIO syntactic sugar, invalid under W3C WebDriver CSS/XPath (`thirtyfour`). | Translate `tag*=text` to W3C XPath `//tag[contains(normalize-space(.), 'text')]`. |
| **D15** | **`.env.example` Missing Variables** | Missing `UPSTASH_URL`, `UPSTASH_TOKEN`, `FINDEKS_TC`, `OTP_POLL_INTERVAL_MS`, `CRON_SCHEDULE` (`.env.example:1-13`). | `CRON_SCHEDULE` hardcoded as `'0 9 * * 2'` (`src/scheduler/scheduler.js:12`). | Operators lack documented Serverless & scheduler env configuration. | Update `.env.example` with all supported variables and defaults. |
| **D16** | **Upstash URL Trailing Slash Fragility** | `${UPSTASH_URL}${path}` (`utils/upstash.js:29`). | N/A | Trailing `/` in `UPSTASH_URL` creates `//del/findeks_otp` requests. | `config.rs` strips trailing `/` from `UPSTASH_URL`. |
| **D17** | **Error Screenshot Directory Handling** | `wdio.conf.js:47-49` uses non-recursive `fs.mkdirSync('./errorShots')`. | `src/automation/findeksAutomation.js:115` hardcodes `./data/screenshots/error_${Date.now()}.png` even if `RESULTS_FILE` is elsewhere. | Fails if parent dirs are absent or `RESULTS_FILE` is relocated. | Configurable `ERROR_SHOTS_DIR` (defaults `./errorShots` in Serverless, `<RESULTS_FILE parent>/screenshots` in Local Server) created via `std::fs::create_dir_all`. |

---

## 3. Target Rust Architecture & Module Layout

### 3.1 Crate Layout (Aligned with `PROJECT.md`)

```text
c:\Users\Satuk Buğra\Documents\FindeksAuto\
├── REWRITE_PLAN.md                 # This technical plan & migration roadmap (M1)
├── Cargo.toml                      # Single Cargo package: findeks-auto (lib + bin)
├── Cargo.lock                      # Deterministic lockfile
├── .env.example                    # Complete documented environment configuration
├── .gitignore                      # Ignore target/, .env, data/, errorShots/, *.png
├── .github/
│   └── workflows/
│       └── findeks.yml             # Rust Serverless CI workflow
├── README.md                       # Updated operator & developer docs
├── src/
│   ├── lib.rs                      # Crate root exporting public modules for tests
│   ├── main.rs                     # clap CLI (`serverless` | `server`), tracing init, graceful shutdown
│   ├── config.rs                   # Env loading (dotenvy), validation, defaults, selector config
│   ├── error.rs                    # Domain error enum (thiserror): Config, Upstash, Browser, Automation, Server, Persistence
│   ├── otp.rs                      # Shared `\b\d{6}\b` extraction & `OtpProvider` async trait
│   ├── upstash.rs                  # Upstash REST client (`clear_otp` w/ NOPERM fallback, `wait_for_otp` polling)
│   ├── browser/
│   │   ├── mod.rs                  # `BrowserSession` async trait, `Selector` (Css/XPath), `CanvasInfo`
│   │   └── thirtyfour_driver.rs    # `ThirtyfourSession` (Chrome anti-bot options, WEBDRIVER_URL/managed, JS click, CDP stealth, PNG)
│   ├── automation.rs               # Unified `FindeksAutomation` (3-step login + 4-step Kredi Notu + score extraction & diagnostics)
│   ├── server/
│   │   ├── mod.rs                  # Axum router (`/health`, `/api/webhook/otp`, `/api/otp-status`) + TCP listener
│   │   └── state.rs                # `OtpHub` (consume-once `last_otp` + generation-tracked `watch` channel)
│   ├── scheduler.rs                # Local-timezone `cron` weekly scheduler with `Arc<AtomicBool>` overlap guard
│   ├── persistence.rs              # `ResultSaver` (atomic/safe JSON array read-append-write + `screenshots/` creation)
│   └── modes/
│       ├── mod.rs
│       ├── serverless.rs           # Serverless runner: validate -> clear_otp -> automate -> log score / errorShot
│       └── local_server.rs         # Local Server runner: validate -> bind axum -> start cron -> run on schedule + SIGINT/CTRL+C
└── tests/                          # Offline integration & opaque-box E2E tests
```

### 3.2 Key Abstractions

1. **`BrowserSession` Async Trait (`src/browser/mod.rs`)**:
   - Decouples `FindeksAutomation` from `thirtyfour` so unit and workflow tests run in milliseconds with `MockBrowserSession`:
     - `goto(&self, url: &str) -> Result<()>`
     - `inject_webdriver_stealth(&self) -> Result<()>` (CDP pre-doc script + post-load fallback)
     - `current_url(&self) -> Result<String>`
     - `page_title(&self) -> Result<String>`
     - `wait_displayed(&self, selector: &Selector, timeout: Duration) -> Result<()>`
     - `wait_clickable(&self, selector: &Selector, timeout: Duration) -> Result<()>`
     - `wait_exists(&self, selector: &Selector, timeout: Duration) -> Result<()>`
     - `clear_and_type(&self, selector: &Selector, value: &str) -> Result<()>`
     - `click(&self, selector: &Selector) -> Result<()>`
     - `js_click(&self, selector: &Selector) -> Result<()>` (for hidden PrimeFaces `<input>` checkboxes)
     - `try_find_first_text(&self, selectors: &[Selector], timeout: Duration) -> Result<Option<(String, String)>>` (returns `(matched_selector, trimmed_text)`)
     - `inspect_score_diagnostics(&self) -> Result<DomDiagnostics>` (safe non-PII class/id + `<canvas>` inspection)
     - `screenshot_png(&self) -> Result<Vec<u8>>`
     - `close(self: Box<Self>) -> Result<()>` (always invoked on both success and failure paths)

2. **`OtpProvider` Async Trait (`src/otp.rs`)**:
   - `async fn prepare(&self) -> Result<()>` — called before initiating login (`clear_otp()` in Serverless; `otp_hub.begin_wait_window()` in Local Server).
   - `async fn wait_for_otp(&self, timeout: Duration) -> Result<String>` — returns validated 6-digit code.

3. **`OtpHub` Synchronization (`src/server/state.rs`)**:
   - Replaces `EventEmitter` (`src/server/otpEmitter.js:12-16`) to eliminate the race where an OTP webhook arrives between `clickSecurityNext()` and `wait_for_otp()`:
     - `last_otp: Mutex<Option<String>>` — backs `GET /api/otp-status` (consume-once).
     - `latest_event: Mutex<Option<(u64, String)>>` + `watch::Sender<u64>` (generation counter):
       - At the start of an automation run (before `click_security_next()`), `begin_run()` snapshots the current generation `g0` (clearing any stale unconsumed run-buffer from prior runs).
       - `POST /api/webhook/otp` stores `last_otp = Some(otp.clone())`, increments `seq += 1`, writes `latest_event = Some((seq, otp))`, and calls `watch_tx.send(seq)`.
       - `wait_for_otp(timeout)` waits until `latest_event` has `seq > g0` (returning immediately if the SMS webhook already arrived after `begin_run()`, or awaiting `watch_rx.changed()` up to `OTP_TIMEOUT_MS`).

4. **Domain Error Handling (`src/error.rs`)**:
   - `thiserror::Error` enum `FindeksError` with typed variants: `Config(String)`, `Upstash { status: Option<u16>, message: String }`, `Browser(String)`, `OtpTimeout { timeout_secs: u64 }`, `ScoreNotFound { diagnostics: String, screenshot_path: Option<PathBuf> }`, `AutomationStep { step: &'static str, detail: String }`, `Server(String)`, `Persistence(String)`, `Cron(String)`.
   - `modes::serverless` and `modes::local_server` guarantee `session.close().await` runs in an explicit cleanup block regardless of `Ok` or `Err`, capturing an error PNG screenshot to `ERROR_SHOTS_DIR` whenever an automation error occurs after session creation.

### 3.3 Dataflow Diagrams

**Serverless Mode (`findeks-auto serverless`):**
```text
Config::from_env() [validate TC, PASS, UPSTASH_URL, UPSTASH_TOKEN]
       │
       ▼
UpstashClient::clear_otp() ──▶ GET /del/findeks_otp (NOPERM ──▶ GET /set/findeks_otp/consumed)
       │
       ▼
ThirtyfourSession::connect() [WEBDRIVER_URL or managed chromedriver + anti-bot flags]
       │
       ▼
FindeksAutomation::run()
  ├── Login 1: open(FINDEKS_LOGIN_URL) + stealth + input#tckn + input#fake_password + button#normalGirisBtn
  ├── Login 2: button#securityNextButton (triggers SMS)
  ├── Login 3: wait input#otpGirilen (30s) ──▶ UpstashClient::wait_for_otp() [poll GET /get/findeks_otp]
  ├── Submit : type otp + button#otpNextButton
  └── Score 1..4: a#cmdLnk_kendiKrediNotum ─▶ devamBtn/XPath ─▶ JS-click 2 checkboxes ─▶ proceedButton ─▶ score & label
       │
       ├── Ok(non-empty score) ──▶ log stdout ──▶ session.close() ──▶ exit 0
       └── Err / empty score   ──▶ capture PNG to ./errorShots/error_<ms>.png ──▶ session.close() ──▶ exit 1
```

**Local Server Mode (`findeks-auto server`):**
```text
Config::from_env() [validate TC, PASS, CRON_SCHEDULE, WEBHOOK_PORT, RESULTS_FILE]
       │
       ├──▶ Axum HTTP Server (WEBHOOK_HOST:WEBHOOK_PORT)
       │      ├── GET  /health           ──▶ 200 {"status":"ok","timestamp":...}
       │      ├── POST /api/webhook/otp  ──▶ 400 / 422 / 200 + OtpHub.publish(otp)
       │      └── GET  /api/otp-status   ──▶ 200 consume-once {"ready":bool,"otp":...}
       │
       └──▶ Cron Scheduler (local TZ, default "0 0 9 * * Tue", Arc<AtomicBool> overlap guard)
              └── On tick (if !is_running):
                    ├── OtpHub.begin_run() (before clickSecurityNext)
                    ├── FindeksAutomation::run(&session, &otp_hub)
                    ├── Ok(result) ──▶ ResultSaver::append(RESULTS_FILE) + screenshots/ dir
                    └── Err        ──▶ error PNG in ./data/screenshots/error_<ms>.png (no null record!)
```

---

## 4. Crate Selection & Browser-Automation Trade-Offs

### 4.1 Browser Automation Crate Comparison

| Candidate | Protocol | Pros | Cons | Verdict |
|---|---|---|---|---|
| **`thirtyfour` (`0.38.3`)** | W3C WebDriver (HTTP) | Mature async `tokio` API; native `goog:chromeOptions` & `excludeSwitches`; CDP `execute_cdp` support; built-in `manager` for auto-matching ChromeDriver; `WEBDRIVER_URL` connects cleanly to CI `chromedriver` OR offline W3C HTTP mock servers; supports `native-tls`. | Does not bundle Chrome itself; `bidi`/`cdp-events` features pull `rustls`. | **Selected** (`default-features = false, features = ["reqwest", "native-tls", "component", "cdp", "manager"]`). |
| `fantoccini` | W3C WebDriver (HTTP) | Clean W3C client. | Less ergonomic element wait helpers and no built-in ChromeDriver manager. | Rejected |
| `chromiumoxide` | Raw CDP (WebSocket) | No `chromedriver` binary needed. | Tightly coupled to CDP (cannot mock via simple W3C HTTP `wiremock` server); pulls `tungstenite`/`rustls` or custom WS stack; less direct parity with `wdio.conf.js` `goog:chromeOptions`. | Rejected |
| `headless_chrome` | Raw CDP (Sync) | Simple sync API. | Blocking/sync architecture conflicts with `tokio`/`axum`; weaker maintenance for modern Chrome anti-bot flags. | Rejected |

### 4.2 TLS Stack Decision (`native-tls` vs `rustls` / `aws-lc-rs`)

- `reqwest 0.13.x` and `thirtyfour 0.38.x` default to `rustls` backed by `aws-lc-rs` (`aws-lc-sys`), which requires a **C compiler + CMake + NASM** to compile on Windows.
- By setting **`default-features = false`** and enabling **`native-tls`** on both `thirtyfour` and `reqwest` (and **omitting** `thirtyfour`'s `bidi` and `cdp-events` features, which pull `tokio-tungstenite` + `rustls`), Windows links directly against **Schannel** (`schannel` -> `windows-sys`) with **zero C/CMake/NASM/OpenSSL/ring compilation**, while `ubuntu-latest` CI links against system OpenSSL (`pkg-config` + `libssl-dev`).
- **Empirically verified** in `$env:TEMP` probe (`cargo tree -e normal,build` reported **zero** `cc`, `cmake`, `nasm`, `aws-lc-sys`, `aws-lc-rs`, `openssl-sys`, or `ring` crates on `x86_64-pc-windows-gnu`).

### 4.3 Empirically Verified `Cargo.toml` Dependency Stack

```toml
[dependencies]
thirtyfour = { version = "0.38", default-features = false, features = ["reqwest", "native-tls", "component", "cdp", "manager"] } # resolved 0.38.3
reqwest = { version = "0.13", default-features = false, features = ["json", "native-tls", "stream", "charset", "http2", "system-proxy"] } # resolved 0.13.5
axum = "0.8"                                 # resolved 0.8.9 (over actix-web/warp: native Tower ServiceExt::oneshot zero-socket testing)
tokio = { version = "1", features = ["full"] } # resolved 1.54.1
cron = "0.17"                                # resolved 0.17.0 (with POSIX 5-to-6-field DOW normalization)
chrono = "0.4"                               # resolved 0.4.45 (Local timezone scheduling + RFC3339 UTC timestamps)
clap = { version = "4", features = ["derive", "env"] } # resolved 4.6.10
regex = "1"                                  # resolved 1.13.2
dotenvy = "0.15"                             # resolved 0.15.7
serde = { version = "1", features = ["derive"] } # resolved 1.0.229
serde_json = "1"                             # resolved 1.0.154
thiserror = "2"                              # resolved 2.0.21
tracing = "0.1"                              # resolved 0.1.44
tracing-subscriber = "0.3"                   # resolved 0.3.23

[dev-dependencies]
wiremock = "0.6"                             # resolved 0.6.5 (Upstash & W3C WebDriver HTTP mocking)
tower = { version = "0.5", features = ["util"] } # resolved 0.5.3 (ServiceExt::oneshot)
tempfile = "3"                               # resolved 3.27.0 (isolated persistence & screenshot tests)
```

---

## 5. Full Mode Parity Specifications

### 5.1 CLI Entrypoint (`clap`)
- `findeks-auto serverless` — runs Serverless Mode once; exits `0` only if a non-empty credit score is extracted, non-zero otherwise.
- `findeks-auto server` — starts Local Server Mode (`axum` webhook + `cron` scheduler) until `SIGINT` / `SIGTERM` / `CTRL+C`.
- `--mode <serverless|server>` (or `FINDEKS_MODE` env): supported when invoked without a subcommand; if neither subcommand nor `--mode`/`FINDEKS_MODE` is given and `CI=true`, defaults to `serverless` (otherwise prints CLI usage and exits non-zero).

### 5.2 Environment Variables Contract (`src/config.rs`)

| Variable | Required | Default | Notes / Parity |
|---|---|---|---|
| `FINDEKS_TC` / `FINDEKS_TC_ID` | Yes (both modes) | — | `FINDEKS_TC` takes precedence over `FINDEKS_TC_ID`; validated non-empty before browser/Upstash calls. |
| `FINDEKS_PASSWORD` | Yes (both modes) | — | Validated non-empty before browser/Upstash calls. |
| `FINDEKS_LOGIN_URL` | No | `https://isube.findeks.com/ers/login.xhtml` | Matches `test/findeks.test.js:9` & `findeksAutomation.js:11`. |
| `UPSTASH_URL` | Yes (Serverless) | — | Trailing `/` trimmed (`trim_end_matches('/')`). |
| `UPSTASH_TOKEN` | Yes (Serverless) | — | Sent as `Authorization: Bearer {UPSTASH_TOKEN}`. |
| `OTP_TIMEOUT_MS` | No | `180000` | Honored in **both** Serverless and Local Server modes. |
| `OTP_POLL_INTERVAL_MS` | No | `5000` | Upstash polling cadence in Serverless Mode. |
| `WEBHOOK_PORT` | No | `3000` | Local Server HTTP bind port (`0` selects OS ephemeral port for tests). |
| `WEBHOOK_HOST` | No | `0.0.0.0` | Local Server HTTP bind host (`127.0.0.1` in tests). |
| `CRON_SCHEDULE` | No | `0 0 9 * * Tue` | Accepts 5-field POSIX (`0 9 * * 2`) or 6-field Rust `cron`; normalized for local TZ. |
| `RESULTS_FILE` | No | `./data/results.json` | JSON array persistence path. |
| `ERROR_SHOTS_DIR` | No | `./errorShots` (Serverless) / `<RESULTS_FILE parent>/screenshots` (Local Server) | Created recursively (`create_dir_all`) before writing error PNGs. |
| `WEBDRIVER_URL` | No | unset | When set (e.g. `http://127.0.0.1:9515`), connects directly without spawning `chromedriver`. |
| `HEADLESS` | No | `true` | Adds `--headless=new` when `true`. |
| `FINDEKS_SCORE_SELECTORS` | No | See §6 | Comma-separated CSS/XPath override list. |
| `FINDEKS_SCORE_LABEL_SELECTORS` | No | See §6 | Comma-separated CSS/XPath override list. |
| `FINDEKS_PROCEED_SELECTORS` | No | See §6 | Comma-separated CSS/XPath override list. |

### 5.3 Upstash Redis REST API (`src/upstash.rs`)
Matches `utils/upstash.js:18-102`:
- **Key**: `findeks_otp`.
- **Auth**: `Authorization: Bearer {UPSTASH_TOKEN}`.
- **`clear_otp()`**:
  1. Issues `GET {UPSTASH_URL}/del/findeks_otp`.
  2. If HTTP status is non-2xx or response body contains `NOPERM`, logs a warning and falls back to `GET {UPSTASH_URL}/set/findeks_otp/consumed`.
  3. Any other error during clear logs a warning and continues (non-fatal, matching `utils/upstash.js:63-65`).
- **`wait_for_otp(timeout, poll_interval)`**:
  1. Polls `GET {UPSTASH_URL}/get/findeks_otp` every `poll_interval` (`5000ms`) until `Instant::now() >= deadline`.
  2. On non-2xx HTTP status, returns explicit error: `Upstash API error [{status}]: {body}`.
  3. Parses JSON `{"result": string | null}`; extracts first match of `\b\d{6}\b`.
  4. Strings without a 6-digit word-bounded OTP (such as `"consumed"`) are ignored and polling continues.
  5. On deadline expiry, returns `OtpTimeout` formatted as `[Upstash] OTP not received within {secs} seconds. Aborting.`.

### 5.4 Chrome Anti-Bot Options & WDIO `*=` -> W3C Selector Translation
- **Canonical `goog:chromeOptions` (`wdio.conf.js:11-26`)**:
  - `args`: `--headless=new` (when `HEADLESS=true`), `--no-sandbox`, `--disable-dev-shm-usage`, `--disable-gpu`, `--window-size=1920,1080`, `--disable-blink-features=AutomationControlled`, `--disable-extensions`, `--disable-infobars`, `--lang=tr-TR`, `--user-agent=Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36`.
  - `excludeSwitches`: `["enable-automation"]`.
  - Omit `useAutomationExtension: false` (ChromeDriver 147 logs `Deprecated chrome option is ignored: useAutomationExtension`, `test_output.txt:9-10`).
  - `navigator.webdriver` stealth: invoke CDP `Page.addScriptToEvaluateOnNewDocument` with `Object.defineProperty(navigator, 'webdriver', { get: () => undefined })` prior to navigation when supported, plus post-load `execute` fallback (`LoginPage.js:73-75`).
- **WDIO `*=` Translation**:
  - `button*=Devam` (`CreditScorePage.js:34, 64`) -> XPath `//button[contains(normalize-space(.), 'Devam')]`.
  - `button*=Ödemeyi Gerçekleştir` (`CreditScorePage.js:66`) -> XPath `//button[contains(normalize-space(.), 'Ödemeyi Gerçekleştir')]`.
- **Canonical Step Sequence, Timeouts & Pauses (`LoginPage.js` + `CreditScorePage.js`)**:
  1. Navigate `FINDEKS_LOGIN_URL`, apply stealth, pause `1500ms`.
  2. `input#tckn` (wait displayed `15000ms`), click, clear, type `FINDEKS_TC`.
  3. `input#fake_password` (wait displayed `15000ms`), click, clear, type `FINDEKS_PASSWORD`.
  4. `button#normalGirisBtn` (wait clickable `10000ms`), click, pause `2000ms`.
  5. `button#securityNextButton` (wait clickable `15000ms`), click, pause `2000ms`.
  6. `input#otpGirilen` (wait displayed `30000ms`; error `"OTP input field (input#otpGirilen) did not appear."`), obtain 6-digit OTP (`OTP_TIMEOUT_MS`), click/clear/type OTP.
  7. `button#otpNextButton` (wait clickable `10000ms`), click, pause `2000ms`.
  8. `a#cmdLnk_kendiKrediNotum` (wait clickable `15000ms`), click, pause `2000ms`.
  9. `button#devamBtn` (fallback `//button[contains(normalize-space(.), 'Devam')]`; wait clickable `10000ms`), click, pause `2000ms`.
  10. JS-click (`arguments[0].click()`) `input#sozlesmeOncesiBilgilendirmeFormuId` (`waitForExist 15000ms`, pause `500ms`) and `input[id*="hizmetSozlesmesiOnay"]` (`waitForExist 10000ms`, pause `500ms`).
  11. `proceedButton` fallback list (§6; wait clickable `10000ms`), click, pause `3000ms`.
  12. Extract `scoreValue` (`20000ms`) and `scoreLabel` (`15000ms`); assert non-empty `score`.

### 5.5 Local Server HTTP Webhook API (`src/server/mod.rs`)
Exact parity with `src/server/webhookServer.js:18-67`:
- `GET /health` -> `200 OK`: `{"status":"ok","timestamp":"<RFC3339 UTC>"}`
- `POST /api/webhook/otp` (body `{"message": "<SMS text>"}`):
  - Invalid JSON, missing/non-string `message`, or empty `message` -> `400 Bad Request`:
    `{"success":false,"message":"Invalid payload. Expected { \"message\": \"<SMS message string>\" }"}`
  - No `\b\d{6}\b` match -> `422 Unprocessable Entity`:
    `{"success":false,"message":"No 6-digit OTP found in the provided message string."}`
  - Match -> updates `last_otp` & notifies `OtpHub`, returns `200 OK`:
    `{"success":true,"otp":"<6-digits>","message":"OTP extracted and forwarded."}`
- `GET /api/otp-status` (consume-once):
  - When `last_otp` is present -> clears `last_otp`, returns `200 OK`: `{"ready":true,"otp":"<6-digits>"}`
  - Otherwise -> `200 OK`: `{"ready":false,"otp":null}`

### 5.6 Cron Normalization & `ResultSaver` Persistence
- **Cron (`src/scheduler.rs`)**:
  - `node-cron` (`src/scheduler/scheduler.js:12`) uses 5 fields `0 9 * * 2` where `0=Sun, 1=Mon, 2=Tue, ..., 6=Sat` (`7` also Sun).
  - Rust `cron` (`0.17`) requires **6 fields** (leading seconds) and uses **`1=Sun, 2=Mon, 3=Tue, ..., 7=Sat`**—meaning passing `0 9 * * 2` directly would shift Tuesday to Monday!
  - Normalization rule:
    - Split whitespace: if 5 tokens (`min hour dom month dow`), prepend `"0"` seconds and convert numeric POSIX `dow` tokens (`0`/`7`->`Sun`, `1`->`Mon`, `2`->`Tue`, `3`->`Wed`, `4`->`Thu`, `5`->`Fri`, `6`->`Sat`, preserving ranges/lists like `1-5` or `2,4` and `*`/`?`).
    - If 6 tokens (or 7 tokens), pass directly to `cron::Schedule::from_str`.
    - Default `CRON_SCHEDULE` = `"0 0 9 * * Tue"` (evaluated against `chrono::Local`).
    - Overlap guard: `Arc<AtomicBool>` (`is_running`) skips overlapping triggers with a warning log and always resets to `false` on completion or error.
- **Persistence (`src/persistence.rs`)**:
  - Resolves `RESULTS_FILE` (default `./data/results.json`), creates parent directory and `<parent>/screenshots/` via `create_dir_all`.
  - Reads existing JSON array (falling back to `[]` with a warning log if file is missing, empty, or invalid JSON).
  - Appends `ScoreRecord { timestamp: Utc::now().to_rfc3339(), score, label }` and writes 2-space pretty-printed JSON (`serde_json::to_string_pretty`).

---

## 6. Strategy for Unverified Final Credit Score Selectors

`src/pages/CreditScorePage.js:59, 74, 87` and `src/pages/DashboardPage.js:9-11, 18-21, 71` explicitly mark the Tuesday final screen selectors (`proceedButton`, `scoreValue`, `scoreLabel`) as unverified against a live Tuesday score screen, and `DashboardPage.js:21` flags the risk that the score may render inside a `<canvas>` element.

1. **Ordered Fallback Selector Lists & Env Overrides**:
   Each group parses comma-separated override tokens from env (`//` or `xpath:` prefix -> XPath; otherwise CSS):
   - `FINDEKS_PROCEED_SELECTORS` default:
     1. CSS: `button#devamBtn2`
     2. XPath: `//button[contains(normalize-space(.), 'Devam')]`
     3. CSS: `button[id*="odemeButton"]`
     4. XPath: `//button[contains(normalize-space(.), 'Ödemeyi Gerçekleştir')]`
   - `FINDEKS_SCORE_SELECTORS` default (merged from `CreditScorePage.js:77-83` + `DashboardPage.js:24-31`):
     1. CSS: `[class*="scoreValue"]`
     2. CSS: `[class*="score-value"]`
     3. CSS: `.findeks-score-value`
     4. CSS: `[class*="findeksScore"]`
     5. CSS: `.score-number`
     6. CSS: `span[class*="score"]:not([class*="label"]):not([class*="category"])`
   - `FINDEKS_SCORE_LABEL_SELECTORS` default (merged from `CreditScorePage.js:88` + `DashboardPage.js:36-41`):
     1. CSS: `[class*="score-label"]`
     2. CSS: `[class*="scoreLabel"]`
     3. CSS: `[class*="score-category"]`
     4. CSS: `.score-rating`

2. **Safe DOM & `<canvas>` Diagnostics on Selector Miss**:
   If no `FINDEKS_SCORE_SELECTORS` candidate yields non-empty visible text within `20000ms`, execute a read-only diagnostic script collecting:
   - Current URL and `<title>`.
   - Count plus `tag`, `id`, `class`, and truncated text (`<= 40` chars) of up to 10 elements matching `[class*="score"], [id*="score"], [class*="not"], [id*="not"]`.
   - Count, `id`, `class`, and bounding-box `width x height` of any `<canvas>` elements; if any `<canvas>` has non-zero dimensions, log `"Possible <canvas>-rendered credit score detected"`.
   - Never dump full page HTML or log `FINDEKS_TC`, `FINDEKS_PASSWORD`, or `UPSTASH_TOKEN`.

3. **Loud Failure, Error Screenshot & Guaranteed Session Close**:
   - Require `score` to be `Some(s)` with `!s.trim().is_empty()`.
   - On missing/empty score (or any step error), capture PNG via `session.screenshot_png()`, write `{ERROR_SHOTS_DIR}/error_{unix_ms}.png` (`create_dir_all`), log diagnostics + screenshot path, **always** call `session.close().await`, and return `Err(FindeksError::ScoreNotFound { ... })`.
   - Serverless exits non-zero (triggering CI artifact upload); Local Server logs the error, does **not** write a `null` record to `results.json`, and resets `is_running = false`.

---

## 7. Build & Runtime Prerequisites (Windows & GitHub Actions CI)

### 7.1 Local Windows Setup (Empirically Verified)

Verified on Windows 11 (`AMD64`, `$env:USERPROFILE = C:\Users\Satuk Buğra`) without Visual Studio Build Tools or MSYS2:

1. **Toolchain & Target (`x86_64-pc-windows-gnu`)**:
   - Installed via `rustup-init.exe` (`v1.29.3`): `rustc 1.100.1 (20ddd0171 2026-11-25)`, `cargo 1.100.1 (3acc79c0c 2026-11-05)`, LLVM `23.1.5`.
   - Self-contained MinGW linker binaries (`x86_64-w64-mingw32-gcc.exe`, `ld.exe`, `dlltool.exe`) reside in `lib\rustlib\x86_64-pc-windows-gnu\bin\self-contained\`.
2. **Two Empirically Observed Windows GNU Pitfalls & Required Setup**:
   - **Pitfall A (`dlltool.exe` + `as.exe` for `windows-sys` `raw-dylib`)**: `rust-mingw`'s `self-contained\dlltool.exe` does not bundle `as.exe`, causing `error: dlltool could not create import library ... CreateProcess` when compiling `windows-sys 0.61+`. **Fix**: Install portable WinLibs MSVCRT binutils (`BrechtSanders.WinLibs.POSIX.MSVCRT`) and put **only** `...\mingw64\x86_64-w64-mingw32\bin` (which provides `dlltool.exe` + `as.exe` without overriding `self-contained\x86_64-w64-mingw32-gcc.exe`) on User `PATH`.
   - **Pitfall B (Non-ASCII `ğ` / spaces in `%USERPROFILE%` breaking GNU `ld.exe`)**: GNU `ld.exe` cannot locate `.o`/`.rlib` files when linking proc-macro DLLs (`serde_derive.dll`, `tokio-macros.dll`) if `RUSTUP_HOME`, `CARGO_HOME`, or `target-dir` contains non-ASCII characters such as `Satuk Buğra`. **Fix**: Use an ASCII path without spaces (configured on this host at `C:\Users\Public\rust\`):
     - `RUSTUP_HOME = C:\Users\Public\rust\rustup`
     - `CARGO_HOME = C:\Users\Public\rust\cargo`
     - User `PATH` prepended with `C:\Users\Public\rust\cargo\bin;C:\Users\Public\rust\winlibs\mingw64\x86_64-w64-mingw32\bin`
     - `C:\Users\Public\rust\cargo\config.toml`:
       ```toml
       [build]
       target-dir = "C:/Users/Public/rust/target"
       ```
     *(On Windows accounts with purely ASCII, space-free `%USERPROFILE%`, standard `%USERPROFILE%\.rustup` / `%USERPROFILE%\.cargo` works directly once `dlltool.exe` + `as.exe` are on `PATH`.)*
3. **Standard Windows vs Sandboxed MITM Proxy TLS Setup**:
   - **Standard Windows Host**: `Invoke-WebRequest` + `rustup-init.exe -y --default-host x86_64-pc-windows-gnu --default-toolchain stable --profile default` works directly.
   - **Sandboxed MITM Proxy Host (`$env:SSL_CERT_FILE` set)**: `rustup` ignores `SSL_CERT_FILE`, so `rustup-init.exe` / `rustup` must be bootstrapped via an ephemeral local `127.0.0.1` Python HTTP bridge (`RUSTUP_DIST_SERVER`) forwarding requests through `curl.exe --cacert "$env:SSL_CERT_FILE" --ssl-no-revoke`. For `cargo`, export:
     ```powershell
     $env:CARGO_HTTP_CAINFO = $env:SSL_CERT_FILE
     $env:CARGO_HTTP_CHECK_REVOKE = "false"
     ```
     And for offline `wiremock` tests when `HTTP_PROXY` is active, build test HTTP clients with `reqwest::Client::builder().no_proxy()` so `127.0.0.1` traffic bypasses the proxy.
4. **Chrome & ChromeDriver 3-Tier Strategy**:
   - **Tier 1 (`WEBDRIVER_URL` set)**: `ThirtyfourSession` connects directly to the provided W3C WebDriver URL (used by CI, pinned manual drivers, and offline E2E mocks).
   - **Tier 2 (`WEBDRIVER_URL` unset)**: `WebDriver::managed(caps)` (`thirtyfour` `manager` feature) auto-detects installed Chrome (`158.0.8127.91` on this host, ignoring stale cached `chromedriver 147.0.7727.56` under `%LOCALAPPDATA%\Temp\chromedriver`) and fetches matching ChromeDriver from Chrome for Testing (`LATEST_RELEASE_<major>`).
   - **Tier 3 (Default `cargo test`)**: 100% browserless via `MockBrowserSession`—never requires Chrome or ChromeDriver.

### 7.2 GitHub Actions CI (`.github/workflows/findeks.yml`)

Preserve the weekly trigger (`cron: '0 7 * * 2'` + `workflow_dispatch:`) on `ubuntu-latest`:
1. `timeout-minutes: 15` (covers cold build/cache restore + 180s OTP wait + scrape).
2. Linux `native-tls` (`openssl-sys`) build prerequisites:
   ```yaml
   - name: Install Linux TLS build dependencies
     run: sudo apt-get update && sudo apt-get install -y pkg-config libssl-dev
   ```
3. Rust toolchain **before** Cargo cache:
   ```yaml
   - uses: dtolnay/rust-toolchain@stable
   - uses: Swatinem/rust-cache@v2
   ```
4. Matched Chrome + ChromeDriver:
   ```yaml
   - uses: browser-actions/setup-chrome@v1
     with:
       chrome-version: 'stable'
       install-chromedriver: 'true'
       install-dependencies: 'true'
   ```
5. Offline unit-test gate (`cargo test --locked`), then launch `chromedriver --port=9515 &` and run `cargo run --release --locked -- serverless` with `WEBDRIVER_URL: http://127.0.0.1:9515` and secrets (`FINDEKS_TC`, `FINDEKS_PASSWORD`, `UPSTASH_URL`, `UPSTASH_TOKEN`, `FINDEKS_LOGIN_URL`).
6. Failure artifact upload (`if: failure()`): `actions/upload-artifact@v4` uploading `errorShots/` (`retention-days: 7`).

---

## 8. Offline Automated Testing Strategy & Migration Roadmap

### 8.1 Offline Automated Testing Strategy (`cargo test`)

All default tests run 100% offline with zero live Findeks credentials, zero external network calls, and zero Chrome launches:
1. **Unit Tests (`src/` `#[cfg(test)]`)**:
   - `config.rs`: `FINDEKS_TC` vs `FINDEKS_TC_ID` precedence, `UPSTASH_URL` trailing-slash trim, selector override parsing (CSS vs `//`/`xpath:`), missing credential errors.
   - `otp.rs`: `\b\d{6}\b` extraction (`"Giriş şifreniz: 123456 B001"` -> `"123456"`, rejects 5-digit/7-digit tokens and `"consumed"`).
   - `scheduler.rs`: 5-field POSIX -> 6-field Rust DOW normalization (`0 9 * * 2` -> `0 0 9 * * Tue`), 6-field passthrough, invalid cron rejection, `Arc<AtomicBool>` overlap guard.
   - `persistence.rs`: `tempfile::tempdir()` verifying array creation, `<parent>/screenshots/` creation, append to existing array, corrupt JSON recovery to `[]` + new record.
2. **HTTP & Upstash Integration Tests (`wiremock`, `tower::ServiceExt::oneshot`)**:
   - `upstash.rs`: `clear_otp` (`200`), `NOPERM` -> `/set/findeks_otp/consumed` fallback, non-fatal clear warning; `wait_for_otp` (`null` -> `"consumed"` -> `"Kod: 654321"`), non-2xx HTTP error, `OTP_TIMEOUT_MS` expiry. Use `reqwest::Client::builder().no_proxy()` in test client builders.
   - `server/`: `GET /health` (`200`), `POST /api/webhook/otp` (`400` bad JSON / missing / empty `message`, `422` missing 6-digit OTP, `200` valid SMS), `GET /api/otp-status` consume-once (`ready: true` then `ready: false`), plus `OtpHub` pre-wait race test (webhook posted *after* `begin_run()` and *before* `wait_for_otp()`).
3. **Automation State Machine Tests (`MockBrowserSession`)**:
   - Verifies exact call sequence (`open` -> `stealth` -> `tckn` -> `fake_password` -> `normalGirisBtn` -> `securityNextButton` -> `otpGirilen` -> `otpNextButton` -> `cmdLnk_kendiKrediNotum` -> `devamBtn` -> JS-click 2 checkboxes -> `proceedButton` -> `score` & `label`).
   - Verifies fallback selector resolution, `<canvas>` diagnostic reporting, PNG error screenshot creation, and guaranteed `close()` on failure.
4. **Opaque-Box E2E Tests (`tests/`)**:
   - Spawns compiled `findeks-auto` binary with `UPSTASH_URL` pointing to an ephemeral local HTTP mock and `WEBDRIVER_URL` pointing to a minimal W3C WebDriver HTTP mock server (handling `/session`, `/url`, `/element`, `/element/*/click`, `/element/*/value`, `/element/*/text`, `/execute/sync`, `/screenshot`, `DELETE /session`), plus Local Server mode subprocess tests against `/health`, `/api/webhook/otp`, `/api/otp-status`, and `RESULTS_FILE`.

### 8.2 Migration Roadmap

| Milestone | Scope | Key Deliverables | Exit Gate |
|---|---|---|---|
| **M1** | Plan & Toolchain Readiness | `REWRITE_PLAN.md`; Windows `x86_64-pc-windows-gnu` bootstrap + empirical 17-crate probe | `REWRITE_PLAN.md` approved; `cargo build` & `cargo test` verified on host |
| **M2** | Core Config, Upstash & Browser Automation | `Cargo.toml`, `lib.rs`, `config.rs`, `error.rs`, `otp.rs`, `upstash.rs`, `browser/`, `automation.rs` + offline unit/`wiremock`/`MockBrowserSession` tests | `cargo test` passes 100% offline with zero warnings/errors |
| **M3** | Modes, Server, Scheduler, Persistence & CI | `server/`, `scheduler.rs`, `persistence.rs`, `modes/`, `main.rs`, `.github/workflows/findeks.yml`, `.env.example`, `README.md` + integration tests | Both CLI modes & full `cargo test` pass; CI YAML valid |
| **E2E** | Independent Opaque-Box E2E Suite | Requirement-driven Tiers 1–4 offline E2E suite (CLI, HTTP webhook, Upstash mock, W3C WebDriver mock, persistence) + `TEST_READY.md` | E2E harness ready and isolated |
| **M4** | Final Verification & Hardening | Pass 100% of E2E Tiers 1–4 sequentially + white-box Tier 5 adversarial Challenger hardening | All E2E tiers + `cargo test` + `cargo clippy` pass cleanly |
