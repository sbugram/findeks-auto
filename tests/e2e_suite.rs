mod e2e_common;

use std::sync::Arc;
use std::time::Duration;

use chrono::Timelike;
use e2e_common::{
    allocate_ephemeral_port, assert_valid_png, clean_command, find_png_files, findeks_bin,
    no_proxy_client, read_repo_file, run_cli_with_timeout, server_cmd, serverless_cmd,
    wait_for_png_in_dir, wait_for_results_len, ChildGuard, DevamButtonMode, DomStage, FailAtStep,
    ProceedButtonMode, ScoreSelectorMode, SessionScenario, UpstashDelMode, UpstashGetReply,
    UpstashMockBuilder, UpstashSetMode, WebDriverMockBuilder,
};
use serde_json::{json, Value};
use tempfile::TempDir;

const CLI_TIMEOUT: Duration = Duration::from_secs(45);
const SERVER_RUN_TIMEOUT: Duration = Duration::from_secs(45);

fn make_temp() -> TempDir {
    tempfile::tempdir().expect("create tempdir")
}

// ============================================================================
// TIER 1: BASELINE HAPPY-PATH & CONTRACT VERIFICATION (F1-F12, 60 TESTS)
// ============================================================================

// --- F1: Technical Rewrite Plan (REWRITE_PLAN.md) ---

#[test]
fn t1_f1_01_rewrite_plan_has_required_sections_and_discrepancies() {
    let plan = read_repo_file("REWRITE_PLAN.md");
    assert!(plan.contains("Architecture"));
    assert!(plan.contains("Crate Selection"));
    assert!(plan.contains("Full Mode Parity Specifications"));
    assert!(plan.contains("Build & Runtime Prerequisites"));
    for d in 1..=17 {
        let marker = format!("**D{d}**");
        assert!(plan.contains(&marker), "Missing discrepancy {marker}");
    }
}

#[test]
fn t1_f1_02_rewrite_plan_reconciles_js_discrepancies() {
    let plan = read_repo_file("REWRITE_PLAN.md");
    assert!(plan.contains("findeksAutomation.js"));
    assert!(plan.contains("test/findeks.test.js"));
    assert!(plan.contains("securityNextButton"));
    assert!(plan.contains("otpGirilen"));
    assert!(plan.contains("CreditScorePage"));
    assert!(plan.contains("takeScreenshot"));
    assert!(plan.contains("null"));
}

#[test]
fn t1_f1_03_rewrite_plan_documents_score_selectors_and_canvas_diagnostics() {
    let plan = read_repo_file("REWRITE_PLAN.md");
    assert!(plan.contains("FINDEKS_SCORE_SELECTORS"));
    assert!(plan.contains("FINDEKS_SCORE_LABEL_SELECTORS"));
    assert!(plan.contains("FINDEKS_PROCEED_SELECTORS"));
    assert!(plan.contains("<canvas>"));
}

#[test]
fn t1_f1_04_rewrite_plan_matches_cargo_toml_crate_selections() {
    let plan = read_repo_file("REWRITE_PLAN.md");
    let cargo = read_repo_file("Cargo.toml");
    for krate in ["thirtyfour", "reqwest", "axum", "cron", "native-tls"] {
        assert!(plan.contains(krate), "Plan missing crate {krate}");
        assert!(cargo.contains(krate), "Cargo.toml missing crate {krate}");
    }
}

#[test]
fn t1_f1_05_rewrite_plan_contracts_match_cli_upstash_webhook_persistence() {
    let plan = read_repo_file("REWRITE_PLAN.md");
    assert!(plan.contains("findeks-auto serverless"));
    assert!(plan.contains("findeks-auto server"));
    assert!(plan.contains("/del/findeks_otp"));
    assert!(plan.contains("/set/findeks_otp/consumed"));
    assert!(plan.contains("/get/findeks_otp"));
    assert!(plan.contains("/health"));
    assert!(plan.contains("/api/webhook/otp"));
    assert!(plan.contains("/api/otp-status"));
    assert!(plan.contains("timestamp, score, label"));
}

// --- F2: Windows Rust Toolchain & Build Readiness ---

#[test]
fn t1_f2_01_compiled_binary_exists_and_runs() {
    let bin = findeks_bin();
    assert!(bin.exists(), "Binary missing at {}", bin.display());
    let meta = std::fs::metadata(&bin).expect("binary metadata");
    assert!(meta.is_file() && meta.len() > 0);
}

#[test]
fn t1_f2_02_cargo_toml_declares_native_tls_and_bin_lib_package() {
    let cargo = read_repo_file("Cargo.toml");
    assert!(cargo.contains("name = \"findeks-auto\""));
    assert!(cargo.contains("path = \"src/lib.rs\""));
    assert!(cargo.contains("default-features = false"));
    assert!(cargo.contains("\"native-tls\""));
}

#[test]
fn t1_f2_03_cargo_lock_locks_thirtyfour_038_and_native_tls() {
    let lock = read_repo_file("Cargo.lock");
    assert!(lock.contains("name = \"thirtyfour\"\nversion = \"0.38.3\""));
    assert!(lock.contains("name = \"native-tls\""));
    assert!(!lock.contains("name = \"aws-lc-sys\""));
    assert!(!lock.contains("name = \"aws-lc-rs\""));
}

#[tokio::test]
async fn t1_f2_04_cli_help_and_version_exit_zero() {
    let tmp = make_temp();
    let mut cmd = clean_command(tmp.path());
    cmd.arg("--help");
    let out = run_cli_with_timeout(cmd, Duration::from_secs(10)).await;
    assert!(out.success, "help failed: {}", out.combined());
    assert!(out.stdout.contains("serverless"));
    assert!(out.stdout.contains("server"));
    assert!(out.stdout.contains("--mode"));

    let mut ver_cmd = clean_command(tmp.path());
    ver_cmd.arg("--version");
    let ver = run_cli_with_timeout(ver_cmd, Duration::from_secs(10)).await;
    assert!(ver.success);
    assert!(ver.stdout.contains("findeks-auto"));
}

#[tokio::test]
async fn t1_f2_05_subcommand_help_pages_exit_zero() {
    let tmp = make_temp();
    for sub in ["serverless", "server"] {
        let mut cmd = clean_command(tmp.path());
        cmd.args([sub, "--help"]);
        let out = run_cli_with_timeout(cmd, Duration::from_secs(10)).await;
        assert!(out.success, "{sub} --help failed: {}", out.combined());
    }
}

// --- F3: Config & Env Reconciliation ---

#[tokio::test]
async fn t1_f3_01_findeks_tc_takes_precedence_over_tc_id() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("Kod: 112233".into()))])
        .start()
        .await;
    let wd = WebDriverMockBuilder::new().start().await;

    let mut cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    cmd.env("FINDEKS_TC", "11111111111")
        .env("FINDEKS_TC_ID", "22222222222");
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(out.success, "Run failed: {}", out.combined());

    let tel = wd.session_telemetry(0).expect("session 0");
    assert_eq!(tel.typed_values.get("tckn").map(String::as_str), Some("11111111111"));
}

#[tokio::test]
async fn t1_f3_02_findeks_tc_id_fallback_when_findeks_tc_unset() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("Kod: 223344".into()))])
        .start()
        .await;
    let wd = WebDriverMockBuilder::new().start().await;

    let mut cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    cmd.env_remove("FINDEKS_TC")
        .env("FINDEKS_TC_ID", "99988877766");
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(out.success, "Run failed: {}", out.combined());

    let tel = wd.session_telemetry(0).expect("session 0");
    assert_eq!(tel.typed_values.get("tckn").map(String::as_str), Some("99988877766"));
}

#[tokio::test]
async fn t1_f3_03_upstash_url_trailing_slashes_trimmed() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("OTP: 334455".into()))])
        .start()
        .await;
    let wd = WebDriverMockBuilder::new().start().await;

    let slashed = format!("{}///", upstash.base_url);
    let cmd = serverless_cmd(&tmp, &slashed, &wd.base_url, Some("serverless"));
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(out.success, "Run failed: {}", out.combined());

    let paths: Vec<String> = upstash.calls().into_iter().map(|c| c.path).collect();
    assert!(paths.contains(&"/del/findeks_otp".to_string()));
    assert!(paths.contains(&"/get/findeks_otp".to_string()));
    assert!(!paths.iter().any(|p| p.starts_with("//")));
}

#[tokio::test]
async fn t1_f3_04_custom_login_url_and_ephemeral_webhook_port_honored() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("OTP: 445566".into()))])
        .start()
        .await;
    let wd = WebDriverMockBuilder::new().start().await;

    let custom_url = "http://127.0.0.1:65432/custom/login.xhtml";
    let mut cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    cmd.env("FINDEKS_LOGIN_URL", custom_url);
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(out.success, "Run failed: {}", out.combined());
    let tel = wd.session_telemetry(0).expect("session 0");
    assert_eq!(tel.navigated_urls.first().map(String::as_str), Some(custom_url));

    let results = tmp.path().join("data/results.json");
    let srv_cmd = server_cmd(&tmp, &wd.base_url, 0, "0 0 9 * * Tue", &results);
    let mut guard = ChildGuard::spawn(srv_cmd);
    let bound_port = guard
        .discover_bound_port(Duration::from_secs(10))
        .await
        .expect("WEBHOOK_PORT=0 must bind ephemeral port");
    assert!(bound_port > 0);
    guard.wait_for_health(bound_port, Duration::from_secs(10)).await.unwrap();
    let health_resp = no_proxy_client()
        .get(format!("http://127.0.0.1:{bound_port}/health"))
        .send()
        .await
        .unwrap();
    assert_eq!(health_resp.status().as_u16(), 200);
}

#[tokio::test]
async fn t1_f3_05_custom_selector_overrides_css_and_xpath() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("OTP: 556677".into()))])
        .start()
        .await;
    let scenario = SessionScenario {
        proceed_mode: ProceedButtonMode::CustomId("customProceed".into()),
        score_selector_mode: ScoreSelectorMode::Custom {
            id: "customScore".into(),
            class: String::new(),
            data_test: None,
        },
        score_text: Some("1740".into()),
        label_text: Some("Mükemmel".into()),
        label_data_test: Some("custom-lbl".into()),
        ..Default::default()
    };
    let wd = WebDriverMockBuilder::new()
        .default_scenario(scenario)
        .start()
        .await;

    let mut cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    cmd.env("FINDEKS_PROCEED_SELECTORS", "button#customProceed")
        .env("FINDEKS_SCORE_SELECTORS", "xpath://div[@id='customScore']")
        .env("FINDEKS_SCORE_LABEL_SELECTORS", "[data-test='custom-lbl']");
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(out.success, "Run failed: {}", out.combined());
    assert!(out.combined().contains("1740"));
}

// --- F4: Upstash Redis REST Client ---

#[tokio::test]
async fn t1_f4_01_clear_otp_calls_del_with_bearer_token() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .expected_token("upstash_secret_token_abc")
        .del_mode(UpstashDelMode::Ok)
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("123456".into()))])
        .start()
        .await;
    let wd = WebDriverMockBuilder::new().start().await;

    let cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(out.success, "Run failed: {}", out.combined());

    let calls = upstash.calls();
    assert_eq!(calls[0].path, "/del/findeks_otp");
    assert_eq!(
        calls[0].auth_header.as_deref(),
        Some("Bearer upstash_secret_token_abc")
    );
}

#[tokio::test]
async fn t1_f4_02_clear_otp_noperm_falls_back_to_set_consumed() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .expected_token("upstash_secret_token_abc")
        .del_mode(UpstashDelMode::Noperm)
        .set_consumed_mode(UpstashSetMode::Ok)
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("OTP 654321".into()))])
        .start()
        .await;
    let wd = WebDriverMockBuilder::new().start().await;

    let cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(out.success, "Run failed: {}", out.combined());

    let paths: Vec<String> = upstash.calls().into_iter().map(|c| c.path).collect();
    assert_eq!(paths[0], "/del/findeks_otp");
    assert_eq!(paths[1], "/set/findeks_otp/consumed");
}

#[tokio::test]
async fn t1_f4_03_wait_for_otp_extracts_code_from_turkish_sms() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some(
            "Giriş şifreniz: 482910 B001".into(),
        ))])
        .start()
        .await;
    let wd = WebDriverMockBuilder::new().start().await;

    let cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(out.success, "Run failed: {}", out.combined());

    let tel = wd.session_telemetry(0).unwrap();
    assert_eq!(tel.typed_values.get("otpGirilen").map(String::as_str), Some("482910"));
}

#[tokio::test]
async fn t1_f4_04_wait_for_otp_skips_null_and_consumed_until_otp_arrives() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![
            UpstashGetReply::JsonResult(None),
            UpstashGetReply::JsonResult(Some("consumed".into())),
            UpstashGetReply::JsonResult(None),
            UpstashGetReply::JsonResult(Some("Şifre: 908172".into())),
        ])
        .start()
        .await;
    let wd = WebDriverMockBuilder::new().start().await;

    let cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(out.success, "Run failed: {}", out.combined());

    let get_count = upstash
        .calls()
        .iter()
        .filter(|c| c.path == "/get/findeks_otp")
        .count();
    assert_eq!(get_count, 4);
    let tel = wd.session_telemetry(0).unwrap();
    assert_eq!(tel.typed_values.get("otpGirilen").map(String::as_str), Some("908172"));
}

#[tokio::test]
async fn t1_f4_05_wait_for_otp_extracts_first_word_bounded_6_digits() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some(
            "Ref: 12345, Kodunuz (718293), Yedek: 998877.".into(),
        ))])
        .start()
        .await;
    let wd = WebDriverMockBuilder::new().start().await;

    let cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(out.success, "Run failed: {}", out.combined());

    let tel = wd.session_telemetry(0).unwrap();
    assert_eq!(tel.typed_values.get("otpGirilen").map(String::as_str), Some("718293"));
}

// --- F5: BrowserSession & Thirtyfour Adapter ---

#[tokio::test]
async fn t1_f5_01_webdriver_url_connects_directly_to_mock_server() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("100200".into()))])
        .start()
        .await;
    let wd = WebDriverMockBuilder::new().start().await;

    let cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(out.success, "Run failed: {}", out.combined());
    assert_eq!(wd.session_count(), 1);
    assert!(wd.unhandled_requests().is_empty(), "Unhandled: {:?}", wd.unhandled_requests());
}

#[tokio::test]
async fn t1_f5_02_headless_true_sends_chrome_antibot_options() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("100200".into()))])
        .start()
        .await;
    let wd = WebDriverMockBuilder::new().start().await;

    let mut cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    cmd.env("HEADLESS", "true");
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(out.success, "Run failed: {}", out.combined());

    let tel = wd.session_telemetry(0).unwrap();
    let opts = &tel.capabilities_received["alwaysMatch"]["goog:chromeOptions"];
    let args: Vec<&str> = opts["args"]
        .as_array()
        .expect("chromeOptions.args")
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert!(args.contains(&"--headless=new"), "args: {args:?}");
    assert!(args.contains(&"--lang=tr-TR"), "args: {args:?}");
    assert!(args.iter().any(|a| a.contains("Chrome/124")), "args: {args:?}");
    assert_eq!(opts["excludeSwitches"], json!(["enable-automation"]));
    assert!(opts.get("useAutomationExtension").is_none());
}

