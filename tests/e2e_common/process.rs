use std::io::Read;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use regex::Regex;

const STRIPPED_ENV_VARS: &[&str] = &[
    "http_proxy",
    "HTTP_PROXY",
    "https_proxy",
    "HTTPS_PROXY",
    "all_proxy",
    "ALL_PROXY",
    "no_proxy",
    "NO_PROXY",
    "FINDEKS_TC",
    "FINDEKS_TC_ID",
    "FINDEKS_PASSWORD",
    "FINDEKS_LOGIN_URL",
    "FINDEKS_MODE",
    "FINDEKS_SCORE_SELECTORS",
    "FINDEKS_SCORE_LABEL_SELECTORS",
    "FINDEKS_PROCEED_SELECTORS",
    "UPSTASH_URL",
    "UPSTASH_TOKEN",
    "OTP_TIMEOUT_MS",
    "OTP_POLL_INTERVAL_MS",
    "WEBHOOK_HOST",
    "WEBHOOK_PORT",
    "CRON_SCHEDULE",
    "RESULTS_FILE",
    "ERROR_SHOTS_DIR",
    "WEBDRIVER_URL",
    "HEADLESS",
    "CI",
    "RUST_LOG",
];

pub fn findeks_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_findeks-auto"))
}

pub fn clean_command(cwd: &Path) -> Command {
    let mut cmd = Command::new(findeks_bin());
    cmd.current_dir(cwd);
    for var in STRIPPED_ENV_VARS {
        cmd.env_remove(var);
    }
    cmd
}

pub fn no_proxy_client() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .expect("build no_proxy reqwest client")
}

pub fn allocate_ephemeral_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
    listener.local_addr().expect("ephemeral local addr").port()
}

#[derive(Debug, Clone)]
pub struct CliOutput {
    pub exit_code: Option<i32>,
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

impl CliOutput {
    pub fn combined(&self) -> String {
        format!("{}\n{}", self.stdout, self.stderr)
    }
}

fn spawn_pipe_reader<R: Read + Send + 'static>(mut reader: R, sink: Arc<Mutex<String>>) -> JoinHandle<()> {
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let chunk = String::from_utf8_lossy(&buf[..n]);
                    sink.lock().unwrap().push_str(&chunk);
                }
            }
        }
    })
}

pub async fn run_cli_with_timeout(mut cmd: Command, timeout: Duration) -> CliOutput {
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().expect("spawn findeks-auto CLI");

    let stdout_buf = Arc::new(Mutex::new(String::new()));
    let stderr_buf = Arc::new(Mutex::new(String::new()));

    let out_handle = child
        .stdout
        .take()
        .map(|s| spawn_pipe_reader(s, Arc::clone(&stdout_buf)));
    let err_handle = child
        .stderr
        .take()
        .map(|s| spawn_pipe_reader(s, Arc::clone(&stderr_buf)));

    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) => {
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            Err(_) => break None,
        }
    };

    if let Some(h) = out_handle {
        let _ = h.join();
    }
    if let Some(h) = err_handle {
        let _ = h.join();
    }

    let stdout = stdout_buf.lock().unwrap().clone();
    let stderr = stderr_buf.lock().unwrap().clone();
    let (exit_code, success) = match status {
        Some(st) => (st.code(), st.success()),
        None => (None, false),
    };
    assert!(
        status.is_some(),
        "findeks-auto CLI timed out after {:?}.\nSTDOUT:\n{}\nSTDERR:\n{}",
        timeout,
        stdout,
        stderr
    );

    CliOutput {
        exit_code,
        success,
        stdout,
        stderr,
    }
}

pub struct ChildGuard {
    child: Option<Child>,
    stdout_buf: Arc<Mutex<String>>,
    stderr_buf: Arc<Mutex<String>>,
    out_thread: Option<JoinHandle<()>>,
    err_thread: Option<JoinHandle<()>>,
}

impl ChildGuard {
    pub fn spawn(mut cmd: Command) -> Self {
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = cmd.spawn().expect("spawn findeks-auto server");
        let stdout_buf = Arc::new(Mutex::new(String::new()));
        let stderr_buf = Arc::new(Mutex::new(String::new()));

        let out_thread = child
            .stdout
            .take()
            .map(|s| spawn_pipe_reader(s, Arc::clone(&stdout_buf)));
        let err_thread = child
            .stderr
            .take()
            .map(|s| spawn_pipe_reader(s, Arc::clone(&stderr_buf)));

        Self {
            child: Some(child),
            stdout_buf,
            stderr_buf,
            out_thread,
            err_thread,
        }
    }

    pub fn stdout(&self) -> String {
        self.stdout_buf.lock().unwrap().clone()
    }

    pub fn stderr(&self) -> String {
        self.stderr_buf.lock().unwrap().clone()
    }

    pub fn combined_logs(&self) -> String {
        format!("{}\n{}", self.stdout(), self.stderr())
    }

    pub fn try_wait(&mut self) -> Option<std::process::ExitStatus> {
        self.child.as_mut().and_then(|c| c.try_wait().ok().flatten())
    }

    pub async fn wait_for_exit(&mut self, timeout: Duration) -> Option<std::process::ExitStatus> {
        let start = Instant::now();
        loop {
            if let Some(st) = self.try_wait() {
                return Some(st);
            }
            if start.elapsed() >= timeout {
                return None;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    pub async fn discover_bound_port(&mut self, timeout: Duration) -> Result<u16, String> {
        let primary_re = Regex::new(r"Webhook Server\s*:\s*http://[^:]+:(\d+)").unwrap();
        let fallback_re = Regex::new(r"(?:127\.0\.0\.1|0\.0\.0\.0|localhost):(\d+)").unwrap();
        let start = Instant::now();
        loop {
            if let Some(st) = self.try_wait() {
                return Err(format!(
                    "Server exited prematurely ({st}) before logging port.\nLogs:\n{}",
                    self.combined_logs()
                ));
            }
            let logs = self.combined_logs();
            for cap in primary_re.captures_iter(&logs) {
                if let Ok(p) = cap[1].parse::<u16>() {
                    if p > 0 {
                        return Ok(p);
                    }
                }
            }
            if start.elapsed() >= timeout {
                if !logs.contains("Webhook Server") {
                    for cap in fallback_re.captures_iter(&logs) {
                        if let Ok(p) = cap[1].parse::<u16>() {
                            if p > 0 {
                                return Ok(p);
                            }
                        }
                    }
                }
                return Err(format!(
                    "Timed out discovering bound port from server logs.\nLogs:\n{}",
                    logs
                ));
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    pub async fn wait_for_health(&mut self, port: u16, timeout: Duration) -> Result<(), String> {
        let client = no_proxy_client();
        let url = format!("http://127.0.0.1:{port}/health");
        let start = Instant::now();
        loop {
            if let Some(st) = self.try_wait() {
                return Err(format!(
                    "Server exited prematurely ({st}) while waiting for /health.\nLogs:\n{}",
                    self.combined_logs()
                ));
            }
            if let Ok(resp) = client.get(&url).send().await {
                if resp.status().is_success() {
                    return Ok(());
                }
            }
            if start.elapsed() >= timeout {
                return Err(format!(
                    "Timed out waiting for {url} to become healthy.\nLogs:\n{}",
                    self.combined_logs()
                ));
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    }

    pub fn kill_and_wait(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        if let Some(h) = self.out_thread.take() {
            let _ = h.join();
        }
        if let Some(h) = self.err_thread.take() {
            let _ = h.join();
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        self.kill_and_wait();
    }
}
