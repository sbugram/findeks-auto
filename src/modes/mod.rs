pub mod local_server;
pub mod serverless;

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use serde_json::json;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use crate::automation::StepDelays;
    use crate::browser::{BrowserSession, DomDiagnostics, Selector};
    use crate::config::{
        default_proceed_selectors, default_score_label_selectors, default_score_selectors, Config,
        RunMode,
    };
    use crate::error::{FindeksError, Result};
    use crate::modes::local_server::run_local_automation_once;
    use crate::modes::serverless::{run_serverless_with, run_serverless_with_connector};
    use crate::otp::BoxFuture;
    use crate::persistence::{ResultRecord, ResultSaver};
    use crate::server::state::OtpHub;
    use crate::upstash::UpstashClient;

    #[derive(Default)]
    struct MockBrowserState {
        clickable: HashSet<String>,
        texts: HashMap<String, String>,
        screenshot_bytes: Vec<u8>,
        fail_on_step_selector: Option<String>,
        closed: bool,
    }

    struct MockBrowser {
        state: Arc<Mutex<MockBrowserState>>,
    }

    impl MockBrowser {
        fn new(state: Arc<Mutex<MockBrowserState>>) -> Self {
            Self { state }
        }
    }

    impl BrowserSession for MockBrowser {
        fn goto(&self, _url: &str) -> BoxFuture<'_, Result<()>> {
            Box::pin(async { Ok(()) })
        }

        fn inject_webdriver_stealth(&self) -> BoxFuture<'_, Result<()>> {
            Box::pin(async { Ok(()) })
        }

        fn current_url(&self) -> BoxFuture<'_, Result<String>> {
            Box::pin(async { Ok("https://isube.findeks.com/ers/dashboard".to_string()) })
        }

        fn page_title(&self) -> BoxFuture<'_, Result<String>> {
            Box::pin(async { Ok("Findeks".to_string()) })
        }

        fn wait_displayed(
            &self,
            selector: &Selector,
            _timeout: Duration,
        ) -> BoxFuture<'_, Result<()>> {
            let state = Arc::clone(&self.state);
            let sel = selector.as_str().to_string();
            Box::pin(async move {
                if state.lock().unwrap().fail_on_step_selector.as_deref() == Some(&sel) {
                    return Err(FindeksError::Browser(format!("mock failure on {sel}")));
                }
                Ok(())
            })
        }

        fn wait_clickable(
            &self,
            _selector: &Selector,
            _timeout: Duration,
        ) -> BoxFuture<'_, Result<()>> {
            Box::pin(async { Ok(()) })
        }

        fn wait_exists(
            &self,
            _selector: &Selector,
            _timeout: Duration,
        ) -> BoxFuture<'_, Result<()>> {
            Box::pin(async { Ok(()) })
        }

        fn clear_and_type(&self, _selector: &Selector, _value: &str) -> BoxFuture<'_, Result<()>> {
            Box::pin(async { Ok(()) })
        }

        fn click(&self, selector: &Selector) -> BoxFuture<'_, Result<()>> {
            let state = Arc::clone(&self.state);
            let sel = selector.as_str().to_string();
            Box::pin(async move {
                state.lock().unwrap().clickable.remove(&sel);
                Ok(())
            })
        }

        fn js_click(&self, _selector: &Selector) -> BoxFuture<'_, Result<()>> {
            Box::pin(async { Ok(()) })
        }

        fn try_find_first_text(
            &self,
            selectors: &[Selector],
            _timeout: Duration,
        ) -> BoxFuture<'_, Result<Option<(String, String)>>> {
            let state = Arc::clone(&self.state);
            let selectors = selectors.to_vec();
            Box::pin(async move {
                let guard = state.lock().unwrap();
                for sel in selectors {
                    if let Some(txt) = guard.texts.get(sel.as_str()) {
                        return Ok(Some((sel.to_string(), txt.clone())));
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
                let guard = state.lock().unwrap();
                for sel in selectors {
                    if guard.clickable.contains(sel.as_str()) {
                        return Ok(sel);
                    }
                }
                Err(FindeksError::Browser("none clickable".to_string()))
            })
        }

        fn inspect_score_diagnostics(&self) -> BoxFuture<'_, Result<DomDiagnostics>> {
            Box::pin(async { Ok(DomDiagnostics::default()) })
        }

        fn screenshot_png(&self) -> BoxFuture<'_, Result<Vec<u8>>> {
            let state = Arc::clone(&self.state);
            Box::pin(async move { Ok(state.lock().unwrap().screenshot_bytes.clone()) })
        }

        fn close(self: Box<Self>) -> BoxFuture<'static, Result<()>> {
            let state = Arc::clone(&self.state);
            Box::pin(async move {
                state.lock().unwrap().closed = true;
                Ok(())
            })
        }
    }

    fn base_config(mode: RunMode, results_file: PathBuf, error_shots_dir: PathBuf) -> Config {
        Config {
            mode,
            tc_id: "12345678901".to_string(),
            password: "secret".to_string(),
            login_url: "https://isube.findeks.com/ers/login.xhtml".to_string(),
            upstash_url: None,
            upstash_token: None,
            otp_timeout_ms: 2_000,
            otp_poll_interval_ms: 10,
            webhook_host: "127.0.0.1".to_string(),
            webhook_port: 0,
            cron_schedule: "0 0 9 * * Tue".to_string(),
            results_file,
            error_shots_dir,
            webdriver_url: None,
            headless: true,
            score_selectors: default_score_selectors(),
            score_label_selectors: default_score_label_selectors(),
            proceed_selectors: default_proceed_selectors(),
        }
    }

    fn happy_browser_state() -> Arc<Mutex<MockBrowserState>> {
        Arc::new(Mutex::new(MockBrowserState {
            clickable: HashSet::from([
                "button#devamBtn".to_string(),
                "button#devamBtn2".to_string(),
            ]),
            texts: HashMap::from([
                (r#"[class*="scoreValue"]"#.to_string(), "1680".to_string()),
                (r#"[class*="score-label"]"#.to_string(), "Çok İyi".to_string()),
            ]),
            screenshot_bytes: b"PNGDATA".to_vec(),
            fail_on_step_selector: None,
            closed: false,
        }))
    }

    #[tokio::test]
    async fn serverless_with_upstash_and_mock_browser_succeeds_with_single_prepare() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/del/findeks_otp"))
            .and(header("authorization", "Bearer test-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "result": 1 })))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/get/findeks_otp"))
            .and(header("authorization", "Bearer test-token"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({ "result": "Giriş kodunuz: 554433" })),
            )
            .expect(1)
            .mount(&server)
            .await;

        let dir = tempfile::tempdir().expect("tempdir");
        let cfg = base_config(
            RunMode::Serverless,
            dir.path().join("data/results.json"),
            dir.path().join("errorShots"),
        );
        let upstash = UpstashClient::new(server.uri(), "test-token", Duration::from_millis(10))
            .expect("upstash client");
        let state = happy_browser_state();

        let score = run_serverless_with(
            &cfg,
            Box::new(MockBrowser::new(Arc::clone(&state))),
            &upstash,
            StepDelays::zero(),
        )
        .await
        .expect("serverless run should succeed");

        assert_eq!(score.score, "1680");
        assert_eq!(score.label.as_deref(), Some("Çok İyi"));
        assert!(state.lock().unwrap().closed);
    }

    #[tokio::test]
    async fn serverless_with_connector_clears_otp_before_session_connect_without_duplicate_prepare()
    {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/del/findeks_otp"))
            .and(header("authorization", "Bearer test-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "result": 1 })))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/get/findeks_otp"))
            .and(header("authorization", "Bearer test-token"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({ "result": "Giriş kodunuz: 554433" })),
            )
            .expect(1)
            .mount(&server)
            .await;

        let dir = tempfile::tempdir().expect("tempdir");
        let cfg = base_config(
            RunMode::Serverless,
            dir.path().join("data/results.json"),
            dir.path().join("errorShots"),
        );
        let upstash = UpstashClient::new(server.uri(), "test-token", Duration::from_millis(10))
            .expect("upstash client");
        let state = happy_browser_state();

        let connect_state = Arc::clone(&state);
        let server_ref = &server;
        let score = run_serverless_with_connector(
            &cfg,
            || async move {
                let recorded = server_ref
                    .received_requests()
                    .await
                    .expect("wiremock received_requests");
                let paths: Vec<&str> = recorded.iter().map(|r| r.url.path()).collect();
                assert_eq!(
                    paths,
                    vec!["/del/findeks_otp"],
                    "clear_otp (/del/findeks_otp) must complete once before connect_session"
                );
                Ok(Box::new(MockBrowser::new(connect_state)) as Box<dyn BrowserSession>)
            },
            &upstash,
            StepDelays::zero(),
        )
        .await
        .expect("serverless connector run should succeed");

        assert_eq!(score.score, "1680");
        assert_eq!(score.label.as_deref(), Some("Çok İyi"));
        assert!(state.lock().unwrap().closed);

        let recorded = server
            .received_requests()
            .await
            .expect("wiremock received_requests");
        let paths: Vec<&str> = recorded.iter().map(|r| r.url.path()).collect();
        assert_eq!(paths, vec!["/del/findeks_otp", "/get/findeks_otp"]);
    }

    #[tokio::test]
    async fn local_automation_once_persists_only_on_success_and_saves_error_screenshot_on_failure()
    {
        let dir = tempfile::tempdir().expect("tempdir");
        let results_file = dir.path().join("data/results.json");
        let screenshots_dir = dir.path().join("data/screenshots");
        let cfg = base_config(
            RunMode::LocalServer,
            results_file.clone(),
            screenshots_dir.clone(),
        );
        let saver = ResultSaver::new(&results_file);
        let hub = OtpHub::new();

        // Publish OTP right after automation starts waiting (or via background task)
        let pub_hub = hub.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(30)).await;
            pub_hub.publish_otp("314159".to_string());
        });

        let ok_state = happy_browser_state();
        let record = run_local_automation_once(
            &cfg,
            Box::new(MockBrowser::new(Arc::clone(&ok_state))),
            &hub,
            &saver,
            StepDelays::zero(),
        )
        .await
        .expect("local automation should persist record");
        assert_eq!(record.score, "1680");
        assert!(ok_state.lock().unwrap().closed);

        // Now simulate failure before OTP: results.json must keep only 1 record and screenshot must be written
        let fail_state = Arc::new(Mutex::new(MockBrowserState {
            fail_on_step_selector: Some("input#tckn".to_string()),
            screenshot_bytes: b"FAILPNG".to_vec(),
            ..MockBrowserState::default()
        }));

        let err = run_local_automation_once(
            &cfg,
            Box::new(MockBrowser::new(Arc::clone(&fail_state))),
            &hub,
            &saver,
            StepDelays::zero(),
        )
        .await
        .expect_err("failing automation must not save a record");
        assert!(matches!(err, FindeksError::AutomationStep { .. }));
        assert!(fail_state.lock().unwrap().closed);

        let raw = std::fs::read_to_string(&results_file).expect("read results.json");
        let records: Vec<ResultRecord> = serde_json::from_str(&raw).expect("parse results");
        assert_eq!(records.len(), 1);

        let png_count = std::fs::read_dir(&screenshots_dir)
            .expect("screenshots dir exists")
            .filter_map(|e| e.ok())
            .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("png"))
            .count();
        assert_eq!(png_count, 1, "error screenshot must be written on failure");
    }
}