#[tokio::test]
async fn t1_f5_03_headless_false_omits_headless_flag() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("100200".into()))])
        .start()
        .await;
    let wd = WebDriverMockBuilder::new().start().await;

    let mut cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    cmd.env("HEADLESS", "false");
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(out.success, "Run failed: {}", out.combined());

    let tel = wd.session_telemetry(0).unwrap();
    let args: Vec<&str> = tel.capabilities_received["alwaysMatch"]["goog:chromeOptions"]["args"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert!(!args.iter().any(|a| a.starts_with("--headless")), "args: {args:?}");
}

#[tokio::test]
async fn t1_f5_04_stealth_injection_runs_cdp_and_or_execute_sync() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("100200".into()))])
        .start()
        .await;
    let wd = WebDriverMockBuilder::new().start().await;

    let cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(out.success, "Run failed: {}", out.combined());

    let tel = wd.session_telemetry(0).unwrap();
    assert!(tel.stealth_executed, "Expected stealth webdriver override");
}

#[tokio::test]
async fn t1_f5_05_js_click_and_clean_session_close_observed() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("100200".into()))])
        .start()
        .await;
    let wd = WebDriverMockBuilder::new().start().await;

    let cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(out.success, "Run failed: {}", out.combined());

    let tel = wd.session_telemetry(0).unwrap();
    assert!(tel.closed, "Session must be closed via DELETE /session/{{id}}");
    assert!(tel
        .js_clicked_elements
        .contains(&"sozlesmeOncesiBilgilendirmeFormuId".to_string()));
    assert!(tel
        .js_clicked_elements
        .contains(&"hizmetSozlesmesiOnay_input".to_string()));
}

// --- F6: Unified Findeks Automation Flow ---

#[tokio::test]
async fn t1_f6_01_executes_3_step_login_in_exact_order() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("654987".into()))])
        .start()
        .await;
    let wd = WebDriverMockBuilder::new().start().await;

    let cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(out.success, "Run failed: {}", out.combined());

    let tel = wd.session_telemetry(0).unwrap();
    assert!(tel.stage_history.starts_with(&[
        DomStage::SessionCreated,
        DomStage::LoginStep1,
        DomStage::SecurityConfirmStep2,
        DomStage::OtpEntryStep3,
        DomStage::DashboardStep4,
    ]));
    assert_eq!(tel.typed_values.get("tckn").map(String::as_str), Some("12345678901"));
    assert_eq!(
        tel.typed_values.get("fake_password").map(String::as_str),
        Some("test_secret_pass_99")
    );
    assert_eq!(tel.typed_values.get("otpGirilen").map(String::as_str), Some("654987"));
}

#[tokio::test]
async fn t1_f6_02_executes_4_step_kredi_notu_with_js_agreements() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("111222".into()))])
        .start()
        .await;
    let wd = WebDriverMockBuilder::new().start().await;

    let cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(out.success, "Run failed: {}", out.combined());

    let tel = wd.session_telemetry(0).unwrap();
    assert_eq!(tel.current_stage, DomStage::ResultStep7);
    assert_eq!(tel.js_clicked_elements.len(), 2);
}

#[tokio::test]
async fn t1_f6_03_devam_btn_falls_back_to_xpath_devam() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("111222".into()))])
        .start()
        .await;
    let scenario = SessionScenario {
        devam_mode: DevamButtonMode::XPathOnly,
        ..Default::default()
    };
    let wd = WebDriverMockBuilder::new().default_scenario(scenario).start().await;

    let cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(out.success, "Run failed: {}", out.combined());

    let tel = wd.session_telemetry(0).unwrap();
    assert_eq!(tel.current_stage, DomStage::ResultStep7);
    assert!(tel.native_clicked_elements.contains(&"devamXpathBtn".to_string()));
}

#[tokio::test]
async fn t1_f6_04_proceed_button_fallbacks_all_resolve() {
    for mode in [
        ProceedButtonMode::XPathDevam,
        ProceedButtonMode::OdemeButton,
        ProceedButtonMode::XPathOdeme,
    ] {
        let tmp = make_temp();
        let upstash = UpstashMockBuilder::new()
            .with_get_replies(vec![UpstashGetReply::JsonResult(Some("333444".into()))])
            .start()
            .await;
        let scenario = SessionScenario {
            proceed_mode: mode.clone(),
            ..Default::default()
        };
        let wd = WebDriverMockBuilder::new().default_scenario(scenario).start().await;

        let cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
        let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
        assert!(out.success, "Proceed mode {mode:?} failed: {}", out.combined());
    }
}

#[tokio::test]
async fn t1_f6_05_score_fallback_sixth_selector_and_absent_label_succeed() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("555666".into()))])
        .start()
        .await;
    let scenario = SessionScenario {
        score_selector_mode: ScoreSelectorMode::FallbackSixthSpan,
        score_text: Some("  1675  ".into()),
        label_text: None,
        ..Default::default()
    };
    let wd = WebDriverMockBuilder::new().default_scenario(scenario).start().await;

    let cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(out.success, "Run failed: {}", out.combined());
    assert!(out.combined().contains("1675"));
}

// --- F7: Serverless Mode Execution ---

#[tokio::test]
async fn t1_f7_01_serverless_subcommand_logs_score_and_exits_zero() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("OTP: 777888".into()))])
        .start()
        .await;
    let wd = WebDriverMockBuilder::new().start().await;

    let cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert_eq!(out.exit_code, Some(0));
    assert!(out.combined().contains("1650"));
}

#[tokio::test]
async fn t1_f7_02_mode_flag_and_findeks_mode_env_run_serverless() {
    for use_flag in [true, false] {
        let tmp = make_temp();
        let upstash = UpstashMockBuilder::new()
            .with_get_replies(vec![UpstashGetReply::JsonResult(Some("OTP: 888999".into()))])
            .start()
            .await;
        let wd = WebDriverMockBuilder::new().start().await;

        let mut cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, None);
        if use_flag {
            cmd.args(["--mode", "serverless"]);
        } else {
            cmd.env("FINDEKS_MODE", "serverless");
        }
        let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
        assert_eq!(out.exit_code, Some(0), "failed: {}", out.combined());
    }
}

#[tokio::test]
async fn t1_f7_03_ci_true_without_subcommand_defaults_to_serverless() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("OTP: 121212".into()))])
        .start()
        .await;
    let wd = WebDriverMockBuilder::new().start().await;

    let mut cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, None);
    cmd.env("CI", "true");
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert_eq!(out.exit_code, Some(0), "CI=true failed: {}", out.combined());
}

#[tokio::test]
async fn t1_f7_04_clear_otp_runs_before_webdriver_session_creation() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("343434".into()))])
        .start()
        .await;
    let wd = WebDriverMockBuilder::new().start().await;

    let cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(out.success, "Run failed: {}", out.combined());

    let calls = upstash.calls();
    assert!(!calls.is_empty(), "Expected at least one Upstash call");
    assert_eq!(calls[0].path, "/del/findeks_otp");
    assert_eq!(wd.session_count(), 1);
    let tel = wd.session_telemetry(0).expect("session 0 telemetry");
    assert!(
        calls[0].timestamp < tel.created_at,
        "PROJECT.md line 10 requires clear_otp (/del/findeks_otp) before WebDriver session creation (POST /session), \
         but /del/findeks_otp arrived at {:?} while POST /session arrived at {:?}",
        calls[0].timestamp,
        tel.created_at
    );
}

#[tokio::test]
async fn t1_f7_05_success_writes_no_error_screenshot() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("454545".into()))])
        .start()
        .await;
    let wd = WebDriverMockBuilder::new().start().await;

    let cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(out.success);
    assert!(find_png_files(&tmp.path().join("errorShots")).is_empty());
}

// --- F8: Local Server HTTP Webhook API ---

#[tokio::test]
async fn t1_f8_01_health_returns_200_with_rfc3339_timestamp() {
    let tmp = make_temp();
    let wd = WebDriverMockBuilder::new().start().await;
    let port = allocate_ephemeral_port();
    let results = tmp.path().join("data/results.json");
    let cmd = server_cmd(&tmp, &wd.base_url, port, "0 0 9 * * Tue", &results);
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    let resp = no_proxy_client()
        .get(format!("http://127.0.0.1:{port}/health"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status().as_u16(), 200);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["status"], "ok");
    let ts = body["timestamp"].as_str().expect("timestamp string");
    chrono::DateTime::parse_from_rfc3339(ts).expect("valid RFC3339 timestamp");
}

#[tokio::test]
async fn t1_f8_02_post_webhook_otp_returns_200_and_extracts_otp() {
    let tmp = make_temp();
    let wd = WebDriverMockBuilder::new().start().await;
    let port = allocate_ephemeral_port();
    let results = tmp.path().join("data/results.json");
    let cmd = server_cmd(&tmp, &wd.base_url, port, "0 0 9 * * Tue", &results);
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    let resp = no_proxy_client()
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "Giriş şifreniz: 123456 B001"}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status().as_u16(), 200);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["success"], true);
    assert_eq!(body["otp"], "123456");
    assert_eq!(body["message"], "OTP extracted and forwarded.");
}

#[tokio::test]
async fn t1_f8_03_get_otp_status_is_consume_once() {
    let tmp = make_temp();
    let wd = WebDriverMockBuilder::new().start().await;
    let port = allocate_ephemeral_port();
    let results = tmp.path().join("data/results.json");
    let cmd = server_cmd(&tmp, &wd.base_url, port, "0 0 9 * * Tue", &results);
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    let client = no_proxy_client();
    let post_resp = client
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "OTP: 789012"}))
        .send()
        .await
        .unwrap();
    assert_eq!(post_resp.status().as_u16(), 200);

    let first: Value = client
        .get(format!("http://127.0.0.1:{port}/api/otp-status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(first, json!({"ready": true, "otp": "789012"}));

    let second: Value = client
        .get(format!("http://127.0.0.1:{port}/api/otp-status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(second, json!({"ready": false, "otp": null}));
}

#[tokio::test]
async fn t1_f8_04_sequential_webhooks_overwrite_last_otp_with_latest() {
    let tmp = make_temp();
    let wd = WebDriverMockBuilder::new().start().await;
    let port = allocate_ephemeral_port();
    let results = tmp.path().join("data/results.json");
    let cmd = server_cmd(&tmp, &wd.base_url, port, "0 0 9 * * Tue", &results);
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    let client = no_proxy_client();
    client
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "111111"}))
        .send()
        .await
        .unwrap();
    client
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "222222"}))
        .send()
        .await
        .unwrap();

    let status: Value = client
        .get(format!("http://127.0.0.1:{port}/api/otp-status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(status, json!({"ready": true, "otp": "222222"}));
}

#[tokio::test]
async fn t1_f8_05_webhook_port_zero_binds_ephemeral_port_and_serves_requests() {
    let tmp = make_temp();
    let wd = WebDriverMockBuilder::new().start().await;
    let results = tmp.path().join("data/results.json");
    let cmd = server_cmd(&tmp, &wd.base_url, 0, "0 0 9 * * Tue", &results);
    let mut guard = ChildGuard::spawn(cmd);

    let bound_port = guard
        .discover_bound_port(Duration::from_secs(10))
        .await
        .expect("WEBHOOK_PORT=0 must log bound port");
    guard.wait_for_health(bound_port, Duration::from_secs(10)).await.unwrap();
}

// --- F9: Race-Free OTP Synchronization (OtpHub) ---

#[tokio::test]
async fn t1_f9_01_webhook_during_wait_delivers_otp_immediately() {
    let tmp = make_temp();
    let wd = WebDriverMockBuilder::new().start().await;
    let port = allocate_ephemeral_port();
    let results = tmp.path().join("data/results.json");
    let cmd = server_cmd(&tmp, &wd.base_url, port, "*/1 * * * * *", &results);
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    wd.wait_for_stage(0, DomStage::OtpEntryStep3, Duration::from_secs(20))
        .await
        .unwrap();
    no_proxy_client()
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "Findeks: 313233"}))
        .send()
        .await
        .unwrap();

    let arr = wait_for_results_len(&results, 1, SERVER_RUN_TIMEOUT).await;
    assert_eq!(arr[0]["score"], "1650");
    assert_eq!(
        wd.session_telemetry(0).unwrap().typed_values.get("otpGirilen").map(String::as_str),
        Some("313233")
    );
}

#[tokio::test]
async fn t1_f9_02_pre_wait_otp_after_begin_run_is_not_dropped() {
    let tmp = make_temp();
    let scenario = SessionScenario {
        otp_field_delay: Duration::from_millis(600),
        ..Default::default()
    };
    let wd = WebDriverMockBuilder::new().default_scenario(scenario).start().await;
    let port = allocate_ephemeral_port();
    let results = tmp.path().join("data/results.json");
    let cmd = server_cmd(&tmp, &wd.base_url, port, "*/1 * * * * *", &results);
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    // Wait until securityNextButton is clicked (OtpEntryStep3 entered, otpGirilen still hidden 600ms)
    wd.wait_for_stage(0, DomStage::OtpEntryStep3, Duration::from_secs(20))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    no_proxy_client()
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "Erken OTP: 414243"}))
        .send()
        .await
        .unwrap();

    let arr = wait_for_results_len(&results, 1, SERVER_RUN_TIMEOUT).await;
    assert_eq!(arr[0]["score"], "1650");
    assert_eq!(
        wd.session_telemetry(0).unwrap().typed_values.get("otpGirilen").map(String::as_str),
        Some("414243")
    );
}

#[tokio::test]
async fn t1_f9_03_stale_otp_posted_before_run_starts_is_ignored() {
    let tmp = make_temp();
    let wd = WebDriverMockBuilder::new().start().await;
    let port = allocate_ephemeral_port();
    let results = tmp.path().join("data/results.json");

    // Schedule one-shot cron ~6 seconds in the future to avoid CPU-load startup races
    let fire_at = chrono::Local::now() + chrono::Duration::seconds(6);
    let cron_expr = format!("{} {} {} * * *", fire_at.second(), fire_at.minute(), fire_at.hour());
    let mut cmd = server_cmd(&tmp, &wd.base_url, port, &cron_expr, &results);
    cmd.env("OTP_TIMEOUT_MS", "2000");
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    // Post stale OTP BEFORE the scheduled run begins
    let client = no_proxy_client();
    let resp = client
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "Stale: 999888"}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status().as_u16(), 200);

    // Wait for scheduled run to reach OtpEntryStep3; if it did NOT consume 999888, it must wait for fresh OTP
    wd.wait_for_stage(0, DomStage::OtpEntryStep3, Duration::from_secs(25))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        !wd.session_telemetry(0)
            .unwrap()
            .typed_values
            .contains_key("otpGirilen"),
        "Stale pre-run OTP 999888 must NOT be consumed!"
    );

    // Now supply fresh OTP
    client
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "Fresh: 515253"}))
        .send()
        .await
        .unwrap();
    let arr = wait_for_results_len(&results, 1, SERVER_RUN_TIMEOUT).await;
    assert_eq!(arr[0]["score"], "1650");
    assert_eq!(
        wd.session_telemetry(0).unwrap().typed_values.get("otpGirilen").map(String::as_str),
        Some("515253")
    );
}

