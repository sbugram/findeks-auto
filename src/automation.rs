use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::browser::{BrowserSession, Selector};
use crate::config::Config;
use crate::error::{FindeksError, Result};
use crate::otp::OtpProvider;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScoreResult {
    pub score: String,
    pub label: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct StepDelays {
    pub after_open: Duration,
    pub after_login_click: Duration,
    pub after_security_next: Duration,
    pub after_otp_submit: Duration,
    pub after_kredi_notu_nav: Duration,
    pub after_devam_click: Duration,
    pub after_agreement_click: Duration,
    pub after_proceed_click: Duration,
    pub wait_tckn: Duration,
    pub wait_password: Duration,
    pub wait_login_btn: Duration,
    pub wait_security_next: Duration,
    pub wait_otp_field: Duration,
    pub wait_otp_submit: Duration,
    pub wait_kredi_notu: Duration,
    pub wait_devam: Duration,
    pub wait_agreement_1: Duration,
    pub wait_agreement_2: Duration,
    pub wait_proceed: Duration,
    pub wait_score: Duration,
    pub wait_score_label: Duration,
}

impl StepDelays {
    pub fn production() -> Self {
        Self {
            after_open: Duration::from_millis(1_500),
            after_login_click: Duration::from_millis(2_000),
            after_security_next: Duration::from_millis(2_000),
            after_otp_submit: Duration::from_millis(2_000),
            after_kredi_notu_nav: Duration::from_millis(2_000),
            after_devam_click: Duration::from_millis(2_000),
            after_agreement_click: Duration::from_millis(500),
            after_proceed_click: Duration::from_millis(3_000),
            wait_tckn: Duration::from_millis(15_000),
            wait_password: Duration::from_millis(15_000),
            wait_login_btn: Duration::from_millis(10_000),
            wait_security_next: Duration::from_millis(15_000),
            wait_otp_field: Duration::from_millis(30_000),
            wait_otp_submit: Duration::from_millis(10_000),
            wait_kredi_notu: Duration::from_millis(15_000),
            wait_devam: Duration::from_millis(10_000),
            wait_agreement_1: Duration::from_millis(15_000),
            wait_agreement_2: Duration::from_millis(10_000),
            wait_proceed: Duration::from_millis(10_000),
            wait_score: Duration::from_millis(20_000),
            wait_score_label: Duration::from_millis(15_000),
        }
    }

    pub fn zero() -> Self {
        let short = Duration::from_millis(50);
        Self {
            after_open: Duration::ZERO,
            after_login_click: Duration::ZERO,
            after_security_next: Duration::ZERO,
            after_otp_submit: Duration::ZERO,
            after_kredi_notu_nav: Duration::ZERO,
            after_devam_click: Duration::ZERO,
            after_agreement_click: Duration::ZERO,
            after_proceed_click: Duration::ZERO,
            wait_tckn: short,
            wait_password: short,
            wait_login_btn: short,
            wait_security_next: short,
            wait_otp_field: short,
            wait_otp_submit: short,
            wait_kredi_notu: short,
            wait_devam: short,
            wait_agreement_1: short,
            wait_agreement_2: short,
            wait_proceed: short,
            wait_score: short,
            wait_score_label: short,
        }
    }
}

pub struct FindeksAutomation;

impl FindeksAutomation {
    pub async fn run(
        config: &Config,
        session: Box<dyn BrowserSession>,
        otp_provider: &dyn OtpProvider,
        delays: StepDelays,
    ) -> Result<ScoreResult> {
        Self::run_with_connector(
            config,
            || async move { Ok(session) },
            otp_provider,
            delays,
        )
        .await
    }

    pub async fn run_with_connector<F, Fut>(
        config: &Config,
        connect_session: F,
        otp_provider: &dyn OtpProvider,
        delays: StepDelays,
    ) -> Result<ScoreResult>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<Box<dyn BrowserSession>>>,
    {
        otp_provider.prepare().await?;
        let session = connect_session().await?;
        Self::run_prepared(config, session, otp_provider, delays).await
    }

    async fn run_prepared(
        config: &Config,
        session: Box<dyn BrowserSession>,
        otp_provider: &dyn OtpProvider,
        delays: StepDelays,
    ) -> Result<ScoreResult> {
        let outcome =
            Self::run_steps_prepared(config, session.as_ref(), otp_provider, delays).await;

        match outcome {
            Ok(result) => {
                if let Err(close_err) = session.close().await {
                    tracing::warn!("Failed to close browser session cleanly: {close_err}");
                }
                Ok(result)
            }
            Err(mut err) => {
                let saved_path =
                    Self::capture_error_screenshot(session.as_ref(), &config.error_shots_dir).await;
                if let Some(ref path) = saved_path {
                    tracing::error!("Saved error screenshot to {}", path.display());
                    if let FindeksError::ScoreNotFound {
                        ref mut screenshot_path,
                        ..
                    } = err
                    {
                        *screenshot_path = Some(path.clone());
                    }
                }
                if let Err(close_err) = session.close().await {
                    tracing::warn!("Failed to close browser session cleanly: {close_err}");
                }
                Err(err)
            }
        }
    }

    async fn run_steps_prepared(
        config: &Config,
        session: &dyn BrowserSession,
        otp_provider: &dyn OtpProvider,
        delays: StepDelays,
    ) -> Result<ScoreResult> {
        // Step 1: Open login page & apply stealth
        session.inject_webdriver_stealth().await?;
        session
            .goto(&config.login_url)
            .await
            .map_err(|e| FindeksError::AutomationStep {
                step: "open_login_page",
                detail: e.to_string(),
            })?;
        session.inject_webdriver_stealth().await?;
        pause(delays.after_open).await;

        // Step 2: Enter T.C. Kimlik No
        let tckn_sel = Selector::Css("input#tckn".to_string());
        session
            .wait_displayed(&tckn_sel, delays.wait_tckn)
            .await
            .map_err(|e| FindeksError::AutomationStep {
                step: "wait_tckn",
                detail: e.to_string(),
            })?;
        session
            .clear_and_type(&tckn_sel, &config.tc_id)
            .await
            .map_err(|e| FindeksError::AutomationStep {
                step: "enter_tckn",
                detail: e.to_string(),
            })?;

        // Step 3: Enter password
        let pass_sel = Selector::Css("input#fake_password".to_string());
        session
            .wait_displayed(&pass_sel, delays.wait_password)
            .await
            .map_err(|e| FindeksError::AutomationStep {
                step: "wait_password",
                detail: e.to_string(),
            })?;
        session
            .clear_and_type(&pass_sel, &config.password)
            .await
            .map_err(|e| FindeksError::AutomationStep {
                step: "enter_password",
                detail: e.to_string(),
            })?;

        // Step 4: Click login button
        let login_btn = Selector::Css("button#normalGirisBtn".to_string());
        session
            .wait_clickable(&login_btn, delays.wait_login_btn)
            .await
            .map_err(|e| FindeksError::AutomationStep {
                step: "wait_login_button",
                detail: e.to_string(),
            })?;
        session
            .click(&login_btn)
            .await
            .map_err(|e| FindeksError::AutomationStep {
                step: "click_login",
                detail: e.to_string(),
            })?;
        pause(delays.after_login_click).await;

        // Step 5: Click security confirmation button (triggers SMS OTP)
        let sec_next_btn = Selector::Css("button#securityNextButton".to_string());
        session
            .wait_clickable(&sec_next_btn, delays.wait_security_next)
            .await
            .map_err(|e| FindeksError::AutomationStep {
                step: "wait_security_next",
                detail: e.to_string(),
            })?;
        session
            .click(&sec_next_btn)
            .await
            .map_err(|e| FindeksError::AutomationStep {
                step: "click_security_next",
                detail: e.to_string(),
            })?;
        pause(delays.after_security_next).await;

        // Step 6: Wait for OTP input field
        let otp_input = Selector::Css("input#otpGirilen".to_string());
        session
            .wait_displayed(&otp_input, delays.wait_otp_field)
            .await
            .map_err(|e| FindeksError::AutomationStep {
                step: "wait_for_otp_field",
                detail: format!("OTP input field (input#otpGirilen) did not appear. {e}"),
            })?;

        // Step 7: Wait for 6-digit OTP
        let otp = otp_provider
            .wait_for_otp(Duration::from_millis(config.otp_timeout_ms))
            .await?;

        // Step 8: Enter & submit OTP
        session
            .clear_and_type(&otp_input, &otp)
            .await
            .map_err(|e| FindeksError::AutomationStep {
                step: "enter_otp",
                detail: e.to_string(),
            })?;
        let otp_next_btn = Selector::Css("button#otpNextButton".to_string());
        session
            .wait_clickable(&otp_next_btn, delays.wait_otp_submit)
            .await
            .map_err(|e| FindeksError::AutomationStep {
                step: "wait_otp_submit",
                detail: e.to_string(),
            })?;
        session
            .click(&otp_next_btn)
            .await
            .map_err(|e| FindeksError::AutomationStep {
                step: "submit_otp",
                detail: e.to_string(),
            })?;
        pause(delays.after_otp_submit).await;

        // Step 9: Navigate to Kredi Notu
        let kredi_notu_link = Selector::Css("a#cmdLnk_kendiKrediNotum".to_string());
        session
            .wait_clickable(&kredi_notu_link, delays.wait_kredi_notu)
            .await
            .map_err(|e| FindeksError::AutomationStep {
                step: "wait_kredi_notu_link",
                detail: e.to_string(),
            })?;
        session
            .click(&kredi_notu_link)
            .await
            .map_err(|e| FindeksError::AutomationStep {
                step: "navigate_kredi_notu",
                detail: e.to_string(),
            })?;
        pause(delays.after_kredi_notu_nav).await;

        // Step 10: Click first Devam button (with XPath fallback)
        let devam_candidates = [
            Selector::Css("button#devamBtn".to_string()),
            Selector::XPath("//button[contains(normalize-space(.), 'Devam')]".to_string()),
        ];
        let devam_sel = session
            .wait_clickable_any(&devam_candidates, delays.wait_devam)
            .await
            .map_err(|e| FindeksError::AutomationStep {
                step: "wait_devam",
                detail: e.to_string(),
            })?;
        session
            .click(&devam_sel)
            .await
            .map_err(|e| FindeksError::AutomationStep {
                step: "click_devam",
                detail: e.to_string(),
            })?;
        pause(delays.after_devam_click).await;

        // Step 11: Accept two legal agreements via JS click (hidden PrimeFaces checkboxes)
        let agreement_1 = Selector::Css("input#sozlesmeOncesiBilgilendirmeFormuId".to_string());
        session
            .wait_exists(&agreement_1, delays.wait_agreement_1)
            .await
            .map_err(|e| FindeksError::AutomationStep {
                step: "wait_agreement_1",
                detail: e.to_string(),
            })?;
        session
            .js_click(&agreement_1)
            .await
            .map_err(|e| FindeksError::AutomationStep {
                step: "accept_agreement_1",
                detail: e.to_string(),
            })?;
        pause(delays.after_agreement_click).await;

        let agreement_2 = Selector::Css(r#"input[id*="hizmetSozlesmesiOnay"]"#.to_string());
        session
            .wait_exists(&agreement_2, delays.wait_agreement_2)
            .await
            .map_err(|e| FindeksError::AutomationStep {
                step: "wait_agreement_2",
                detail: e.to_string(),
            })?;
        session
            .js_click(&agreement_2)
            .await
            .map_err(|e| FindeksError::AutomationStep {
                step: "accept_agreement_2",
                detail: e.to_string(),
            })?;
        pause(delays.after_agreement_click).await;

        // Step 12: Click final proceed button
        let proceed_sel = session
            .wait_clickable_any(&config.proceed_selectors, delays.wait_proceed)
            .await
            .map_err(|e| FindeksError::AutomationStep {
                step: "wait_proceed",
                detail: e.to_string(),
            })?;
        session
            .click(&proceed_sel)
            .await
            .map_err(|e| FindeksError::AutomationStep {
                step: "click_proceed",
                detail: e.to_string(),
            })?;
        pause(delays.after_proceed_click).await;

        // Step 13: Extract credit score (required non-empty) & optional label
        let score_match = session
            .try_find_first_text(&config.score_selectors, delays.wait_score)
            .await
            .map_err(|e| FindeksError::AutomationStep {
                step: "extract_score",
                detail: e.to_string(),
            })?;

        let (matched_selector, score) = match score_match {
            Some((sel, text)) if !text.trim().is_empty() => (sel, text.trim().to_string()),
            _ => {
                let diag = session
                    .inspect_score_diagnostics()
                    .await
                    .unwrap_or_default();
                if diag.has_non_zero_canvas {
                    tracing::warn!(
                        "Possible <canvas>-rendered credit score detected ({} canvas element(s)).",
                        diag.canvas_elements.len()
                    );
                }
                return Err(FindeksError::ScoreNotFound {
                    diagnostics: diag.summary(),
                    screenshot_path: None,
                });
            }
        };

        tracing::info!("Extracted credit score using selector '{matched_selector}'.");

        let label = match session
            .try_find_first_text(&config.score_label_selectors, delays.wait_score_label)
            .await
        {
            Ok(Some((label_sel, raw_label))) => {
                let trimmed = raw_label.trim().to_string();
                if trimmed.is_empty() {
                    None
                } else {
                    tracing::info!("Extracted score label using selector '{label_sel}'.");
                    Some(trimmed)
                }
            }
            Ok(None) => None,
            Err(err) => {
                tracing::warn!("Optional score label lookup failed: {err}");
                None
            }
        };

        Ok(ScoreResult { score, label })
    }

    async fn capture_error_screenshot(
        session: &dyn BrowserSession,
        error_shots_dir: &Path,
    ) -> Option<PathBuf> {
        let bytes = match session.screenshot_png().await {
            Ok(bytes) => bytes,
            Err(err) => {
                tracing::warn!("Failed to capture error screenshot: {err}");
                return None;
            }
        };

        if let Err(err) = std::fs::create_dir_all(error_shots_dir) {
            tracing::warn!(
                "Failed to create error screenshot directory '{}': {err}",
                error_shots_dir.display()
            );
            return None;
        }

        let unix_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let file_path = error_shots_dir.join(format!("error_{unix_ms}.png"));
        if let Err(err) = std::fs::write(&file_path, &bytes) {
            tracing::warn!(
                "Failed to write error screenshot '{}': {err}",
                file_path.display()
            );
            return None;
        }
        Some(file_path)
    }
}

async fn pause(duration: Duration) {
    if !duration.is_zero() {
        tokio::time::sleep(duration).await;
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};
    use std::sync::{Arc, Mutex};

    use crate::browser::DomDiagnostics;
    use crate::config::{
        default_proceed_selectors, default_score_label_selectors, default_score_selectors, RunMode,
    };
    use crate::otp::BoxFuture;

    use super::*;

    #[derive(Default)]
    struct MockState {
        calls: Vec<String>,
        clickable_selectors: HashSet<String>,
        text_by_selector: HashMap<String, String>,
        fail_wait_displayed_on: Option<String>,
        fail_wait_clickable_on: Option<String>,
        diagnostics: DomDiagnostics,
        screenshot_bytes: Vec<u8>,
        closed: bool,
    }

    struct MockBrowserSession {
        state: Arc<Mutex<MockState>>,
    }

    impl MockBrowserSession {
        fn new(state: Arc<Mutex<MockState>>) -> Self {
            Self { state }
        }
    }

    impl BrowserSession for MockBrowserSession {
        fn goto(&self, url: &str) -> BoxFuture<'_, Result<()>> {
            let state = Arc::clone(&self.state);
            let url = url.to_string();
            Box::pin(async move {
                state.lock().unwrap().calls.push(format!("goto:{url}"));
                Ok(())
            })
        }

        fn inject_webdriver_stealth(&self) -> BoxFuture<'_, Result<()>> {
            let state = Arc::clone(&self.state);
            Box::pin(async move {
                state.lock().unwrap().calls.push("stealth".to_string());
                Ok(())
            })
        }

        fn current_url(&self) -> BoxFuture<'_, Result<String>> {
            let state = Arc::clone(&self.state);
            Box::pin(async move { Ok(state.lock().unwrap().diagnostics.url.clone()) })
        }

        fn page_title(&self) -> BoxFuture<'_, Result<String>> {
            let state = Arc::clone(&self.state);
            Box::pin(async move { Ok(state.lock().unwrap().diagnostics.title.clone()) })
        }

        fn wait_displayed(
            &self,
            selector: &Selector,
            _timeout: Duration,
        ) -> BoxFuture<'_, Result<()>> {
            let state = Arc::clone(&self.state);
            let sel = selector.to_string();
            Box::pin(async move {
                let mut guard = state.lock().unwrap();
                guard.calls.push(format!("wait_displayed:{sel}"));
                if guard.fail_wait_displayed_on.as_deref() == Some(&sel) {
                    return Err(FindeksError::Browser(format!(
                        "mock timeout waiting displayed for {sel}"
                    )));
                }
                Ok(())
            })
        }

        fn wait_clickable(
            &self,
            selector: &Selector,
            _timeout: Duration,
        ) -> BoxFuture<'_, Result<()>> {
            let state = Arc::clone(&self.state);
            let sel = selector.to_string();
            Box::pin(async move {
                let mut guard = state.lock().unwrap();
                guard.calls.push(format!("wait_clickable:{sel}"));
                if guard.fail_wait_clickable_on.as_deref() == Some(&sel) {
                    return Err(FindeksError::Browser(format!(
                        "mock timeout waiting clickable for {sel}"
                    )));
                }
                Ok(())
            })
        }

        fn wait_exists(&self, selector: &Selector, _timeout: Duration) -> BoxFuture<'_, Result<()>> {
            let state = Arc::clone(&self.state);
            let sel = selector.to_string();
            Box::pin(async move {
                state
                    .lock()
                    .unwrap()
                    .calls
                    .push(format!("wait_exists:{sel}"));
                Ok(())
            })
        }

        fn clear_and_type(&self, selector: &Selector, value: &str) -> BoxFuture<'_, Result<()>> {
            let state = Arc::clone(&self.state);
            let sel = selector.to_string();
            let value = value.to_string();
            Box::pin(async move {
                state
                    .lock()
                    .unwrap()
                    .calls
                    .push(format!("type:{sel}={value}"));
                Ok(())
            })
        }

        fn click(&self, selector: &Selector) -> BoxFuture<'_, Result<()>> {
            let state = Arc::clone(&self.state);
            let sel = selector.to_string();
            Box::pin(async move {
                let mut guard = state.lock().unwrap();
                guard.calls.push(format!("click:{sel}"));
                // Simulate page transition consuming the clicked transition button.
                guard.clickable_selectors.remove(&sel);
                Ok(())
            })
        }

        fn js_click(&self, selector: &Selector) -> BoxFuture<'_, Result<()>> {
            let state = Arc::clone(&self.state);
            let sel = selector.to_string();
            Box::pin(async move {
                state.lock().unwrap().calls.push(format!("js_click:{sel}"));
                Ok(())
            })
        }

        fn try_find_first_text(
            &self,
            selectors: &[Selector],
            _timeout: Duration,
        ) -> BoxFuture<'_, Result<Option<(String, String)>>> {
            let state = Arc::clone(&self.state);
            let selectors = selectors.to_vec();
            Box::pin(async move {
                let mut guard = state.lock().unwrap();
                guard.calls.push("try_find_first_text".to_string());
                for sel in selectors {
                    let key = sel.to_string();
                    if let Some(txt) = guard.text_by_selector.get(&key) {
                        if !txt.trim().is_empty() {
                            return Ok(Some((key, txt.clone())));
                        }
                    }
                }
                Ok(None)
            })
        }

        fn wait_clickable_any(
            &self,
            selectors: &[Selector],
            _timeout: Duration,
        ) -> BoxFuture<'_, Result<Selector>> {
            let state = Arc::clone(&self.state);
            let selectors = selectors.to_vec();
            Box::pin(async move {
                let mut guard = state.lock().unwrap();
                guard.calls.push("wait_clickable_any".to_string());
                for sel in selectors {
                    if guard.clickable_selectors.contains(sel.as_str()) {
                        return Ok(sel);
                    }
                }
                Err(FindeksError::Browser(
                    "no mock selector was clickable".to_string(),
                ))
            })
        }

        fn inspect_score_diagnostics(&self) -> BoxFuture<'_, Result<DomDiagnostics>> {
            let state = Arc::clone(&self.state);
            Box::pin(async move {
                let mut guard = state.lock().unwrap();
                guard.calls.push("inspect_score_diagnostics".to_string());
                Ok(guard.diagnostics.clone())
            })
        }

        fn screenshot_png(&self) -> BoxFuture<'_, Result<Vec<u8>>> {
            let state = Arc::clone(&self.state);
            Box::pin(async move {
                let mut guard = state.lock().unwrap();
                guard.calls.push("screenshot_png".to_string());
                Ok(guard.screenshot_bytes.clone())
            })
        }

        fn close(self: Box<Self>) -> BoxFuture<'static, Result<()>> {
            let state = Arc::clone(&self.state);
            Box::pin(async move {
                let mut guard = state.lock().unwrap();
                guard.calls.push("close".to_string());
                guard.closed = true;
                Ok(())
            })
        }
    }

    struct MockOtpProvider {
        calls: Arc<Mutex<Vec<String>>>,
        otp: Result<String>,
    }

    impl OtpProvider for MockOtpProvider {
        fn prepare(&self) -> BoxFuture<'_, Result<()>> {
            let calls = Arc::clone(&self.calls);
            Box::pin(async move {
                calls.lock().unwrap().push("otp_prepare".to_string());
                Ok(())
            })
        }

        fn wait_for_otp(&self, _timeout: Duration) -> BoxFuture<'_, Result<String>> {
            let calls = Arc::clone(&self.calls);
            let res = match &self.otp {
                Ok(v) => Ok(v.clone()),
                Err(e) => Err(FindeksError::Browser(e.to_string())),
            };
            Box::pin(async move {
                calls.lock().unwrap().push("otp_wait".to_string());
                res
            })
        }
    }

    fn test_config(error_shots_dir: PathBuf) -> Config {
        Config {
            mode: RunMode::Serverless,
            tc_id: "12345678901".to_string(),
            password: "super-secret-password".to_string(),
            login_url: "https://isube.findeks.com/ers/login.xhtml".to_string(),
            upstash_url: Some("https://abc.upstash.io".to_string()),
            upstash_token: Some("upstash-secret-token".to_string()),
            otp_timeout_ms: 180_000,
            otp_poll_interval_ms: 5_000,
            webhook_host: "0.0.0.0".to_string(),
            webhook_port: 3000,
            cron_schedule: "0 0 9 * * Tue".to_string(),
            results_file: PathBuf::from("./data/results.json"),
            error_shots_dir,
            webdriver_url: None,
            headless: true,
            score_selectors: default_score_selectors(),
            score_label_selectors: default_score_label_selectors(),
            proceed_selectors: default_proceed_selectors(),
        }
    }

    #[tokio::test]
    async fn happy_path_full_sequence_and_close() {
        let temp = tempfile::tempdir().expect("tempdir");
        let shots_dir = temp.path().join("errorShots");
        let cfg = test_config(shots_dir.clone());

        let state = Arc::new(Mutex::new(MockState {
            clickable_selectors: HashSet::from([
                "button#devamBtn".to_string(),
                "button#devamBtn2".to_string(),
            ]),
            text_by_selector: HashMap::from([
                (r#"[class*="scoreValue"]"#.to_string(), "  1650  ".to_string()),
                (r#"[class*="score-label"]"#.to_string(), "Çok İyi".to_string()),
            ]),
            screenshot_bytes: b"PNG".to_vec(),
            ..MockState::default()
        }));

        let otp_calls = Arc::new(Mutex::new(Vec::new()));
        let otp = MockOtpProvider {
            calls: Arc::clone(&otp_calls),
            otp: Ok("654321".to_string()),
        };

        let result = FindeksAutomation::run(
            &cfg,
            Box::new(MockBrowserSession::new(Arc::clone(&state))),
            &otp,
            StepDelays::zero(),
        )
        .await
        .expect("happy path must succeed");

        assert_eq!(result.score, "1650");
        assert_eq!(result.label.as_deref(), Some("Çok İyi"));
        assert!(!shots_dir.exists(), "no error screenshot directory on success");

        assert_eq!(
            *otp_calls.lock().unwrap(),
            vec!["otp_prepare", "otp_wait"]
        );

        let guard = state.lock().unwrap();
        assert!(guard.closed);
        assert_eq!(
            guard.calls,
            vec![
                "stealth",
                "goto:https://isube.findeks.com/ers/login.xhtml",
                "stealth",
                "wait_displayed:input#tckn",
                "type:input#tckn=12345678901",
                "wait_displayed:input#fake_password",
                "type:input#fake_password=super-secret-password",
                "wait_clickable:button#normalGirisBtn",
                "click:button#normalGirisBtn",
                "wait_clickable:button#securityNextButton",
                "click:button#securityNextButton",
                "wait_displayed:input#otpGirilen",
                "type:input#otpGirilen=654321",
                "wait_clickable:button#otpNextButton",
                "click:button#otpNextButton",
                "wait_clickable:a#cmdLnk_kendiKrediNotum",
                "click:a#cmdLnk_kendiKrediNotum",
                "wait_clickable_any",
                "click:button#devamBtn",
                "wait_exists:input#sozlesmeOncesiBilgilendirmeFormuId",
                "js_click:input#sozlesmeOncesiBilgilendirmeFormuId",
                r#"wait_exists:input[id*="hizmetSozlesmesiOnay"]"#,
                r#"js_click:input[id*="hizmetSozlesmesiOnay"]"#,
                "wait_clickable_any",
                "click:button#devamBtn2",
                "try_find_first_text",
                "try_find_first_text",
                "close",
            ]
        );
    }

    #[tokio::test]
    async fn fallback_selectors_and_missing_label() {
        let temp = tempfile::tempdir().expect("tempdir");
        let cfg = test_config(temp.path().join("errorShots"));

        let state = Arc::new(Mutex::new(MockState {
            clickable_selectors: HashSet::from([
                "//button[contains(normalize-space(.), 'Devam')]".to_string(),
                "//button[contains(normalize-space(.), 'Ödemeyi Gerçekleştir')]".to_string(),
            ]),
            text_by_selector: HashMap::from([(
                ".score-number".to_string(),
                "1720".to_string(),
            )]),
            ..MockState::default()
        }));

        let otp = MockOtpProvider {
            calls: Arc::new(Mutex::new(Vec::new())),
            otp: Ok("112233".to_string()),
        };

        let result = FindeksAutomation::run(
            &cfg,
            Box::new(MockBrowserSession::new(Arc::clone(&state))),
            &otp,
            StepDelays::zero(),
        )
        .await
        .expect("fallback selectors must succeed");

        assert_eq!(result.score, "1720");
        assert_eq!(result.label, None);

        let guard = state.lock().unwrap();
        assert!(guard.closed);
        assert!(guard
            .calls
            .contains(&"click://button[contains(normalize-space(.), 'Devam')]".to_string()));
        assert!(guard.calls.contains(
            &"click://button[contains(normalize-space(.), 'Ödemeyi Gerçekleştir')]".to_string()
        ));
    }

    #[tokio::test]
    async fn missing_score_runs_canvas_diagnostics_saves_png_and_closes() {
        let temp = tempfile::tempdir().expect("tempdir");
        let shots_dir = temp.path().join("nested/errorShots");
        let cfg = test_config(shots_dir.clone());

        let state = Arc::new(Mutex::new(MockState {
            clickable_selectors: HashSet::from([
                "button#devamBtn".to_string(),
                "button#devamBtn2".to_string(),
            ]),
            diagnostics: DomDiagnostics {
                url: "https://isube.findeks.com/score".to_string(),
                title: "Findeks Kredi Notu".to_string(),
                score_candidates: vec!["div.scoreBox: \"\"".to_string()],
                canvas_elements: vec!["canvas#gaugeChart (320x180)".to_string()],
                has_non_zero_canvas: true,
            },
            screenshot_bytes: vec![0x89, 0x50, 0x4E, 0x47],
            ..MockState::default()
        }));

        let otp = MockOtpProvider {
            calls: Arc::new(Mutex::new(Vec::new())),
            otp: Ok("998877".to_string()),
        };

        let err = FindeksAutomation::run(
            &cfg,
            Box::new(MockBrowserSession::new(Arc::clone(&state))),
            &otp,
            StepDelays::zero(),
        )
        .await
        .expect_err("missing score must fail loudly");

        match err {
            FindeksError::ScoreNotFound {
                diagnostics,
                screenshot_path,
            } => {
                assert!(diagnostics.contains("Possible <canvas>-rendered credit score detected"));
                assert!(diagnostics.contains("canvas#gaugeChart (320x180)"));
                assert!(!diagnostics.contains(&cfg.tc_id));
                assert!(!diagnostics.contains(&cfg.password));
                assert!(!diagnostics.contains("upstash-secret-token"));
                let path = screenshot_path.expect("screenshot path must be populated");
                assert!(path.exists());
                assert!(path.starts_with(&shots_dir));
                assert_eq!(std::fs::read(&path).unwrap(), vec![0x89, 0x50, 0x4E, 0x47]);
            }
            other => panic!("expected ScoreNotFound, got {other:?}"),
        }

        let guard = state.lock().unwrap();
        assert!(guard.closed);
        assert!(guard.calls.contains(&"inspect_score_diagnostics".to_string()));
        assert!(guard.calls.contains(&"screenshot_png".to_string()));
    }

    #[tokio::test]
    async fn mid_step_failure_saves_png_and_always_closes() {
        let temp = tempfile::tempdir().expect("tempdir");
        let shots_dir = temp.path().join("errorShots");
        let cfg = test_config(shots_dir.clone());

        let state = Arc::new(Mutex::new(MockState {
            fail_wait_displayed_on: Some("input#otpGirilen".to_string()),
            screenshot_bytes: b"PNG_ERR".to_vec(),
            ..MockState::default()
        }));

        let otp = MockOtpProvider {
            calls: Arc::new(Mutex::new(Vec::new())),
            otp: Ok("123456".to_string()),
        };

        let err = FindeksAutomation::run(
            &cfg,
            Box::new(MockBrowserSession::new(Arc::clone(&state))),
            &otp,
            StepDelays::zero(),
        )
        .await
        .expect_err("missing otp input must fail");

        match err {
            FindeksError::AutomationStep { step, detail } => {
                assert_eq!(step, "wait_for_otp_field");
                assert!(detail.contains("OTP input field (input#otpGirilen) did not appear."));
            }
            other => panic!("expected AutomationStep, got {other:?}"),
        }

        let guard = state.lock().unwrap();
        assert!(guard.closed);
        assert!(guard.calls.contains(&"screenshot_png".to_string()));
        let entries: Vec<_> = std::fs::read_dir(&shots_dir)
            .expect("errorShots dir created")
            .collect();
        assert_eq!(entries.len(), 1);
    }

    #[tokio::test]
    async fn run_with_connector_prepares_before_connecting_and_only_once() {
        let temp = tempfile::tempdir().expect("tempdir");
        let cfg = test_config(temp.path().join("errorShots"));

        let events = Arc::new(Mutex::new(Vec::<String>::new()));
        let otp = MockOtpProvider {
            calls: Arc::clone(&events),
            otp: Ok("654321".to_string()),
        };

        let browser_state = Arc::new(Mutex::new(MockState {
            clickable_selectors: HashSet::from([
                "button#devamBtn".to_string(),
                "button#devamBtn2".to_string(),
            ]),
            text_by_selector: HashMap::from([
                (r#"[class*="scoreValue"]"#.to_string(), "1695".to_string()),
                (r#"[class*="score-label"]"#.to_string(), "Çok İyi".to_string()),
            ]),
            ..MockState::default()
        }));

        let connect_events = Arc::clone(&events);
        let connect_browser_state = Arc::clone(&browser_state);
        let result = FindeksAutomation::run_with_connector(
            &cfg,
            || async move {
                assert_eq!(
                    *connect_events.lock().unwrap(),
                    vec!["otp_prepare".to_string()],
                    "otp_prepare must run once strictly before connect_session"
                );
                connect_events
                    .lock()
                    .unwrap()
                    .push("connect_session".to_string());
                Ok(Box::new(MockBrowserSession::new(connect_browser_state))
                    as Box<dyn BrowserSession>)
            },
            &otp,
            StepDelays::zero(),
        )
        .await
        .expect("run_with_connector must succeed");

        assert_eq!(result.score, "1695");
        assert_eq!(result.label.as_deref(), Some("Çok İyi"));
        assert_eq!(
            *events.lock().unwrap(),
            vec![
                "otp_prepare".to_string(),
                "connect_session".to_string(),
                "otp_wait".to_string(),
            ]
        );

        let guard = browser_state.lock().unwrap();
        assert!(guard.closed);
        assert_eq!(guard.calls.first().map(String::as_str), Some("stealth"));
        assert!(guard
            .calls
            .contains(&"type:input#otpGirilen=654321".to_string()));
    }

    #[tokio::test]
    async fn run_with_connector_propagates_connect_error_without_running_steps() {
        let temp = tempfile::tempdir().expect("tempdir");
        let shots_dir = temp.path().join("errorShots");
        let cfg = test_config(shots_dir.clone());

        let events = Arc::new(Mutex::new(Vec::<String>::new()));
        let otp = MockOtpProvider {
            calls: Arc::clone(&events),
            otp: Ok("654321".to_string()),
        };

        let connect_events = Arc::clone(&events);
        let err = FindeksAutomation::run_with_connector(
            &cfg,
            || async move {
                connect_events
                    .lock()
                    .unwrap()
                    .push("connect_session".to_string());
                Err(FindeksError::Browser(
                    "webdriver session creation failed".to_string(),
                ))
            },
            &otp,
            StepDelays::zero(),
        )
        .await
        .expect_err("connect failure must propagate");

        match err {
            FindeksError::Browser(msg) => {
                assert_eq!(msg, "webdriver session creation failed");
            }
            other => panic!("expected Browser error, got {other:?}"),
        }

        assert_eq!(
            *events.lock().unwrap(),
            vec!["otp_prepare".to_string(), "connect_session".to_string()]
        );
        assert!(
            !shots_dir.exists(),
            "no error screenshot directory when session never connected"
        );
    }
}
