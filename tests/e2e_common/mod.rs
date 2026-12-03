#![allow(dead_code)]

pub mod process;
pub mod upstash_mock;
pub mod webdriver_mock;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use tempfile::TempDir;

pub use process::{
    allocate_ephemeral_port, clean_command, findeks_bin, no_proxy_client, run_cli_with_timeout,
    ChildGuard,
};
pub use upstash_mock::{UpstashDelMode, UpstashGetReply, UpstashMockBuilder, UpstashSetMode};
pub use webdriver_mock::{
    DevamButtonMode, DomStage, FailAtStep, ProceedButtonMode, ScoreSelectorMode, SessionScenario,
    WebDriverMockBuilder,
};

pub fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

pub fn read_repo_file(rel_path: &str) -> String {
    let p = repo_root().join(rel_path);
    std::fs::read_to_string(&p)
        .unwrap_or_else(|e| panic!("Failed to read repo file {}: {e}", p.display()))
}

pub fn find_png_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("png"))
        .collect();
    out.sort();
    out
}

pub fn assert_valid_png(path: &Path) {
    let bytes = std::fs::read(path)
        .unwrap_or_else(|e| panic!("Failed to read PNG {}: {e}", path.display()));
    assert!(
        bytes.len() >= 8 && &bytes[..8] == b"\x89PNG\r\n\x1a\n",
        "File {} does not start with PNG magic bytes (len={})",
        path.display(),
        bytes.len()
    );
}

pub fn serverless_cmd(
    tmp: &TempDir,
    upstash_url: &str,
    webdriver_url: &str,
    subcmd: Option<&str>,
) -> Command {
    let mut cmd = clean_command(tmp.path());
    if let Some(s) = subcmd {
        cmd.arg(s);
    }
    cmd.env("FINDEKS_TC", "12345678901")
        .env("FINDEKS_PASSWORD", "test_secret_pass_99")
        .env("UPSTASH_URL", upstash_url)
        .env("UPSTASH_TOKEN", "upstash_secret_token_abc")
        .env("WEBDRIVER_URL", webdriver_url)
        .env("OTP_POLL_INTERVAL_MS", "30")
        .env("OTP_TIMEOUT_MS", "5000")
        .env("HEADLESS", "true");
    cmd
}

pub fn server_cmd(
    tmp: &TempDir,
    webdriver_url: &str,
    port: u16,
    cron_schedule: &str,
    results_file: &Path,
) -> Command {
    let mut cmd = clean_command(tmp.path());
    cmd.arg("server")
        .env("FINDEKS_TC", "12345678901")
        .env("FINDEKS_PASSWORD", "test_secret_pass_99")
        .env("WEBDRIVER_URL", webdriver_url)
        .env("WEBHOOK_HOST", "127.0.0.1")
        .env("WEBHOOK_PORT", port.to_string())
        .env("CRON_SCHEDULE", cron_schedule)
        .env("RESULTS_FILE", results_file)
        .env("OTP_TIMEOUT_MS", "5000")
        .env("HEADLESS", "true");
    cmd
}

pub async fn wait_for_results_len(
    results_file: &Path,
    min_len: usize,
    timeout: Duration,
) -> Vec<serde_json::Value> {
    let start = Instant::now();
    loop {
        if let Ok(raw) = std::fs::read_to_string(results_file) {
            if let Ok(serde_json::Value::Array(arr)) = serde_json::from_str(&raw) {
                if arr.len() >= min_len {
                    return arr;
                }
            }
        }
        assert!(
            start.elapsed() < timeout,
            "Timed out waiting for {} records in {}",
            min_len,
            results_file.display()
        );
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
}

pub async fn wait_for_png_in_dir(dir: &Path, timeout: Duration) -> Vec<PathBuf> {
    let start = Instant::now();
    loop {
        let pngs = find_png_files(dir);
        if !pngs.is_empty() {
            return pngs;
        }
        assert!(
            start.elapsed() < timeout,
            "Timed out waiting for error PNG in {}",
            dir.display()
        );
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
}