#[tokio::test]
async fn t1_f9_04_otp_status_consume_once_does_not_steal_from_automation() {
    let tmp = make_temp();
    let wd = WebDriverMockBuilder::new().start().await;
    let port = allocate_ephemeral_port();
    let results = tmp.path().join("data/results.json");
    let cmd = server_cmd(&tmp, &wd.base_url, port, "*/1 * * * * *", &results);
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    wd.wait_for_stage(0, DomStage::OtpEntryStep3, Duration::from_secs(20))
        .await
        .unwrap();

    let client = no_proxy_client();
    client
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "Shared: 616263"}))
        .send()
        .await
        .unwrap();

    // External caller consumes /api/otp-status immediately
    let status: Value = client
        .get(format!("http://127.0.0.1:{port}/api/otp-status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(status["otp"], "616263");

    let arr = wait_for_results_len(&results, 1, SERVER_RUN_TIMEOUT).await;
    assert_eq!(arr[0]["score"], "1650");
    assert_eq!(
        wd.session_telemetry(0).unwrap().typed_values.get("otpGirilen").map(String::as_str),
        Some("616263")
    );
}

#[tokio::test]
async fn t1_f9_05_otp_timeout_ms_honored_in_local_server_mode() {
    let tmp = make_temp();
    let wd = WebDriverMockBuilder::new().start().await;
    let port = allocate_ephemeral_port();
    let results = tmp.path().join("data/results.json");
    let mut cmd = server_cmd(&tmp, &wd.base_url, port, "*/1 * * * * *", &results);
    cmd.env("OTP_TIMEOUT_MS", "400");
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    wd.wait_for_session_closed(0, Duration::from_secs(25))
        .await
        .unwrap();
    let pngs = wait_for_png_in_dir(&tmp.path().join("data/screenshots"), Duration::from_secs(5)).await;
    assert!(!pngs.is_empty());
    assert!(!results.exists());
}

// --- F10: Cron Weekly Scheduler ---

#[tokio::test]
async fn t1_f10_01_default_cron_schedule_starts_cleanly() {
    let tmp = make_temp();
    let wd = WebDriverMockBuilder::new().start().await;
    let port = allocate_ephemeral_port();
    let results = tmp.path().join("data/results.json");
    let mut cmd = clean_command(tmp.path());
    cmd.arg("server")
        .env("FINDEKS_TC", "12345678901")
        .env("FINDEKS_PASSWORD", "test_secret_pass_99")
        .env("WEBDRIVER_URL", &wd.base_url)
        .env("WEBHOOK_HOST", "127.0.0.1")
        .env("WEBHOOK_PORT", port.to_string())
        .env("RESULTS_FILE", &results);
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();
}

#[tokio::test]
async fn t1_f10_02_five_field_posix_tuesday_cron_normalized_without_error() {
    let tmp = make_temp();
    let wd = WebDriverMockBuilder::new().start().await;
    let port = allocate_ephemeral_port();
    let results = tmp.path().join("data/results.json");
    let cmd = server_cmd(&tmp, &wd.base_url, port, "0 9 * * 2", &results);
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    // Note: 5-field POSIX weekday acceptance ("0 9 * * 2") is verified end-to-end via startup
    // banner + healthy server readiness; weekday-to-Tuesday runtime evaluation is not printed on stdout.
    let logs = guard.combined_logs();
    assert!(logs.contains("Cron Schedule"), "Missing Cron Schedule banner in logs:\n{logs}");
    assert!(logs.contains("0 9 * * 2"), "Missing 0 9 * * 2 in logs:\n{logs}");
    let health = no_proxy_client()
        .get(format!("http://127.0.0.1:{port}/health"))
        .send()
        .await
        .unwrap();
    assert_eq!(health.status().as_u16(), 200);
}

#[tokio::test]
async fn t1_f10_03_six_field_cron_triggers_automation_run() {
    let tmp = make_temp();
    let wd = WebDriverMockBuilder::new().start().await;
    let port = allocate_ephemeral_port();
    let results = tmp.path().join("data/results.json");
    let cmd = server_cmd(&tmp, &wd.base_url, port, "*/1 * * * * *", &results);
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    wd.wait_for_stage(0, DomStage::LoginStep1, Duration::from_secs(10))
        .await
        .unwrap();
    assert!(wd.session_count() >= 1);
}

#[tokio::test]
async fn t1_f10_04_overlap_guard_skips_ticks_while_run_in_progress() {
    let tmp = make_temp();
    let wd = WebDriverMockBuilder::new().start().await;
    let port = allocate_ephemeral_port();
    let results = tmp.path().join("data/results.json");
    let mut cmd = server_cmd(&tmp, &wd.base_url, port, "*/1 * * * * *", &results);
    cmd.env("OTP_TIMEOUT_MS", "4000");
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    wd.wait_for_stage(0, DomStage::OtpEntryStep3, Duration::from_secs(20))
        .await
        .unwrap();
    // Sleep across >2 cron ticks while Run 1 is blocked waiting on OTP
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert_eq!(wd.max_concurrent_sessions(), 1);
    assert_eq!(wd.session_count(), 1);
}

#[tokio::test]
async fn t1_f10_05_overlap_guard_resets_after_run_completes() {
    let tmp = make_temp();
    let wd = WebDriverMockBuilder::new()
        .with_scenarios(vec![
            SessionScenario {
                score_text: Some("1610".into()),
                ..Default::default()
            },
            SessionScenario {
                score_text: Some("1620".into()),
                ..Default::default()
            },
        ])
        .start()
        .await;
    let port = allocate_ephemeral_port();
    let results = tmp.path().join("data/results.json");
    let cmd = server_cmd(&tmp, &wd.base_url, port, "*/1 * * * * *", &results);
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    let client = no_proxy_client();
    wd.wait_for_stage(0, DomStage::OtpEntryStep3, Duration::from_secs(20))
        .await
        .unwrap();
    client
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "111222"}))
        .send()
        .await
        .unwrap();
    let _ = wait_for_results_len(&results, 1, SERVER_RUN_TIMEOUT).await;

    // Second run must start after overlap guard resets
    wd.wait_for_stage(1, DomStage::OtpEntryStep3, Duration::from_secs(20))
        .await
        .unwrap();
    client
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "333444"}))
        .send()
        .await
        .unwrap();
    let arr = wait_for_results_len(&results, 2, SERVER_RUN_TIMEOUT).await;
    assert_eq!(arr[0]["score"], "1610");
    assert_eq!(arr[1]["score"], "1620");
    assert_eq!(wd.max_concurrent_sessions(), 1);
}

// --- F11: JSON Result Persistence ---

#[tokio::test]
async fn t1_f11_01_creates_parent_and_screenshots_directories() {
    let tmp = make_temp();
    let wd = WebDriverMockBuilder::new().start().await;
    let port = allocate_ephemeral_port();
    let results = tmp.path().join("nested/dir/results.json");
    let cmd = server_cmd(&tmp, &wd.base_url, port, "*/1 * * * * *", &results);
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    wd.wait_for_stage(0, DomStage::OtpEntryStep3, Duration::from_secs(20))
        .await
        .unwrap();
    no_proxy_client()
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "101010"}))
        .send()
        .await
        .unwrap();

    wait_for_results_len(&results, 1, SERVER_RUN_TIMEOUT).await;
    assert!(results.exists());
    assert!(tmp.path().join("nested/dir/screenshots").is_dir());
}

#[tokio::test]
async fn t1_f11_02_writes_pretty_printed_json_array_with_rfc3339_timestamp() {
    let tmp = make_temp();
    let wd = WebDriverMockBuilder::new().start().await;
    let port = allocate_ephemeral_port();
    let results = tmp.path().join("data/results.json");
    let cmd = server_cmd(&tmp, &wd.base_url, port, "*/1 * * * * *", &results);
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    wd.wait_for_stage(0, DomStage::OtpEntryStep3, Duration::from_secs(20))
        .await
        .unwrap();
    no_proxy_client()
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "202020"}))
        .send()
        .await
        .unwrap();

    let arr = wait_for_results_len(&results, 1, SERVER_RUN_TIMEOUT).await;
    let raw = std::fs::read_to_string(&results).unwrap();
    assert!(raw.contains('\n'), "Expected pretty-printed JSON:\n{raw}");
    let ts = arr[0]["timestamp"].as_str().unwrap();
    chrono::DateTime::parse_from_rfc3339(ts).unwrap();
    assert_eq!(arr[0]["score"], "1650");
    assert_eq!(arr[0]["label"], "Çok İyi");
}

#[tokio::test]
async fn t1_f11_03_appends_to_existing_results_array_preserving_history() {
    let tmp = make_temp();
    let results = tmp.path().join("data/results.json");
    std::fs::create_dir_all(results.parent().unwrap()).unwrap();
    std::fs::write(
        &results,
        serde_json::to_string_pretty(&json!([
            {"timestamp": "2026-11-25T09:00:00Z", "score": "1590", "label": "İyi"}
        ]))
        .unwrap(),
    )
    .unwrap();

    let wd = WebDriverMockBuilder::new().start().await;
    let port = allocate_ephemeral_port();
    let cmd = server_cmd(&tmp, &wd.base_url, port, "*/1 * * * * *", &results);
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    wd.wait_for_stage(0, DomStage::OtpEntryStep3, Duration::from_secs(20))
        .await
        .unwrap();
    no_proxy_client()
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "303030"}))
        .send()
        .await
        .unwrap();

    let arr = wait_for_results_len(&results, 2, SERVER_RUN_TIMEOUT).await;
    assert_eq!(arr[0]["score"], "1590");
    assert_eq!(arr[1]["score"], "1650");
}

#[tokio::test]
async fn t1_f11_04_persists_label_null_when_label_absent() {
    let tmp = make_temp();
    let scenario = SessionScenario {
        score_text: Some("1680".into()),
        label_text: None,
        ..Default::default()
    };
    let wd = WebDriverMockBuilder::new().default_scenario(scenario).start().await;
    let port = allocate_ephemeral_port();
    let results = tmp.path().join("data/results.json");
    let cmd = server_cmd(&tmp, &wd.base_url, port, "*/1 * * * * *", &results);
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    wd.wait_for_stage(0, DomStage::OtpEntryStep3, Duration::from_secs(20))
        .await
        .unwrap();
    no_proxy_client()
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "404040"}))
        .send()
        .await
        .unwrap();

    let arr = wait_for_results_len(&results, 1, SERVER_RUN_TIMEOUT).await;
    assert_eq!(arr[0]["score"], "1680");
    assert!(arr[0]["label"].is_null());
}

#[tokio::test]
async fn t1_f11_05_custom_results_file_relocates_screenshots_dir() {
    let tmp = make_temp();
    let custom_results = tmp.path().join("custom_out/scores.json");
    let scenario = SessionScenario {
        score_selector_mode: ScoreSelectorMode::Absent,
        label_text: None,
        ..Default::default()
    };
    let wd = WebDriverMockBuilder::new().default_scenario(scenario).start().await;
    let port = allocate_ephemeral_port();
    let cmd = server_cmd(&tmp, &wd.base_url, port, "*/1 * * * * *", &custom_results);
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    wd.wait_for_stage(0, DomStage::OtpEntryStep3, Duration::from_secs(20))
        .await
        .unwrap();
    no_proxy_client()
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "505050"}))
        .send()
        .await
        .unwrap();

    let pngs = wait_for_png_in_dir(
        &tmp.path().join("custom_out/screenshots"),
        SERVER_RUN_TIMEOUT,
    )
    .await;
    assert_valid_png(&pngs[0]);
}

// --- F12: CI Workflow, .env.example & Docs ---

#[test]
fn t1_f12_01_env_example_contains_all_18_keys_and_defaults() {
    let env_ex = read_repo_file(".env.example");
    let expected_keys = [
        "FINDEKS_TC",
        "FINDEKS_TC_ID",
        "FINDEKS_PASSWORD",
        "FINDEKS_LOGIN_URL=https://isube.findeks.com/ers/login.xhtml",
        "UPSTASH_URL",
        "UPSTASH_TOKEN",
        "OTP_POLL_INTERVAL_MS=5000",
        "OTP_TIMEOUT_MS=180000",
        "WEBHOOK_HOST=0.0.0.0",
        "WEBHOOK_PORT=3000",
        "CRON_SCHEDULE=0 0 9 * * Tue",
        "RESULTS_FILE=./data/results.json",
        "ERROR_SHOTS_DIR",
        "WEBDRIVER_URL",
        "HEADLESS=true",
        "FINDEKS_MODE",
        "FINDEKS_SCORE_SELECTORS",
        "FINDEKS_SCORE_LABEL_SELECTORS",
        "FINDEKS_PROCEED_SELECTORS",
    ];
    for key in expected_keys {
        assert!(env_ex.contains(key), ".env.example missing {key}");
    }
}

#[test]
fn t1_f12_02_ci_workflow_triggers_runner_and_linux_tls_deps() {
    let wf = read_repo_file(".github/workflows/findeks.yml");
    assert!(wf.contains("cron: '0 7 * * 2'"));
    assert!(wf.contains("workflow_dispatch"));
    assert!(wf.contains("runs-on: ubuntu-latest"));
    assert!(wf.contains("timeout-minutes: 15"));
    assert!(wf.contains("pkg-config"));
    assert!(wf.contains("libssl-dev"));
}

#[test]
fn t1_f12_03_ci_workflow_runs_rust_tests_chromedriver_serverless_and_uploads_shots() {
    let wf = read_repo_file(".github/workflows/findeks.yml");
    assert!(wf.contains("dtolnay/rust-toolchain@stable"));
    assert!(wf.contains("Swatinem/rust-cache@v2"));
    assert!(wf.contains("browser-actions/setup-chrome@v1"));
    assert!(wf.contains("cargo test --locked"));
    assert!(wf.contains("chromedriver --port=9515"));
    assert!(wf.contains("cargo run --release --locked -- serverless"));
    assert!(wf.contains("if: failure()"));
    assert!(wf.contains("errorShots/"));
}

#[test]
fn t1_f12_04_readme_documents_modes_endpoints_and_corrected_curl_payload() {
    let readme = read_repo_file("README.md");
    assert!(readme.contains("findeks-auto serverless"));
    assert!(readme.contains("findeks-auto server"));
    assert!(readme.contains("GET /health"));
    assert!(readme.contains("POST /api/webhook/otp"));
    assert!(readme.contains("GET /api/otp-status"));
    assert!(readme.contains("{\"message\":\"Giriş şifreniz: 123456\"}"));
    assert!(readme.contains("400"));
    assert!(readme.contains("422"));
}

#[test]
fn t1_f12_05_gitignore_ignores_rust_and_runtime_artifacts() {
    let gi = read_repo_file(".gitignore");
    for pattern in ["target/", ".env", "data/", "errorShots/"] {
        assert!(gi.contains(pattern), ".gitignore missing {pattern}");
    }
}

// ============================================================================
// TIER 2: BOUNDARY, NEGATIVE, FAULT-INJECTION & ERROR-PATH (F1-F12, 60 TESTS)
// ============================================================================

// --- F1 Negative / Pitfall Checks ---

#[test]
fn t2_f1_01_rewrite_plan_flags_missing_node_deps_d9() {
    let plan = read_repo_file("REWRITE_PLAN.md");
    assert!(plan.contains("**D9**") && plan.contains("express") && plan.contains("node-cron"));
}

#[test]
fn t2_f1_02_rewrite_plan_documents_eventemitter_race_and_stealth_timing() {
    let plan = read_repo_file("REWRITE_PLAN.md");
    assert!(plan.contains("**D11**") && plan.contains("EventEmitter"));
    assert!(plan.contains("**D13**") && plan.contains("navigator.webdriver"));
}

#[test]
fn t2_f1_03_rewrite_plan_documents_aws_lc_rs_pitfall_and_native_tls_mitigation() {
    let plan = read_repo_file("REWRITE_PLAN.md");
    assert!(plan.contains("aws-lc-rs") && plan.contains("native-tls"));
}

#[test]
fn t2_f1_04_rewrite_plan_documents_windows_gnu_non_ascii_and_dlltool_pitfalls() {
    let plan = read_repo_file("REWRITE_PLAN.md");
    assert!(plan.contains("dlltool.exe") && plan.contains("as.exe"));
    assert!(plan.contains("ld.exe") && plan.contains("non-ASCII"));
}

#[test]
fn t2_f1_05_rewrite_plan_forbids_silent_null_score_persistence() {
    let plan = read_repo_file("REWRITE_PLAN.md");
    assert!(plan.contains("**D5**") && plan.contains("fail loudly"));
}

// --- F2 Negative / CLI Validation ---

#[tokio::test]
async fn t2_f2_01_no_subcommand_no_mode_no_ci_exits_2() {
    let tmp = make_temp();
    let cmd = clean_command(tmp.path());
    let out = run_cli_with_timeout(cmd, Duration::from_secs(10)).await;
    assert_eq!(out.exit_code, Some(2));
}

#[tokio::test]
async fn t2_f2_02_invalid_mode_flag_exits_nonzero() {
    let tmp = make_temp();
    let mut cmd = clean_command(tmp.path());
    cmd.args(["--mode", "invalid"]);
    let out = run_cli_with_timeout(cmd, Duration::from_secs(10)).await;
    assert!(!out.success);
    assert_eq!(out.exit_code, Some(2));
}

#[tokio::test]
async fn t2_f2_03_unknown_subcommand_exits_nonzero() {
    let tmp = make_temp();
    let mut cmd = clean_command(tmp.path());
    cmd.arg("unknown-subcmd");
    let out = run_cli_with_timeout(cmd, Duration::from_secs(10)).await;
    assert!(!out.success);
    assert_eq!(out.exit_code, Some(2));
}

#[tokio::test]
async fn t2_f2_04_invalid_findeks_mode_env_exits_nonzero() {
    let tmp = make_temp();
    let mut cmd = clean_command(tmp.path());
    cmd.env("FINDEKS_MODE", "invalid");
    let out = run_cli_with_timeout(cmd, Duration::from_secs(10)).await;
    assert!(!out.success);
}

#[test]
fn t2_f2_05_cargo_lock_findeks_auto_has_no_aws_lc_or_openssl_direct_dep() {
    let lock = read_repo_file("Cargo.lock");
    let start = lock
        .find("name = \"findeks-auto\"")
        .expect("findeks-auto block in Cargo.lock");
    let block_end = lock[start..].find("\n[[package]]").map(|i| start + i).unwrap_or(lock.len());
    let pkg_block = &lock[start..block_end];
    for forbidden in ["aws-lc-sys", "aws-lc-rs", "openssl-sys", "rustls", "webdriverio"] {
        assert!(!pkg_block.contains(forbidden), "Unexpected direct dep {forbidden}");
    }
    assert!(!lock.contains("name = \"aws-lc-sys\""));
}

// --- F3 Boundary / Pre-Network Config Errors ---

#[tokio::test]
async fn t2_f3_01_missing_tc_fails_before_upstash_or_webdriver() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new().start().await;
    let wd = WebDriverMockBuilder::new().start().await;

    let mut cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    cmd.env_remove("FINDEKS_TC").env_remove("FINDEKS_TC_ID");
    let out = run_cli_with_timeout(cmd, Duration::from_secs(10)).await;
    assert!(!out.success);
    assert_eq!(upstash.call_count(), 0);
    assert_eq!(wd.session_count(), 0);
}

#[tokio::test]
async fn t2_f3_02_whitespace_password_in_server_mode_exits_before_bind() {
    let tmp = make_temp();
    let wd = WebDriverMockBuilder::new().start().await;
    let port = allocate_ephemeral_port();
    let results = tmp.path().join("data/results.json");
    let mut cmd = server_cmd(&tmp, &wd.base_url, port, "0 0 9 * * Tue", &results);
    cmd.env("FINDEKS_PASSWORD", "   ");
    let mut guard = ChildGuard::spawn(cmd);

    let status = guard
        .wait_for_exit(Duration::from_secs(5))
        .await
        .expect("server must exit on empty password");
    assert!(!status.success());
    assert_eq!(wd.session_count(), 0);
}

#[tokio::test]
async fn t2_f3_03_missing_upstash_vars_fails_before_webdriver() {
    let tmp = make_temp();
    let wd = WebDriverMockBuilder::new().start().await;

    let mut cmd = serverless_cmd(&tmp, "http://127.0.0.1:9", &wd.base_url, Some("serverless"));
    cmd.env_remove("UPSTASH_URL").env_remove("UPSTASH_TOKEN");
    let out = run_cli_with_timeout(cmd, Duration::from_secs(10)).await;
    assert!(!out.success);
    assert_eq!(wd.session_count(), 0);
}

#[tokio::test]
async fn t2_f3_04_invalid_or_zero_otp_timeout_rejected() {
    let upstash = UpstashMockBuilder::new().start().await;
    let wd = WebDriverMockBuilder::new().start().await;

    for bad_val in ["not_a_number", "0"] {
        let tmp = make_temp();
        let mut cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
        cmd.env("OTP_TIMEOUT_MS", bad_val);
        let out = run_cli_with_timeout(cmd, Duration::from_secs(10)).await;
        assert!(!out.success, "OTP_TIMEOUT_MS={bad_val} should fail");
        assert_eq!(upstash.call_count(), 0);
    }
}

#[tokio::test]
async fn t2_f3_05_invalid_login_url_or_webhook_port_rejected() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new().start().await;
    let wd = WebDriverMockBuilder::new().start().await;

    let mut cmd1 = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    cmd1.env("FINDEKS_LOGIN_URL", "not-a-url");
    let out1 = run_cli_with_timeout(cmd1, Duration::from_secs(10)).await;
    assert!(!out1.success);

    let results = tmp.path().join("data/results.json");
    let mut cmd2 = server_cmd(&tmp, &wd.base_url, 0, "0 0 9 * * Tue", &results);
    cmd2.env("WEBHOOK_PORT", "99999");
    let mut guard = ChildGuard::spawn(cmd2);
    let st = guard
        .wait_for_exit(Duration::from_secs(5))
        .await
        .expect("invalid port must exit");
    assert!(!st.success());
}

// --- F4 Upstash Fault Injection ---

#[tokio::test]
async fn t2_f4_01_clear_otp_500_is_non_fatal_warning() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .del_mode(UpstashDelMode::HttpError(500, "Redis glitch".into()))
        .set_consumed_mode(UpstashSetMode::HttpError(500, "Still glitching".into()))
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("123987".into()))])
        .start()
        .await;
    let wd = WebDriverMockBuilder::new().start().await;

    let cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(out.success, "clear_otp 500 should be non-fatal: {}", out.combined());
}

#[tokio::test]
async fn t2_f4_02_clear_otp_noperm_and_fallback_403_both_non_fatal() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .del_mode(UpstashDelMode::Noperm)
        .set_consumed_mode(UpstashSetMode::HttpError(403, "Forbidden".into()))
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("456123".into()))])
        .start()
        .await;
    let wd = WebDriverMockBuilder::new().start().await;

    let cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(out.success, "NOPERM + 403 fallback should be non-fatal: {}", out.combined());
}

#[tokio::test]
async fn t2_f4_03_wait_for_otp_401_fails_loudly_and_closes_session() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .expected_token("correct_token")
        .del_mode(UpstashDelMode::Ok)
        .start()
        .await;
    let wd = WebDriverMockBuilder::new().start().await;

    // Pass wrong UPSTASH_TOKEN -> /get returns 401
    let mut cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    cmd.env("UPSTASH_TOKEN", "wrong_token");
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(!out.success);
    assert!(out.combined().contains("401"), "Expected 401 error: {}", out.combined());
    assert!(wd.all_sessions_closed());
}

#[tokio::test]
async fn t2_f4_04_wait_for_otp_ignores_non_word_bounded_and_wrong_length_digits() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![
            UpstashGetReply::JsonResult(Some("12345".into())),
            UpstashGetReply::JsonResult(Some("1234567".into())),
            UpstashGetReply::JsonResult(Some("abc123456def".into())),
        ])
        .default_get_reply(UpstashGetReply::JsonResult(Some("abc654321".into())))
        .start()
        .await;
    let wd = WebDriverMockBuilder::new().start().await;

    let mut cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    cmd.env("OTP_TIMEOUT_MS", "350");
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(!out.success);
    assert!(wd.all_sessions_closed());
}

#[tokio::test]
async fn t2_f4_05_wait_for_otp_malformed_json_fails_and_closes_session() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::MalformedJson("{bad json".into())])
        .start()
        .await;
    let wd = WebDriverMockBuilder::new().start().await;

    let cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(!out.success);
    assert!(wd.all_sessions_closed());
    let pngs = find_png_files(&tmp.path().join("errorShots"));
    assert!(!pngs.is_empty());
}

// --- F5 Browser & Thirtyfour Error Paths ---

#[tokio::test]
async fn t2_f5_01_unreachable_webdriver_url_exits_nonzero() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new().start().await;
    let dead_port = allocate_ephemeral_port();
    let dead_wd = format!("http://127.0.0.1:{dead_port}");

    let cmd = serverless_cmd(&tmp, &upstash.base_url, &dead_wd, Some("serverless"));
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(!out.success);
}

#[tokio::test]
async fn t2_f5_02_session_not_created_500_exits_nonzero() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new().start().await;
    let scenario = SessionScenario {
        fail_session_create: true,
        ..Default::default()
    };
    let wd = WebDriverMockBuilder::new().default_scenario(scenario).start().await;

    let cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(!out.success);
}

#[tokio::test]
async fn t2_f5_03_url_navigation_error_still_closes_session() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new().start().await;
    let scenario = SessionScenario {
        fail_at_url: true,
        ..Default::default()
    };
    let wd = WebDriverMockBuilder::new().default_scenario(scenario).start().await;

    let cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(!out.success);
    assert!(wd.all_sessions_closed());
}

#[tokio::test]
async fn t2_f5_04_screenshot_failure_preserves_original_error_and_closes_session() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("123456".into()))])
        .start()
        .await;
    let scenario = SessionScenario {
        score_selector_mode: ScoreSelectorMode::Absent,
        label_text: None,
        fail_screenshot: true,
        ..Default::default()
    };
    let wd = WebDriverMockBuilder::new().default_scenario(scenario).start().await;

    let cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(!out.success);
    assert!(wd.all_sessions_closed());
}

#[tokio::test]
async fn t2_f5_05_loopback_bypasses_dead_http_proxy() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("654321".into()))])
        .start()
        .await;
    let wd = WebDriverMockBuilder::new().start().await;

    let mut cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    cmd.env("HTTP_PROXY", "http://127.0.0.1:9")
        .env("HTTPS_PROXY", "http://127.0.0.1:9");
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(out.success, "Loopback must bypass HTTP_PROXY: {}", out.combined());
}

// --- F6 Automation Flow Failures ---

#[tokio::test]
async fn t2_f6_01_missing_security_next_button_fails_writes_png_closes_session() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new().start().await;
    let scenario = SessionScenario {
        fail_at_step: Some(FailAtStep::SecurityNext),
        ..Default::default()
    };
    let wd = WebDriverMockBuilder::new().default_scenario(scenario).start().await;

    let cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(!out.success);
    assert!(wd.all_sessions_closed());
    let pngs = find_png_files(&tmp.path().join("errorShots"));
    assert!(!pngs.is_empty());
    assert_valid_png(&pngs[0]);
}

#[tokio::test]
async fn t2_f6_02_missing_otp_field_fails_with_otp_girilen_error() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new().start().await;
    let scenario = SessionScenario {
        fail_at_step: Some(FailAtStep::OtpField),
        ..Default::default()
    };
    let wd = WebDriverMockBuilder::new().default_scenario(scenario).start().await;

    let cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    let out = run_cli_with_timeout(cmd, Duration::from_secs(60)).await;
    assert!(!out.success);
    assert!(out.combined().contains("otpGirilen"), "Expected otpGirilen error: {}", out.combined());
    assert!(wd.all_sessions_closed());
}

#[tokio::test]
async fn t2_f6_03_canvas_only_score_screen_logs_diagnostics_and_saves_png() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("123456".into()))])
        .start()
        .await;
    let scenario = SessionScenario {
        score_selector_mode: ScoreSelectorMode::CanvasOnly,
        label_text: None,
        ..Default::default()
    };
    let wd = WebDriverMockBuilder::new().default_scenario(scenario).start().await;

    let cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    let out = run_cli_with_timeout(cmd, Duration::from_secs(60)).await;
    assert!(!out.success);
    let combined = out.combined();
    assert!(
        combined.contains("Possible <canvas>-rendered credit score detected"),
        "Expected canvas diagnostic warning: {combined}"
    );
    assert!(
        combined.contains("canvas#creditScoreCanvas"),
        "Expected canvas#creditScoreCanvas in diagnostics: {combined}"
    );
    assert!(wd.all_sessions_closed());
    let pngs = find_png_files(&tmp.path().join("errorShots"));
    assert!(!pngs.is_empty());
    assert_valid_png(&pngs[0]);
}

#[tokio::test]
async fn t2_f6_04_whitespace_only_score_fails_loudly_and_saves_png() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("123456".into()))])
        .start()
        .await;
    let scenario = SessionScenario {
        score_text: Some("   \t\n ".into()),
        ..Default::default()
    };
    let wd = WebDriverMockBuilder::new().default_scenario(scenario).start().await;

    let cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    let out = run_cli_with_timeout(cmd, Duration::from_secs(60)).await;
    assert!(!out.success);
    assert!(wd.all_sessions_closed());
    assert!(!find_png_files(&tmp.path().join("errorShots")).is_empty());
}

#[tokio::test]
async fn t2_f6_05_missing_second_agreement_checkbox_fails_before_proceed() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("123456".into()))])
        .start()
        .await;
    let scenario = SessionScenario {
        fail_at_step: Some(FailAtStep::Agreement2),
        ..Default::default()
    };
    let wd = WebDriverMockBuilder::new().default_scenario(scenario).start().await;

    let cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(!out.success);
    let tel = wd.session_telemetry(0).unwrap();
    assert_eq!(tel.current_stage, DomStage::AgreementsStep6);
    assert!(tel.closed);
}

// --- F7 Serverless Error Paths ---

#[tokio::test]
async fn t2_f7_01_serverless_otp_timeout_writes_png_and_closes_session() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .default_get_reply(UpstashGetReply::JsonResult(None))
        .start()
        .await;
    let wd = WebDriverMockBuilder::new().start().await;

    let mut cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    cmd.env("OTP_TIMEOUT_MS", "450");
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(!out.success);
    assert!(wd.all_sessions_closed());
    let pngs = find_png_files(&tmp.path().join("errorShots"));
    assert!(!pngs.is_empty());
    assert_valid_png(&pngs[0]);
}

#[tokio::test]
async fn t2_f7_02_custom_nested_error_shots_dir_receives_valid_png() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("123456".into()))])
        .start()
        .await;
    let scenario = SessionScenario {
        score_selector_mode: ScoreSelectorMode::Absent,
        label_text: None,
        ..Default::default()
    };
    let wd = WebDriverMockBuilder::new().default_scenario(scenario).start().await;
    let custom_shots = tmp.path().join("nested/shots/here");

    let mut cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    cmd.env("ERROR_SHOTS_DIR", &custom_shots);
    let out = run_cli_with_timeout(cmd, Duration::from_secs(60)).await;
    assert!(!out.success);
    let pngs = find_png_files(&custom_shots);
    assert!(!pngs.is_empty());
    assert_valid_png(&pngs[0]);
}

#[tokio::test]
async fn t2_f7_03_unmatched_custom_score_selectors_fail_without_hang() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("123456".into()))])
        .start()
        .await;
    let wd = WebDriverMockBuilder::new().start().await;

    let mut cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    cmd.env("FINDEKS_SCORE_SELECTORS", "div#does-not-exist");
    let out = run_cli_with_timeout(cmd, Duration::from_secs(60)).await;
    assert!(!out.success);
    assert!(wd.all_sessions_closed());
}

#[tokio::test]
async fn t2_f7_04_upstash_502_bad_gateway_mid_polling_fails_cleanly() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![
            UpstashGetReply::JsonResult(None),
            UpstashGetReply::HttpError(502, "Bad Gateway".into()),
        ])
        .start()
        .await;
    let wd = WebDriverMockBuilder::new().start().await;

    let cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(!out.success);
    assert!(out.combined().contains("502"));
    assert!(wd.all_sessions_closed());
}

#[tokio::test]
async fn t2_f7_05_secrets_never_leaked_in_stdout_or_stderr_on_failure() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("123456".into()))])
        .start()
        .await;
    let scenario = SessionScenario {
        score_selector_mode: ScoreSelectorMode::CanvasOnly,
        label_text: None,
        ..Default::default()
    };
    let wd = WebDriverMockBuilder::new().default_scenario(scenario).start().await;

    let cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    let out = run_cli_with_timeout(cmd, Duration::from_secs(60)).await;
    assert!(!out.success);
    let combined = out.combined();
    assert!(!combined.contains("12345678901"), "TC leaked!");
    assert!(!combined.contains("test_secret_pass_99"), "Password leaked!");
    assert!(!combined.contains("upstash_secret_token_abc"), "Upstash token leaked!");
}

// --- F8 Webhook HTTP API Negative / Edge Cases ---

#[tokio::test]
async fn t2_f8_01_webhook_malformed_json_returns_400() {
    let tmp = make_temp();
    let wd = WebDriverMockBuilder::new().start().await;
    let port = allocate_ephemeral_port();
    let results = tmp.path().join("data/results.json");
    let cmd = server_cmd(&tmp, &wd.base_url, port, "0 0 9 * * Tue", &results);
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    let resp = no_proxy_client()
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .header("Content-Type", "application/json")
        .body("{bad")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status().as_u16(), 400);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["success"], false);
    assert!(
        body["message"]
            .as_str()
            .unwrap_or("")
            .contains("Invalid payload"),
        "Expected 'Invalid payload' in 400 message: {body}"
    );
}

#[tokio::test]
async fn t2_f8_02_webhook_missing_or_non_string_message_returns_400() {
    let tmp = make_temp();
    let wd = WebDriverMockBuilder::new().start().await;
    let port = allocate_ephemeral_port();
    let results = tmp.path().join("data/results.json");
    let cmd = server_cmd(&tmp, &wd.base_url, port, "0 0 9 * * Tue", &results);
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    let client = no_proxy_client();
    for payload in [json!({"otp": "123456"}), json!({"message": 123456})] {
        let resp = client
            .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
            .json(&payload)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status().as_u16(), 400, "payload={payload}");
        let body: Value = resp.json().await.unwrap();
        assert_eq!(body["success"], false, "payload={payload}");
        assert!(
            body["message"]
                .as_str()
                .unwrap_or("")
                .contains("Invalid payload"),
            "Expected 'Invalid payload' for payload={payload}: {body}"
        );
    }
}

#[tokio::test]
async fn t2_f8_03_webhook_empty_message_returns_400() {
    let tmp = make_temp();
    let wd = WebDriverMockBuilder::new().start().await;
    let port = allocate_ephemeral_port();
    let results = tmp.path().join("data/results.json");
    let cmd = server_cmd(&tmp, &wd.base_url, port, "0 0 9 * * Tue", &results);
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    let resp = no_proxy_client()
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": ""}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status().as_u16(), 400);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["success"], false);
    assert!(
        body["message"]
            .as_str()
            .unwrap_or("")
            .contains("Invalid payload"),
        "Expected 'Invalid payload' in 400 message: {body}"
    );
}

#[tokio::test]
async fn t2_f8_04_webhook_no_6_digit_otp_returns_422() {
    let tmp = make_temp();
    let wd = WebDriverMockBuilder::new().start().await;
    let port = allocate_ephemeral_port();
    let results = tmp.path().join("data/results.json");
    let cmd = server_cmd(&tmp, &wd.base_url, port, "0 0 9 * * Tue", &results);
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    let resp = no_proxy_client()
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "No digits here or 12345 or 1234567"}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status().as_u16(), 422);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["success"], false);
    assert!(
        body["message"]
            .as_str()
            .unwrap_or("")
            .contains("No 6-digit OTP found"),
        "Expected 'No 6-digit OTP found' in 422 message: {body}"
    );
}

#[tokio::test]
async fn t2_f8_05_empty_otp_status_and_wrong_method_on_health() {
    let tmp = make_temp();
    let wd = WebDriverMockBuilder::new().start().await;
    let port = allocate_ephemeral_port();
    let results = tmp.path().join("data/results.json");
    let cmd = server_cmd(&tmp, &wd.base_url, port, "0 0 9 * * Tue", &results);
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    let client = no_proxy_client();
    let st: Value = client
        .get(format!("http://127.0.0.1:{port}/api/otp-status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st, json!({"ready": false, "otp": null}));

    let bad_method = client
        .post(format!("http://127.0.0.1:{port}/health"))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_method.status().as_u16(), 405);
}

// --- F9 OtpHub Edge & Race Scenarios ---

#[tokio::test]
async fn t2_f9_01_local_server_timeout_when_no_webhook_arrives() {
    let tmp = make_temp();
    let wd = WebDriverMockBuilder::new().start().await;
    let port = allocate_ephemeral_port();
    let results = tmp.path().join("data/results.json");
    let mut cmd = server_cmd(&tmp, &wd.base_url, port, "*/1 * * * * *", &results);
    cmd.env("OTP_TIMEOUT_MS", "350");
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    wd.wait_for_session_closed(0, Duration::from_secs(25))
        .await
        .unwrap();
    assert!(!results.exists());
    assert!(!find_png_files(&tmp.path().join("data/screenshots")).is_empty());
}

#[tokio::test]
async fn t2_f9_02_422_webhook_does_not_unblock_waiter() {
    let tmp = make_temp();
    let wd = WebDriverMockBuilder::new().start().await;
    let port = allocate_ephemeral_port();
    let results = tmp.path().join("data/results.json");
    let cmd = server_cmd(&tmp, &wd.base_url, port, "*/1 * * * * *", &results);
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    wd.wait_for_stage(0, DomStage::OtpEntryStep3, Duration::from_secs(20))
        .await
        .unwrap();
    let client = no_proxy_client();
    let bad = client
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "Promo SMS without 6 digits"}))
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status().as_u16(), 422);

    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!wd.session_telemetry(0).unwrap().closed);

    client
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "Valid: 741852"}))
        .send()
        .await
        .unwrap();
    let arr = wait_for_results_len(&results, 1, SERVER_RUN_TIMEOUT).await;
    assert_eq!(arr[0]["score"], "1650");
}

#[tokio::test]
async fn t2_f9_03_400_webhook_does_not_disrupt_active_waiter() {
    let tmp = make_temp();
    let wd = WebDriverMockBuilder::new().start().await;
    let port = allocate_ephemeral_port();
    let results = tmp.path().join("data/results.json");
    let cmd = server_cmd(&tmp, &wd.base_url, port, "*/1 * * * * *", &results);
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    wd.wait_for_stage(0, DomStage::OtpEntryStep3, Duration::from_secs(20))
        .await
        .unwrap();
    let client = no_proxy_client();
    let bad = client
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"wrong": "field"}))
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status().as_u16(), 400);

    client
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "Code: 852963"}))
        .send()
        .await
        .unwrap();
    let arr = wait_for_results_len(&results, 1, SERVER_RUN_TIMEOUT).await;
    assert_eq!(arr[0]["score"], "1650");
}

#[tokio::test]
async fn t2_f9_04_consecutive_runs_never_reuse_prior_otp() {
    let tmp = make_temp();
    let wd = WebDriverMockBuilder::new().start().await;
    let port = allocate_ephemeral_port();
    let results = tmp.path().join("data/results.json");
    let cmd = server_cmd(&tmp, &wd.base_url, port, "*/1 * * * * *", &results);
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    let client = no_proxy_client();
    wd.wait_for_stage(0, DomStage::OtpEntryStep3, Duration::from_secs(20))
        .await
        .unwrap();
    client
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "111111"}))
        .send()
        .await
        .unwrap();
    let _ = wait_for_results_len(&results, 1, SERVER_RUN_TIMEOUT).await;

    // Wait for Run 2 to reach OtpEntryStep3; must NOT immediately type 111111
    wd.wait_for_stage(1, DomStage::OtpEntryStep3, Duration::from_secs(20))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!wd
        .session_telemetry(1)
        .unwrap()
        .typed_values
        .contains_key("otpGirilen"));

    client
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "222222"}))
        .send()
        .await
        .unwrap();
    let arr = wait_for_results_len(&results, 2, SERVER_RUN_TIMEOUT).await;
    assert_eq!(arr.len(), 2);
    assert_eq!(
        wd.session_telemetry(1).unwrap().typed_values.get("otpGirilen").map(String::as_str),
        Some("222222")
    );
}

#[tokio::test]
async fn t2_f9_05_late_otp_after_timeout_ignored_by_next_run() {
    let tmp = make_temp();
    let wd = WebDriverMockBuilder::new().start().await;
    let port = allocate_ephemeral_port();
    let results = tmp.path().join("data/results.json");
    // Fire twice spaced far enough apart or 1s cron with short timeout
    let mut cmd = server_cmd(&tmp, &wd.base_url, port, "*/3 * * * * *", &results);
    cmd.env("OTP_TIMEOUT_MS", "300");
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    // Run 1 times out quickly (300ms)
    wd.wait_for_session_closed(0, Duration::from_secs(25))
        .await
        .unwrap();
    // Post late OTP after Run 1 closed and before Run 2 starts
    let client = no_proxy_client();
    client
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "Late: 999999"}))
        .send()
        .await
        .unwrap();

    // Run 2 starts on next tick and must ignore late 999999 and time out too
    wd.wait_for_session_closed(1, Duration::from_secs(25))
        .await
        .unwrap();
    assert!(!wd
        .session_telemetry(1)
        .unwrap()
        .typed_values
        .contains_key("otpGirilen"));
}

// --- F10 Scheduler Negative / Robustness ---

#[tokio::test]
async fn t2_f10_01_invalid_cron_expression_exits_nonzero_on_startup() {
    let tmp = make_temp();
    let wd = WebDriverMockBuilder::new().start().await;
    let port = allocate_ephemeral_port();
    let results = tmp.path().join("data/results.json");
    let cmd = server_cmd(&tmp, &wd.base_url, port, "not a cron", &results);
    let mut guard = ChildGuard::spawn(cmd);

    let st = guard
        .wait_for_exit(Duration::from_secs(5))
        .await
        .expect("invalid cron must exit immediately");
    assert!(!st.success());
}

#[tokio::test]
async fn t2_f10_02_out_of_range_five_field_dow_exits_nonzero() {
    for bad_cron in ["0 9 * * 8", "0 9 * * Foo"] {
        let tmp = make_temp();
        let wd = WebDriverMockBuilder::new().start().await;
        let port = allocate_ephemeral_port();
        let results = tmp.path().join("data/results.json");
        let cmd = server_cmd(&tmp, &wd.base_url, port, bad_cron, &results);
        let mut guard = ChildGuard::spawn(cmd);

        let st = guard
            .wait_for_exit(Duration::from_secs(5))
            .await
            .expect("bad DOW cron must exit");
        assert!(!st.success(), "bad_cron={bad_cron}");
    }
}

#[tokio::test]
async fn t2_f10_03_failed_scheduled_run_keeps_server_alive_for_next_tick() {
    let tmp = make_temp();
    let wd = WebDriverMockBuilder::new()
        .with_scenarios(vec![
            SessionScenario {
                fail_at_step: Some(FailAtStep::SecurityNext),
                ..Default::default()
            },
            SessionScenario {
                score_text: Some("1705".into()),
                ..Default::default()
            },
        ])
        .start()
        .await;
    let port = allocate_ephemeral_port();
    let results = tmp.path().join("data/results.json");
    let cmd = server_cmd(&tmp, &wd.base_url, port, "*/1 * * * * *", &results);
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    // Run 1 fails
    wd.wait_for_session_closed(0, Duration::from_secs(25))
        .await
        .unwrap();
    // /health stays 200
    let health = no_proxy_client()
        .get(format!("http://127.0.0.1:{port}/health"))
        .send()
        .await
        .unwrap();
    assert_eq!(health.status().as_u16(), 200);

    // Run 2 starts and succeeds
    wd.wait_for_stage(1, DomStage::OtpEntryStep3, Duration::from_secs(25))
        .await
        .unwrap();
    no_proxy_client()
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "321654"}))
        .send()
        .await
        .unwrap();
    let arr = wait_for_results_len(&results, 1, SERVER_RUN_TIMEOUT).await;
    assert_eq!(arr[0]["score"], "1705");
}

#[tokio::test]
async fn t2_f10_04_server_stop_leaves_results_json_intact() {
    let tmp = make_temp();
    let wd = WebDriverMockBuilder::new().start().await;
    let port = allocate_ephemeral_port();
    let results = tmp.path().join("data/results.json");
    let cmd = server_cmd(&tmp, &wd.base_url, port, "*/1 * * * * *", &results);
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    wd.wait_for_stage(0, DomStage::OtpEntryStep3, Duration::from_secs(20))
        .await
        .unwrap();
    no_proxy_client()
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "777666"}))
        .send()
        .await
        .unwrap();
    let _ = wait_for_results_len(&results, 1, SERVER_RUN_TIMEOUT).await;
    guard.kill_and_wait();

    let raw = std::fs::read_to_string(&results).unwrap();
    let parsed: Value = serde_json::from_str(&raw).expect("results.json must remain valid JSON");
    assert_eq!(parsed.as_array().unwrap()[0]["score"], "1650");
}

#[tokio::test]
async fn t2_f10_05_posix_sunday_0_and_7_both_accepted() {
    for expr in ["0 9 * * 0", "0 9 * * 7"] {
        let tmp = make_temp();
        let wd = WebDriverMockBuilder::new().start().await;
        let port = allocate_ephemeral_port();
        let results = tmp.path().join("data/results.json");
        let cmd = server_cmd(&tmp, &wd.base_url, port, expr, &results);
        let mut guard = ChildGuard::spawn(cmd);
        guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();
    }
}

// --- F11 Persistence Edge & Recovery ---

#[tokio::test]
async fn t2_f11_01_corrupt_results_json_recovers_to_new_array() {
    let tmp = make_temp();
    let results = tmp.path().join("data/results.json");
    std::fs::create_dir_all(results.parent().unwrap()).unwrap();
    std::fs::write(&results, "{not valid json").unwrap();

    let wd = WebDriverMockBuilder::new().start().await;
    let port = allocate_ephemeral_port();
    let cmd = server_cmd(&tmp, &wd.base_url, port, "*/1 * * * * *", &results);
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    wd.wait_for_stage(0, DomStage::OtpEntryStep3, Duration::from_secs(20))
        .await
        .unwrap();
    no_proxy_client()
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "123123"}))
        .send()
        .await
        .unwrap();

    let arr = wait_for_results_len(&results, 1, SERVER_RUN_TIMEOUT).await;
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0]["score"], "1650");
}

#[tokio::test]
async fn t2_f11_02_empty_or_non_array_results_json_recovers() {
    for seed in ["", "{}"] {
        let tmp = make_temp();
        let results = tmp.path().join("data/results.json");
        std::fs::create_dir_all(results.parent().unwrap()).unwrap();
        std::fs::write(&results, seed).unwrap();

        let wd = WebDriverMockBuilder::new().start().await;
        let port = allocate_ephemeral_port();
        let cmd = server_cmd(&tmp, &wd.base_url, port, "*/1 * * * * *", &results);
        let mut guard = ChildGuard::spawn(cmd);
        guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

        wd.wait_for_stage(0, DomStage::OtpEntryStep3, Duration::from_secs(20))
            .await
            .unwrap();
        no_proxy_client()
            .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
            .json(&json!({"message": "456456"}))
            .send()
            .await
            .unwrap();

        let arr = wait_for_results_len(&results, 1, SERVER_RUN_TIMEOUT).await;
        assert_eq!(arr.len(), 1);
        assert_eq!(arr[0]["score"], "1650");
    }
}

#[tokio::test]
async fn t2_f11_03_failed_run_never_appends_null_record() {
    let tmp = make_temp();
    let results = tmp.path().join("data/results.json");
    std::fs::create_dir_all(results.parent().unwrap()).unwrap();
    let initial = json!([{"timestamp": "2026-11-24T09:00:00Z", "score": "1600", "label": "İyi"}]);
    std::fs::write(&results, serde_json::to_string_pretty(&initial).unwrap()).unwrap();

    let scenario = SessionScenario {
        score_selector_mode: ScoreSelectorMode::CanvasOnly,
        label_text: None,
        ..Default::default()
    };
    let wd = WebDriverMockBuilder::new().default_scenario(scenario).start().await;
    let port = allocate_ephemeral_port();
    let cmd = server_cmd(&tmp, &wd.base_url, port, "*/1 * * * * *", &results);
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    wd.wait_for_stage(0, DomStage::OtpEntryStep3, Duration::from_secs(20))
        .await
        .unwrap();
    no_proxy_client()
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "789789"}))
        .send()
        .await
        .unwrap();

    wd.wait_for_session_closed(0, SERVER_RUN_TIMEOUT).await.unwrap();
    let pngs = wait_for_png_in_dir(&tmp.path().join("data/screenshots"), Duration::from_secs(5)).await;
    assert_valid_png(&pngs[0]);

    let final_arr: Value = serde_json::from_str(&std::fs::read_to_string(&results).unwrap()).unwrap();
    assert_eq!(final_arr.as_array().unwrap().len(), 1);
    assert_eq!(final_arr[0]["score"], "1600");
}

#[tokio::test]
async fn t2_f11_04_unwritable_results_parent_does_not_panic_server() {
    let tmp = make_temp();
    let unwritable_results = tmp.path().join("data/results_is_a_dir");
    std::fs::create_dir_all(&unwritable_results).unwrap();

    let wd = WebDriverMockBuilder::new().start().await;
    let port = allocate_ephemeral_port();
    let cmd = server_cmd(&tmp, &wd.base_url, port, "*/1 * * * * *", &unwritable_results);
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    wd.wait_for_stage(0, DomStage::OtpEntryStep3, Duration::from_secs(20))
        .await
        .unwrap();
    no_proxy_client()
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "135790"}))
        .send()
        .await
        .unwrap();

    wd.wait_for_session_closed(0, SERVER_RUN_TIMEOUT).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    // HTTP server must remain alive even after persistence failure
    let health = no_proxy_client()
        .get(format!("http://127.0.0.1:{port}/health"))
        .send()
        .await
        .unwrap();
    assert_eq!(health.status().as_u16(), 200);
}

#[tokio::test]
async fn t2_f11_05_unwritable_error_shots_dir_still_closes_session() {
    let tmp = make_temp();
    let blocker = tmp.path().join("file_not_dir");
    std::fs::write(&blocker, "x").unwrap();

    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("123456".into()))])
        .start()
        .await;
    let scenario = SessionScenario {
        score_selector_mode: ScoreSelectorMode::Absent,
        label_text: None,
        ..Default::default()
    };
    let wd = WebDriverMockBuilder::new().default_scenario(scenario).start().await;

    let mut cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    cmd.env("ERROR_SHOTS_DIR", &blocker);
    let out = run_cli_with_timeout(cmd, Duration::from_secs(60)).await;
    assert!(!out.success);
    assert!(wd.all_sessions_closed());
}

// --- F12 Parity Negative Checks ---

#[test]
fn t2_f12_01_ci_workflow_has_zero_legacy_node_commands() {
    let wf = read_repo_file(".github/workflows/findeks.yml");
    for legacy in ["npm ", "npx ", "wdio", "node "] {
        assert!(!wf.contains(legacy), "CI workflow still mentions legacy '{legacy}'");
    }
}

#[test]
fn t2_f12_02_readme_has_no_broken_legacy_otp_curl_example() {
    let readme = read_repo_file("README.md");
    assert!(!readme.contains("{\"otp\":\"123456\"}"));
    assert!(!readme.contains("{ \"otp\": \"123456\" }"));
}

#[test]
fn t2_f12_03_env_example_uses_placeholders_only() {
    let env_ex = read_repo_file(".env.example");
    assert!(env_ex.contains("FINDEKS_TC=your_national_id_here"));
    assert!(env_ex.contains("FINDEKS_PASSWORD=your_password_here"));
    assert!(env_ex.contains("UPSTASH_URL=https://your-instance.upstash.io"));
}

#[test]
fn t2_f12_04_cargo_toml_has_no_node_or_aws_lc_dependencies() {
    let cargo = read_repo_file("Cargo.toml");
    assert!(!cargo.contains("webdriverio"));
    assert!(!cargo.contains("aws-lc"));
    assert!(!cargo.contains("rustls"));
}

#[test]
fn t2_f12_05_ci_workflow_enforces_locked_cargo_flags() {
    let wf = read_repo_file(".github/workflows/findeks.yml");
    assert!(wf.contains("cargo test --locked"));
    assert!(wf.contains("cargo run --release --locked -- serverless"));
}

// ============================================================================
// TIER 3: PAIRWISE CROSS-SUBSYSTEM INTERACTION MATRIX (16 TESTS)
// ============================================================================

#[tokio::test]
async fn t3_01_config_x_upstash_slash_trim_noperm_and_multi_poll() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .expected_token("tok_t3_01")
        .del_mode(UpstashDelMode::Noperm)
        .set_consumed_mode(UpstashSetMode::Ok)
        .with_get_replies(vec![
            UpstashGetReply::JsonResult(Some("consumed".into())),
            UpstashGetReply::JsonResult(Some("consumed".into())),
            UpstashGetReply::JsonResult(Some("Kod: 778899".into())),
        ])
        .start()
        .await;
    let wd = WebDriverMockBuilder::new().start().await;

    let mut cmd = serverless_cmd(
        &tmp,
        &format!("{}/", upstash.base_url),
        &wd.base_url,
        Some("serverless"),
    );
    cmd.env("UPSTASH_TOKEN", "tok_t3_01")
        .env("OTP_POLL_INTERVAL_MS", "100")
        .env("OTP_TIMEOUT_MS", "2500");
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(out.success, "T3-01 failed: {}", out.combined());

    let paths: Vec<String> = upstash.calls().into_iter().map(|c| c.path).collect();
    assert_eq!(paths[0], "/del/findeks_otp");
    assert_eq!(paths[1], "/set/findeks_otp/consumed");
    assert_eq!(paths.iter().filter(|p| *p == "/get/findeks_otp").count(), 3);
    assert_eq!(
        wd.session_telemetry(0).unwrap().typed_values.get("otpGirilen").map(String::as_str),
        Some("778899")
    );
}

#[tokio::test]
async fn t3_02_config_x_browser_non_headless_under_http_proxy() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("121314".into()))])
        .start()
        .await;
    let wd = WebDriverMockBuilder::new().start().await;

    let mut cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    cmd.env("HEADLESS", "false")
        .env("HTTP_PROXY", "http://127.0.0.1:9");
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(out.success, "T3-02 failed: {}", out.combined());

    let tel = wd.session_telemetry(0).unwrap();
    let args: Vec<&str> = tel.capabilities_received["alwaysMatch"]["goog:chromeOptions"]["args"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert!(!args.iter().any(|a| a.starts_with("--headless")));
    assert!(args.contains(&"--lang=tr-TR"));
}

#[tokio::test]
async fn t3_03_config_x_automation_tc_id_and_custom_selectors() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("232425".into()))])
        .start()
        .await;
    let scenario = SessionScenario {
        proceed_mode: ProceedButtonMode::CustomId("customProceed".into()),
        score_selector_mode: ScoreSelectorMode::Custom {
            id: "customScore".into(),
            class: String::new(),
            data_test: None,
        },
        score_text: Some("1795".into()),
        ..Default::default()
    };
    let wd = WebDriverMockBuilder::new().default_scenario(scenario).start().await;

    let mut cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    cmd.env_remove("FINDEKS_TC")
        .env("FINDEKS_TC_ID", "55544433322")
        .env("FINDEKS_PROCEED_SELECTORS", "button#customProceed")
        .env("FINDEKS_SCORE_SELECTORS", "xpath://div[@id='customScore']");
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(out.success, "T3-03 failed: {}", out.combined());
    assert!(out.combined().contains("1795"));
    assert_eq!(
        wd.session_telemetry(0).unwrap().typed_values.get("tckn").map(String::as_str),
        Some("55544433322")
    );
}

#[tokio::test]
async fn t3_04_upstash_x_automation_sms_triggered_callback_after_security_next() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .default_get_reply(UpstashGetReply::JsonResult(None))
        .start()
        .await;
    let upstash_clone = upstash.clone();
    let scenario = SessionScenario {
        on_sms_triggered: Some(Arc::new(move || {
            let u = upstash_clone.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(200)).await;
                u.push_get_reply(UpstashGetReply::JsonResult(Some("Sifreniz: 314159".into())));
            });
        })),
        ..Default::default()
    };
    let wd = WebDriverMockBuilder::new().default_scenario(scenario).start().await;

    let mut cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    cmd.env("OTP_POLL_INTERVAL_MS", "50");
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(out.success, "T3-04 failed: {}", out.combined());
    assert_eq!(
        wd.session_telemetry(0).unwrap().typed_values.get("otpGirilen").map(String::as_str),
        Some("314159")
    );
}

#[tokio::test]
async fn t3_05_browser_x_automation_hidden_primefaces_checkboxes_use_js_click_only() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("445566".into()))])
        .start()
        .await;
    let scenario = SessionScenario {
        require_agreements_js_click: true,
        ..Default::default()
    };
    let wd = WebDriverMockBuilder::new().default_scenario(scenario).start().await;

    let cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert!(out.success, "T3-05 failed: {}", out.combined());

    let tel = wd.session_telemetry(0).unwrap();
    assert!(!tel
        .native_clicked_elements
        .contains(&"sozlesmeOncesiBilgilendirmeFormuId".to_string()));
    assert!(!tel
        .native_clicked_elements
        .contains(&"hizmetSozlesmesiOnay_input".to_string()));
    assert!(tel
        .js_clicked_elements
        .contains(&"sozlesmeOncesiBilgilendirmeFormuId".to_string()));
    assert!(tel
        .js_clicked_elements
        .contains(&"hizmetSozlesmesiOnay_input".to_string()));
}

#[tokio::test]
async fn t3_06_automation_x_serverless_canvas_miss_diagnostics_and_cleanup() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("556677".into()))])
        .start()
        .await;
    let scenario = SessionScenario {
        score_selector_mode: ScoreSelectorMode::CanvasOnly,
        label_text: None,
        ..Default::default()
    };
    let wd = WebDriverMockBuilder::new().default_scenario(scenario).start().await;
    let shots_dir = tmp.path().join("nested/errorShots");

    let mut cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    cmd.env("ERROR_SHOTS_DIR", &shots_dir);
    let out = run_cli_with_timeout(cmd, Duration::from_secs(60)).await;
    assert!(!out.success);
    let combined = out.combined();
    assert!(
        combined.contains("Possible <canvas>-rendered credit score detected"),
        "Expected canvas diagnostic warning: {combined}"
    );
    assert!(
        combined.contains("canvas#creditScoreCanvas"),
        "Expected canvas#creditScoreCanvas in diagnostics: {combined}"
    );
    assert!(wd.all_sessions_closed());
    let pngs = find_png_files(&shots_dir);
    assert!(!pngs.is_empty());
    assert_valid_png(&pngs[0]);
}

#[tokio::test]
async fn t3_07_cli_x_config_x_serverless_ci_true_missing_upstash_token() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new().start().await;
    let wd = WebDriverMockBuilder::new().start().await;

    let mut cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, None);
    cmd.env("CI", "true").env_remove("UPSTASH_TOKEN");
    let out = run_cli_with_timeout(cmd, Duration::from_secs(10)).await;
    assert!(!out.success);
    assert_eq!(wd.session_count(), 0);
    assert_eq!(upstash.call_count(), 0);
}

#[tokio::test]
async fn t3_08_webhook_x_otphub_d11_pre_wait_sms_retained() {
    let tmp = make_temp();
    let scenario = SessionScenario {
        otp_field_delay: Duration::from_millis(500),
        ..Default::default()
    };
    let wd = WebDriverMockBuilder::new().default_scenario(scenario).start().await;
    let port = allocate_ephemeral_port();
    let results = tmp.path().join("data/results.json");
    let cmd = server_cmd(&tmp, &wd.base_url, port, "*/1 * * * * *", &results);
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    wd.wait_for_stage(0, DomStage::OtpEntryStep3, Duration::from_secs(20))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    no_proxy_client()
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "SMS: 654321"}))
        .send()
        .await
        .unwrap();

    let arr = wait_for_results_len(&results, 1, SERVER_RUN_TIMEOUT).await;
    assert_eq!(arr[0]["score"], "1650");
    assert_eq!(
        wd.session_telemetry(0).unwrap().typed_values.get("otpGirilen").map(String::as_str),
        Some("654321")
    );
}

#[tokio::test]
async fn t3_09_webhook_x_otphub_consume_once_status_isolated_from_waiter() {
    let tmp = make_temp();
    let wd = WebDriverMockBuilder::new().start().await;
    let port = allocate_ephemeral_port();
    let results = tmp.path().join("data/results.json");
    let cmd = server_cmd(&tmp, &wd.base_url, port, "*/1 * * * * *", &results);
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    wd.wait_for_stage(0, DomStage::OtpEntryStep3, Duration::from_secs(20))
        .await
        .unwrap();
    let client = no_proxy_client();
    client
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "654321"}))
        .send()
        .await
        .unwrap();

    let s1: Value = client
        .get(format!("http://127.0.0.1:{port}/api/otp-status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let s2: Value = client
        .get(format!("http://127.0.0.1:{port}/api/otp-status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(s1, json!({"ready": true, "otp": "654321"}));
    assert_eq!(s2, json!({"ready": false, "otp": null}));

    let arr = wait_for_results_len(&results, 1, SERVER_RUN_TIMEOUT).await;
    assert_eq!(arr[0]["score"], "1650");
}

#[tokio::test]
async fn t3_10_scheduler_x_otphub_multi_run_with_422_noise_and_fresh_otps() {
    let tmp = make_temp();
    let wd = WebDriverMockBuilder::new().start().await;
    let port = allocate_ephemeral_port();
    let results = tmp.path().join("data/results.json");
    let cmd = server_cmd(&tmp, &wd.base_url, port, "*/1 * * * * *", &results);
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    let client = no_proxy_client();
    wd.wait_for_stage(0, DomStage::OtpEntryStep3, Duration::from_secs(20))
        .await
        .unwrap();
    let r422 = client
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "No OTP here"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r422.status().as_u16(), 422);
    client
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "112233"}))
        .send()
        .await
        .unwrap();
    let _ = wait_for_results_len(&results, 1, SERVER_RUN_TIMEOUT).await;

    wd.wait_for_stage(1, DomStage::OtpEntryStep3, Duration::from_secs(20))
        .await
        .unwrap();
    client
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "445566"}))
        .send()
        .await
        .unwrap();
    let arr = wait_for_results_len(&results, 2, SERVER_RUN_TIMEOUT).await;
    assert_eq!(arr.len(), 2);
}

#[tokio::test]
async fn t3_11_scheduler_x_automation_overlap_guard_then_second_session() {
    let tmp = make_temp();
    let wd = WebDriverMockBuilder::new().start().await;
    let port = allocate_ephemeral_port();
    let results = tmp.path().join("data/results.json");
    let cmd = server_cmd(&tmp, &wd.base_url, port, "*/1 * * * * *", &results);
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    wd.wait_for_stage(0, DomStage::OtpEntryStep3, Duration::from_secs(20))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(2200)).await;
    assert_eq!(wd.max_concurrent_sessions(), 1);
    assert_eq!(wd.session_count(), 1);

    let client = no_proxy_client();
    client
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "112233"}))
        .send()
        .await
        .unwrap();
    let _ = wait_for_results_len(&results, 1, SERVER_RUN_TIMEOUT).await;

    wd.wait_for_stage(1, DomStage::LoginStep1, Duration::from_secs(20))
        .await
        .unwrap();
    assert_eq!(wd.max_concurrent_sessions(), 1);
}

#[tokio::test]
async fn t3_12_scheduler_x_persistence_failure_preserves_prior_record_and_writes_png() {
    let tmp = make_temp();
    let results = tmp.path().join("data/results.json");
    std::fs::create_dir_all(results.parent().unwrap()).unwrap();
    std::fs::write(
        &results,
        serde_json::to_string_pretty(&json!([
            {"timestamp": "2026-11-24T09:00:00Z", "score": "1550", "label": "İyi"}
        ]))
        .unwrap(),
    )
    .unwrap();

    let scenario = SessionScenario {
        score_selector_mode: ScoreSelectorMode::CanvasOnly,
        label_text: None,
        ..Default::default()
    };
    let wd = WebDriverMockBuilder::new().default_scenario(scenario).start().await;
    let port = allocate_ephemeral_port();
    let cmd = server_cmd(&tmp, &wd.base_url, port, "*/1 * * * * *", &results);
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    wd.wait_for_stage(0, DomStage::OtpEntryStep3, Duration::from_secs(20))
        .await
        .unwrap();
    no_proxy_client()
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "998877"}))
        .send()
        .await
        .unwrap();

    wd.wait_for_session_closed(0, SERVER_RUN_TIMEOUT).await.unwrap();
    let pngs = wait_for_png_in_dir(&tmp.path().join("data/screenshots"), Duration::from_secs(5)).await;
    assert_valid_png(&pngs[0]);

    let arr: Value = serde_json::from_str(&std::fs::read_to_string(&results).unwrap()).unwrap();
    assert_eq!(arr.as_array().unwrap().len(), 1);
    assert_eq!(arr[0]["score"], "1550");
}

#[tokio::test]
async fn t3_13_automation_x_persistence_success_with_absent_label() {
    let tmp = make_temp();
    let scenario = SessionScenario {
        score_text: Some("1780".into()),
        label_text: None,
        ..Default::default()
    };
    let wd = WebDriverMockBuilder::new().default_scenario(scenario).start().await;
    let port = allocate_ephemeral_port();
    let results = tmp.path().join("data/results.json");
    let cmd = server_cmd(&tmp, &wd.base_url, port, "*/1 * * * * *", &results);
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    wd.wait_for_stage(0, DomStage::OtpEntryStep3, Duration::from_secs(20))
        .await
        .unwrap();
    no_proxy_client()
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "665544"}))
        .send()
        .await
        .unwrap();

    let arr = wait_for_results_len(&results, 1, SERVER_RUN_TIMEOUT).await;
    assert_eq!(arr[0]["score"], "1780");
    assert!(arr[0]["label"].is_null());
    assert!(tmp.path().join("data/screenshots").is_dir());
}

#[tokio::test]
async fn t3_14_persistence_corrupt_recovery_x_scheduler_two_runs() {
    let tmp = make_temp();
    let results = tmp.path().join("data/results.json");
    std::fs::create_dir_all(results.parent().unwrap()).unwrap();
    std::fs::write(&results, "[{broken").unwrap();

    let wd = WebDriverMockBuilder::new()
        .with_scenarios(vec![
            SessionScenario {
                score_text: Some("1601".into()),
                ..Default::default()
            },
            SessionScenario {
                score_text: Some("1602".into()),
                ..Default::default()
            },
        ])
        .start()
        .await;
    let port = allocate_ephemeral_port();
    let cmd = server_cmd(&tmp, &wd.base_url, port, "*/1 * * * * *", &results);
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    let client = no_proxy_client();
    wd.wait_for_stage(0, DomStage::OtpEntryStep3, Duration::from_secs(20))
        .await
        .unwrap();
    client
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "111000"}))
        .send()
        .await
        .unwrap();
    let arr1 = wait_for_results_len(&results, 1, SERVER_RUN_TIMEOUT).await;
    assert_eq!(arr1[0]["score"], "1601");

    wd.wait_for_stage(1, DomStage::OtpEntryStep3, Duration::from_secs(20))
        .await
        .unwrap();
    client
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "222000"}))
        .send()
        .await
        .unwrap();
    let arr2 = wait_for_results_len(&results, 2, SERVER_RUN_TIMEOUT).await;
    assert_eq!(arr2[0]["score"], "1601");
    assert_eq!(arr2[1]["score"], "1602");
}

#[tokio::test]
async fn t3_15_config_error_shots_dir_x_local_server_relocates_png() {
    let tmp = make_temp();
    let results = tmp.path().join("data/results.json");
    let custom_shots = tmp.path().join("custom_server_shots");
    let scenario = SessionScenario {
        fail_at_step: Some(FailAtStep::SecurityNext),
        ..Default::default()
    };
    let wd = WebDriverMockBuilder::new().default_scenario(scenario).start().await;
    let port = allocate_ephemeral_port();
    let mut cmd = server_cmd(&tmp, &wd.base_url, port, "*/1 * * * * *", &results);
    cmd.env("ERROR_SHOTS_DIR", &custom_shots);
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    wd.wait_for_session_closed(0, SERVER_RUN_TIMEOUT).await.unwrap();
    let pngs = wait_for_png_in_dir(&custom_shots, Duration::from_secs(5)).await;
    assert_valid_png(&pngs[0]);
}

#[tokio::test]
async fn t3_16_ci_workflow_env_set_x_serverless_binary_succeeds() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("867530".into()))])
        .start()
        .await;
    let wd = WebDriverMockBuilder::new().start().await;

    let mut cmd = clean_command(tmp.path());
    cmd.arg("serverless")
        .env("WEBDRIVER_URL", &wd.base_url)
        .env("HEADLESS", "true")
        .env("FINDEKS_TC", "12345678901")
        .env("FINDEKS_PASSWORD", "ci_pass")
        .env("UPSTASH_URL", &upstash.base_url)
        .env("UPSTASH_TOKEN", "ci_tok")
        .env("FINDEKS_LOGIN_URL", "https://isube.findeks.com/ers/login.xhtml");
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert_eq!(out.exit_code, Some(0), "T3-16 failed: {}", out.combined());
}

// ============================================================================
// TIER 4: REAL-WORLD END-TO-END SUBPROCESS SCENARIOS (7 SCENARIOS)
// ============================================================================

#[tokio::test]
async fn t4_01_full_tuesday_ci_serverless_happy_path_with_noperm() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .expected_token("upstash_secret_token_abc")
        .del_mode(UpstashDelMode::Noperm)
        .set_consumed_mode(UpstashSetMode::Ok)
        .with_get_replies(vec![
            UpstashGetReply::JsonResult(None),
            UpstashGetReply::JsonResult(None),
            UpstashGetReply::JsonResult(Some(
                "Findeks tek kullanımlık şifreniz: 839201. Kimseyle paylaşmayınız. B001".into(),
            )),
        ])
        .start()
        .await;
    let scenario = SessionScenario {
        score_text: Some("1690".into()),
        label_text: Some("Çok İyi".into()),
        ..Default::default()
    };
    let wd = WebDriverMockBuilder::new().default_scenario(scenario).start().await;

    let mut cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    cmd.env("CI", "true").env("HEADLESS", "true");
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert_eq!(out.exit_code, Some(0), "T4-01 failed: {}", out.combined());
    assert!(out.combined().contains("1690"));
    assert!(out.combined().contains("Çok İyi"));
    assert!(upstash
        .calls()
        .iter()
        .any(|c| c.path == "/set/findeks_otp/consumed"));
    assert!(wd.all_sessions_closed());
    let tel = wd.session_telemetry(0).expect("session 0");
    assert_eq!(tel.typed_values.get("tckn").map(String::as_str), Some("12345678901"));
    assert_eq!(
        tel.typed_values.get("fake_password").map(String::as_str),
        Some("test_secret_pass_99")
    );
    assert_eq!(tel.typed_values.get("otpGirilen").map(String::as_str), Some("839201"));
    assert!(find_png_files(&tmp.path().join("errorShots")).is_empty());
}

#[tokio::test]
async fn t4_02_tuesday_ci_serverless_canvas_failure_captures_artifact_without_pii() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("102938".into()))])
        .start()
        .await;
    let scenario = SessionScenario {
        score_selector_mode: ScoreSelectorMode::CanvasOnly,
        label_text: None,
        ..Default::default()
    };
    let wd = WebDriverMockBuilder::new().default_scenario(scenario).start().await;
    let shots_dir = tmp.path().join("errorShots");

    let mut cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    cmd.env("ERROR_SHOTS_DIR", &shots_dir);
    let out = run_cli_with_timeout(cmd, Duration::from_secs(60)).await;
    assert!(!out.success);
    let combined = out.combined();
    assert!(
        combined.contains("Possible <canvas>-rendered credit score detected"),
        "Expected canvas diagnostic warning: {combined}"
    );
    assert!(
        combined.contains("canvas#creditScoreCanvas"),
        "Expected canvas#creditScoreCanvas in diagnostics: {combined}"
    );
    assert!(!combined.contains("12345678901"));
    assert!(!combined.contains("test_secret_pass_99"));
    assert!(!combined.contains("upstash_secret_token_abc"));
    assert!(wd.all_sessions_closed());
    let pngs = find_png_files(&shots_dir);
    assert!(!pngs.is_empty());
    assert_valid_png(&pngs[0]);
}

#[tokio::test]
async fn t4_03_local_server_weekly_multi_run_lifecycle_ephemeral_port() {
    let tmp = make_temp();
    let wd = WebDriverMockBuilder::new()
        .with_scenarios(vec![
            SessionScenario {
                score_text: Some("1690".into()),
                ..Default::default()
            },
            SessionScenario {
                score_text: Some("1710".into()),
                ..Default::default()
            },
        ])
        .start()
        .await;
    let results = tmp.path().join("data/results.json");
    let cmd = server_cmd(&tmp, &wd.base_url, 0, "*/2 * * * * *", &results);
    let mut guard = ChildGuard::spawn(cmd);

    let port = guard
        .discover_bound_port(Duration::from_secs(10))
        .await
        .expect("discover bound port");
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();
    let client = no_proxy_client();

    // Run 1
    wd.wait_for_stage(0, DomStage::OtpEntryStep3, Duration::from_secs(20))
        .await
        .unwrap();
    client
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "Şifre: 102938"}))
        .send()
        .await
        .unwrap();
    let st1: Value = client
        .get(format!("http://127.0.0.1:{port}/api/otp-status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st1, json!({"ready": true, "otp": "102938"}));
    let st2: Value = client
        .get(format!("http://127.0.0.1:{port}/api/otp-status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st2, json!({"ready": false, "otp": null}));
    let _ = wait_for_results_len(&results, 1, SERVER_RUN_TIMEOUT).await;

    // Run 2
    wd.wait_for_stage(1, DomStage::OtpEntryStep3, Duration::from_secs(20))
        .await
        .unwrap();
    client
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "Şifre: 564738"}))
        .send()
        .await
        .unwrap();
    let arr = wait_for_results_len(&results, 2, SERVER_RUN_TIMEOUT).await;
    guard.kill_and_wait();

    assert_eq!(arr[0]["score"], "1690");
    assert_eq!(arr[1]["score"], "1710");
    let tel0 = wd.session_telemetry(0).expect("session 0");
    assert_eq!(tel0.typed_values.get("tckn").map(String::as_str), Some("12345678901"));
    assert_eq!(
        tel0.typed_values.get("fake_password").map(String::as_str),
        Some("test_secret_pass_99")
    );
    assert_eq!(tel0.typed_values.get("otpGirilen").map(String::as_str), Some("102938"));
    let tel1 = wd.session_telemetry(1).expect("session 1");
    assert_eq!(tel1.typed_values.get("tckn").map(String::as_str), Some("12345678901"));
    assert_eq!(
        tel1.typed_values.get("fake_password").map(String::as_str),
        Some("test_secret_pass_99")
    );
    assert_eq!(tel1.typed_values.get("otpGirilen").map(String::as_str), Some("564738"));
    assert!(tmp.path().join("data/screenshots").is_dir());
}

#[tokio::test]
async fn t4_04_local_server_fast_carrier_sms_race_d11_regression() {
    let tmp = make_temp();
    let scenario = SessionScenario {
        otp_field_delay: Duration::from_millis(600),
        ..Default::default()
    };
    let wd = WebDriverMockBuilder::new().default_scenario(scenario).start().await;
    let port = allocate_ephemeral_port();
    let results = tmp.path().join("data/results.json");
    let cmd = server_cmd(&tmp, &wd.base_url, port, "*/1 * * * * *", &results);
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    // Wait for securityNextButton click (OtpEntryStep3 entered while otpGirilen stays hidden 600ms)
    wd.wait_for_stage(0, DomStage::OtpEntryStep3, Duration::from_secs(20))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    no_proxy_client()
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "Hızlı SMS: 998877"}))
        .send()
        .await
        .unwrap();

    let arr = wait_for_results_len(&results, 1, SERVER_RUN_TIMEOUT).await;
    assert_eq!(arr[0]["score"], "1650");
    assert_eq!(
        wd.session_telemetry(0).unwrap().typed_values.get("otpGirilen").map(String::as_str),
        Some("998877")
    );
}

#[tokio::test]
async fn t4_05_local_server_timeout_resilience_followed_by_healthy_run() {
    let tmp = make_temp();
    let results = tmp.path().join("data/results.json");
    std::fs::create_dir_all(results.parent().unwrap()).unwrap();
    std::fs::write(
        &results,
        serde_json::to_string_pretty(&json!([
            {"timestamp": "2026-11-24T09:00:00Z", "score": "1580", "label": "İyi"}
        ]))
        .unwrap(),
    )
    .unwrap();

    let wd = WebDriverMockBuilder::new()
        .with_scenarios(vec![
            SessionScenario::default(),
            SessionScenario {
                score_text: Some("1725".into()),
                ..Default::default()
            },
        ])
        .start()
        .await;
    let port = allocate_ephemeral_port();
    let mut cmd = server_cmd(&tmp, &wd.base_url, port, "*/2 * * * * *", &results);
    cmd.env("OTP_TIMEOUT_MS", "600");
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    let client = no_proxy_client();
    // Run 1: send 422 noise so Run 1 times out
    wd.wait_for_stage(0, DomStage::OtpEntryStep3, Duration::from_secs(20))
        .await
        .unwrap();
    let bad = client
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "Kampanya mesajı"}))
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status().as_u16(), 422);

    wd.wait_for_session_closed(0, SERVER_RUN_TIMEOUT).await.unwrap();
    let pngs = wait_for_png_in_dir(&tmp.path().join("data/screenshots"), Duration::from_secs(5)).await;
    assert_valid_png(&pngs[0]);

    // Historical record untouched
    let mid: Value = serde_json::from_str(&std::fs::read_to_string(&results).unwrap()).unwrap();
    assert_eq!(mid.as_array().unwrap().len(), 1);

    // Run 2: send valid OTP
    wd.wait_for_stage(1, DomStage::OtpEntryStep3, Duration::from_secs(20))
        .await
        .unwrap();
    client
        .post(format!("http://127.0.0.1:{port}/api/webhook/otp"))
        .json(&json!({"message": "Kodunuz: 443322"}))
        .send()
        .await
        .unwrap();

    let final_arr = wait_for_results_len(&results, 2, SERVER_RUN_TIMEOUT).await;
    assert_eq!(final_arr[0]["score"], "1580");
    assert_eq!(final_arr[1]["score"], "1725");
    let tel0 = wd.session_telemetry(0).expect("session 0");
    assert_eq!(tel0.typed_values.get("tckn").map(String::as_str), Some("12345678901"));
    assert_eq!(
        tel0.typed_values.get("fake_password").map(String::as_str),
        Some("test_secret_pass_99")
    );
    assert!(!tel0.typed_values.contains_key("otpGirilen"));
    let tel1 = wd.session_telemetry(1).expect("session 1");
    assert_eq!(tel1.typed_values.get("tckn").map(String::as_str), Some("12345678901"));
    assert_eq!(
        tel1.typed_values.get("fake_password").map(String::as_str),
        Some("test_secret_pass_99")
    );
    assert_eq!(tel1.typed_values.get("otpGirilen").map(String::as_str), Some("443322"));
}

#[tokio::test]
async fn t4_06_custom_selector_override_recovery_for_tuesday_dom_shift() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("654123".into()))])
        .start()
        .await;
    let scenario = SessionScenario {
        proceed_mode: ProceedButtonMode::CustomId("tuesdayNewProceed".into()),
        score_selector_mode: ScoreSelectorMode::Custom {
            id: String::new(),
            class: String::new(),
            data_test: Some("new-score".into()),
        },
        score_text: Some("1815".into()),
        label_text: Some("Çok İyi".into()),
        label_data_test: Some("new-rating".into()),
        ..Default::default()
    };
    let wd = WebDriverMockBuilder::new().default_scenario(scenario).start().await;

    let mut cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    cmd.env("FINDEKS_PROCEED_SELECTORS", "button#tuesdayNewProceed")
        .env("FINDEKS_SCORE_SELECTORS", "[data-test='new-score']")
        .env("FINDEKS_SCORE_LABEL_SELECTORS", "[data-test='new-rating']");
    let out = run_cli_with_timeout(cmd, CLI_TIMEOUT).await;
    assert_eq!(out.exit_code, Some(0), "T4-06 failed: {}", out.combined());
    assert!(out.combined().contains("1815"));
    let tel = wd.session_telemetry(0).expect("session 0");
    assert_eq!(tel.typed_values.get("tckn").map(String::as_str), Some("12345678901"));
    assert_eq!(
        tel.typed_values.get("fake_password").map(String::as_str),
        Some("test_secret_pass_99")
    );
    assert_eq!(tel.typed_values.get("otpGirilen").map(String::as_str), Some("654123"));
}

#[tokio::test]
async fn t4_07_windows_proxy_isolation_and_clean_config_gate() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("789456".into()))])
        .start()
        .await;
    let wd = WebDriverMockBuilder::new().start().await;

    // Part A: Succeeds despite dead HTTP_PROXY / HTTPS_PROXY
    let mut cmd_ok = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    cmd_ok
        .env("HTTP_PROXY", "http://127.0.0.1:9")
        .env("HTTPS_PROXY", "http://127.0.0.1:9");
    let out_ok = run_cli_with_timeout(cmd_ok, CLI_TIMEOUT).await;
    assert_eq!(out_ok.exit_code, Some(0), "T4-07 Part A failed: {}", out_ok.combined());

    // Part B: Missing FINDEKS_PASSWORD exits non-zero with 0 calls to mocks
    let upstash_b = UpstashMockBuilder::new().start().await;
    let wd_b = WebDriverMockBuilder::new().start().await;
    let mut cmd_bad = serverless_cmd(&tmp, &upstash_b.base_url, &wd_b.base_url, Some("serverless"));
    cmd_bad.env_remove("FINDEKS_PASSWORD");
    let out_bad = run_cli_with_timeout(cmd_bad, Duration::from_secs(10)).await;
    assert!(!out_bad.success);
    assert_eq!(upstash_b.call_count(), 0);
    assert_eq!(wd_b.session_count(), 0);
}

// ============================================================================
// TIER 5: ADVERSARIAL HARDENING REGRESSION E2E TESTS
// ============================================================================

#[tokio::test]
async fn t5_01_proceed_selectors_env_example_xpath_and_quoted_commas() {
    // Case A: .env.example:44 verbatim with XPath contains(normalize-space(.), 'Devam')
    let tmp_a = make_temp();
    let upstash_a = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("123456".into()))])
        .start()
        .await;
    let wd_a = WebDriverMockBuilder::new()
        .default_scenario(SessionScenario {
            proceed_mode: ProceedButtonMode::XPathDevam,
            score_text: Some("1740".into()),
            ..Default::default()
        })
        .start()
        .await;

    let mut cmd_a = serverless_cmd(&tmp_a, &upstash_a.base_url, &wd_a.base_url, Some("serverless"));
    cmd_a.env(
        "FINDEKS_PROCEED_SELECTORS",
        r#"button#devamBtn2,xpath://button[contains(normalize-space(.), 'Devam')],button[id*="odemeButton"]"#,
    );
    let out_a = run_cli_with_timeout(cmd_a, CLI_TIMEOUT).await;
    assert_eq!(
        out_a.exit_code,
        Some(0),
        "T5-01 Case A failed: {}",
        out_a.combined()
    );
    assert!(out_a.combined().contains("1740"));

    // Case B: Quoted commas inside CSS & XPath selectors
    let tmp_b = make_temp();
    let upstash_b = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("654321".into()))])
        .start()
        .await;
    let wd_b = WebDriverMockBuilder::new()
        .default_scenario(SessionScenario {
            proceed_mode: ProceedButtonMode::CustomText {
                id: "commaProceed".into(),
                text: "a,b".into(),
            },
            score_text: Some("1785".into()),
            ..Default::default()
        })
        .start()
        .await;

    let mut cmd_b = serverless_cmd(&tmp_b, &upstash_b.base_url, &wd_b.base_url, Some("serverless"));
    cmd_b.env(
        "FINDEKS_PROCEED_SELECTORS",
        r#"a[title="a,b"],xpath://button[contains(., 'a,b')]"#,
    );
    let out_b = run_cli_with_timeout(cmd_b, CLI_TIMEOUT).await;
    assert_eq!(
        out_b.exit_code,
        Some(0),
        "T5-01 Case B failed: {}",
        out_b.combined()
    );
    assert!(out_b.combined().contains("1785"));
    let tel_b = wd_b.session_telemetry(0).expect("session 0");
    assert!(tel_b
        .query_history
        .iter()
        .any(|(using, val)| using == "css selector" && val == r#"a[title="a,b"]"#));
    assert!(tel_b
        .query_history
        .iter()
        .any(|(using, val)| using == "xpath" && val == "//button[contains(., 'a,b')]"));
}

#[tokio::test]
async fn t5_02_uppercase_http_scheme_accepted_and_invalid_ports_rejected_pre_network() {
    // Part A: Uppercase HTTP:// / HTTPS:// scheme accepted
    let tmp_ok = make_temp();
    let upstash_ok = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("112233".into()))])
        .start()
        .await;
    let wd_ok = WebDriverMockBuilder::new().start().await;

    let upper_upstash = upstash_ok.base_url.replacen("http://", "HTTP://", 1);
    let upper_wd = wd_ok.base_url.replacen("http://", "Http://", 1);
    let mut cmd_ok = serverless_cmd(&tmp_ok, &upper_upstash, &upper_wd, Some("serverless"));
    cmd_ok.env("FINDEKS_LOGIN_URL", "HTTPS://isube.findeks.com/ers/login.xhtml");
    let out_ok = run_cli_with_timeout(cmd_ok, CLI_TIMEOUT).await;
    assert_eq!(
        out_ok.exit_code,
        Some(0),
        "T5-02 Part A failed: {}",
        out_ok.combined()
    );

    // Part B: Invalid ports rejected pre-network (0 calls to mocks)
    for bad_url in [
        "http://127.0.0.1:notaport",
        "http://127.0.0.1:70000",
        "http://127.0.0.1:0",
    ] {
        let tmp_bad = make_temp();
        let upstash_bad = UpstashMockBuilder::new().start().await;
        let wd_bad = WebDriverMockBuilder::new().start().await;
        let mut cmd_bad = serverless_cmd(
            &tmp_bad,
            &upstash_bad.base_url,
            &wd_bad.base_url,
            Some("serverless"),
        );
        cmd_bad.env("FINDEKS_LOGIN_URL", bad_url);
        let out_bad = run_cli_with_timeout(cmd_bad, Duration::from_secs(10)).await;
        assert!(!out_bad.success, "expected failure for {bad_url}");
        assert_eq!(upstash_bad.call_count(), 0);
        assert_eq!(wd_bad.session_count(), 0);
    }
}

#[tokio::test]
async fn t5_03_stalled_upstash_get_aborts_promptly_without_zero_seconds_message() {
    let tmp = make_temp();
    let upstash = UpstashMockBuilder::new()
        .default_get_reply(UpstashGetReply::DelayedJsonResult {
            delay: Duration::from_secs(12),
            result: None,
        })
        .start()
        .await;
    let wd = WebDriverMockBuilder::new().start().await;

    let mut cmd = serverless_cmd(&tmp, &upstash.base_url, &wd.base_url, Some("serverless"));
    cmd.env("OTP_TIMEOUT_MS", "400")
        .env("OTP_POLL_INTERVAL_MS", "25");
    let start = std::time::Instant::now();
    let out = run_cli_with_timeout(cmd, Duration::from_secs(10)).await;
    let finished_at = std::time::Instant::now();
    let elapsed = finished_at.duration_since(start);

    assert!(!out.success);
    // Production step delays before Step 7 total ~5.5s; a 12s stalled Upstash reply
    // would exceed the 10s CLI timeout if wait_for_otp did not clamp per-request timeout.
    assert!(
        elapsed < Duration::from_secs(9),
        "stalled Upstash get should abort before 12s server delay, took {elapsed:?}"
    );
    let get_call = upstash
        .calls()
        .into_iter()
        .find(|c| c.path == "/get/findeks_otp")
        .expect("expected /get/findeks_otp call");
    let wait_phase_elapsed = finished_at.duration_since(get_call.timestamp);
    assert!(
        wait_phase_elapsed < Duration::from_millis(1_500),
        "wait_for_otp phase took too long ({wait_phase_elapsed:?}) for 400ms timeout"
    );
    let combined = out.combined();
    assert!(
        combined.contains("400ms"),
        "expected '400ms' in timeout output: {combined}"
    );
    assert!(
        !combined.contains("within 0 seconds"),
        "must not print 'within 0 seconds': {combined}"
    );
    assert!(wd.all_sessions_closed());
}

#[tokio::test]
async fn t5_04_local_server_subsecond_otp_timeout_formats_ms_not_zero_seconds() {
    let tmp = make_temp();
    let wd = WebDriverMockBuilder::new().start().await;
    let port = allocate_ephemeral_port();
    let results = tmp.path().join("data/results.json");
    let mut cmd = server_cmd(&tmp, &wd.base_url, port, "*/1 * * * * *", &results);
    cmd.env("OTP_TIMEOUT_MS", "600");
    let mut guard = ChildGuard::spawn(cmd);
    guard.wait_for_health(port, Duration::from_secs(10)).await.unwrap();

    wd.wait_for_session_closed(0, SERVER_RUN_TIMEOUT)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let logs = guard.combined_logs();
    guard.kill_and_wait();

    assert!(
        logs.contains("600ms"),
        "expected '600ms' in Local Server timeout logs: {logs}"
    );
    assert!(
        !logs.contains("within 0 seconds"),
        "Local Server must not print 'within 0 seconds': {logs}"
    );
}

#[tokio::test]
async fn t5_05_rust_log_off_suppresses_info_and_debug_emits_debug() {
    // Part A: RUST_LOG=off suppresses INFO logs
    let tmp_off = make_temp();
    let upstash_off = UpstashMockBuilder::new()
        .with_get_replies(vec![UpstashGetReply::JsonResult(Some("123456".into()))])
        .start()
        .await;
    let wd_off = WebDriverMockBuilder::new().start().await;

    let mut cmd_off = serverless_cmd(&tmp_off, &upstash_off.base_url, &wd_off.base_url, Some("serverless"));
    cmd_off.env("RUST_LOG", "off");
    let out_off = run_cli_with_timeout(cmd_off, CLI_TIMEOUT).await;
    assert_eq!(out_off.exit_code, Some(0));
    assert!(
        !out_off.stdout.contains(" INFO ") && !out_off.stdout.contains(" DEBUG "),
        "RUST_LOG=off must suppress INFO/DEBUG logs, got stdout: {}",
        out_off.stdout
    );

    // Part B: RUST_LOG=debug enables DEBUG logs (Upstash null poll logs DEBUG)
    let tmp_dbg = make_temp();
    let upstash_dbg = UpstashMockBuilder::new()
        .with_get_replies(vec![
            UpstashGetReply::JsonResult(None),
            UpstashGetReply::JsonResult(Some("654321".into())),
        ])
        .start()
        .await;
    let wd_dbg = WebDriverMockBuilder::new().start().await;

    let mut cmd_dbg = serverless_cmd(&tmp_dbg, &upstash_dbg.base_url, &wd_dbg.base_url, Some("serverless"));
    cmd_dbg.env("RUST_LOG", "debug");
    let out_dbg = run_cli_with_timeout(cmd_dbg, CLI_TIMEOUT).await;
    assert_eq!(out_dbg.exit_code, Some(0));
    assert!(
        out_dbg.stdout.contains("DEBUG")
            && out_dbg.stdout.contains("Key 'findeks_otp' is null; continuing poll."),
        "RUST_LOG=debug must emit DEBUG logs, got stdout: {}",
        out_dbg.stdout
    );
}
