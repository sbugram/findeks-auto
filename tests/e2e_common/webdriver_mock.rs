use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

pub const EID_KEY: &str = "element-6066-11e4-a52e-4f735466cecf";
pub const VALID_1X1_PNG_BASE64: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DomStage {
    SessionCreated,
    LoginStep1,
    SecurityConfirmStep2,
    OtpEntryStep3,
    DashboardStep4,
    KrediNotuInfoStep5,
    AgreementsStep6,
    ResultStep7,
}

#[derive(Debug, Clone)]
pub enum ScoreSelectorMode {
    DefaultClass,
    FallbackSixthSpan,
    Custom {
        id: String,
        class: String,
        data_test: Option<String>,
    },
    Absent,
    CanvasOnly,
}

#[derive(Debug, Clone)]
pub enum DevamButtonMode {
    ById,
    XPathOnly,
}

#[derive(Debug, Clone)]
pub enum ProceedButtonMode {
    DevamBtn2,
    XPathDevam,
    OdemeButton,
    XPathOdeme,
    CustomId(String),
    CustomText { id: String, text: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailAtStep {
    SecurityNext,
    OtpField,
    Agreement2,
}

pub type SmsHook = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone)]
pub struct SessionScenario {
    pub score_text: Option<String>,
    pub score_selector_mode: ScoreSelectorMode,
    pub label_text: Option<String>,
    pub label_data_test: Option<String>,
    pub devam_mode: DevamButtonMode,
    pub proceed_mode: ProceedButtonMode,
    pub require_agreements_js_click: bool,
    pub otp_field_delay: Duration,
    pub otp_field_missing_polls: usize,
    pub score_missing_polls: usize,
    pub fail_session_create: bool,
    pub fail_at_url: bool,
    pub fail_screenshot: bool,
    pub fail_at_step: Option<FailAtStep>,
    pub on_sms_triggered: Option<SmsHook>,
}

impl Default for SessionScenario {
    fn default() -> Self {
        Self {
            score_text: Some("1650".to_string()),
            score_selector_mode: ScoreSelectorMode::DefaultClass,
            label_text: Some("Çok İyi".to_string()),
            label_data_test: None,
            devam_mode: DevamButtonMode::ById,
            proceed_mode: ProceedButtonMode::DevamBtn2,
            require_agreements_js_click: true,
            otp_field_delay: Duration::ZERO,
            otp_field_missing_polls: 0,
            score_missing_polls: 0,
            fail_session_create: false,
            fail_at_url: false,
            fail_screenshot: false,
            fail_at_step: None,
            on_sms_triggered: None,
        }
    }
}

#[derive(Debug, Clone)]
struct DomElement {
    eid: String,
    tag: String,
    id: Option<String>,
    classes: Vec<String>,
    text: String,
    displayed: bool,
    enabled: bool,
    selected: bool,
    attributes: HashMap<String, String>,
    width: f64,
    height: f64,
}

#[derive(Debug, Clone)]
pub struct SessionTelemetry {
    pub session_id: String,
    pub created_at: Instant,
    pub capabilities_received: Value,
    pub navigated_urls: Vec<String>,
    pub typed_values: HashMap<String, String>,
    pub native_clicked_elements: Vec<String>,
    pub js_clicked_elements: Vec<String>,
    pub cdp_commands: Vec<(String, Value)>,
    pub stealth_executed: bool,
    pub stage_history: Vec<DomStage>,
    pub current_stage: DomStage,
    pub closed: bool,
    pub screenshot_requested: bool,
    pub query_history: Vec<(String, String)>,
}

struct LiveSession {
    scenario: SessionScenario,
    telemetry: SessionTelemetry,
    current_url: String,
    current_title: String,
    security_clicked_at: Option<Instant>,
    otp_poll_count: usize,
    score_poll_count: usize,
    cb1_checked: bool,
    cb2_checked: bool,
}

#[derive(Debug, Clone)]
pub struct UnhandledRequest {
    pub method: String,
    pub path: String,
}

struct MockState {
    default_scenario: SessionScenario,
    scenario_queue: VecDeque<SessionScenario>,
    sessions: HashMap<String, LiveSession>,
    session_order: Vec<String>,
    next_session_seq: usize,
    active_sessions: usize,
    max_concurrent_sessions: usize,
    unhandled_requests: Vec<UnhandledRequest>,
    stage_notify: Arc<Notify>,
}

#[derive(Clone)]
pub struct WebDriverMockHandle {
    state: Arc<Mutex<MockState>>,
    pub base_url: String,
    _server_task: Arc<AbortOnDrop>,
}

struct AbortOnDrop(JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub struct WebDriverMockBuilder {
    default_scenario: SessionScenario,
    scenario_queue: VecDeque<SessionScenario>,
}

impl Default for WebDriverMockBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl WebDriverMockBuilder {
    pub fn new() -> Self {
        Self {
            default_scenario: SessionScenario::default(),
            scenario_queue: VecDeque::new(),
        }
    }

    pub fn default_scenario(mut self, scenario: SessionScenario) -> Self {
        self.default_scenario = scenario;
        self
    }

    pub fn with_scenarios(mut self, scenarios: Vec<SessionScenario>) -> Self {
        self.scenario_queue = VecDeque::from(scenarios);
        self
    }

    pub async fn start(self) -> WebDriverMockHandle {
        let state = Arc::new(Mutex::new(MockState {
            default_scenario: self.default_scenario,
            scenario_queue: self.scenario_queue,
            sessions: HashMap::new(),
            session_order: Vec::new(),
            next_session_seq: 0,
            active_sessions: 0,
            max_concurrent_sessions: 0,
            unhandled_requests: Vec::new(),
            stage_notify: Arc::new(Notify::new()),
        }));

        let app = Router::new()
            .route("/status", get(handle_status))
            .route("/session", post(handle_new_session))
            .route("/session/{id}", delete(handle_delete_session))
            .route(
                "/session/{id}/timeouts",
                post(handle_post_timeouts).get(handle_get_timeouts),
            )
            .route("/session/{id}/goog/cdp/execute", post(handle_cdp_execute))
            .route(
                "/session/{id}/chromium/send_command_and_get_result",
                post(handle_cdp_execute),
            )
            .route(
                "/session/{id}/url",
                post(handle_post_url).get(handle_get_url),
            )
            .route("/session/{id}/title", get(handle_get_title))
            .route("/session/{id}/source", get(handle_get_source))
            .route("/session/{id}/element", post(handle_find_element))
            .route("/session/{id}/elements", post(handle_find_elements))
            .route(
                "/session/{id}/element/{eid}/displayed",
                get(handle_elem_displayed),
            )
            .route(
                "/session/{id}/element/{eid}/enabled",
                get(handle_elem_enabled),
            )
            .route(
                "/session/{id}/element/{eid}/selected",
                get(handle_elem_selected),
            )
            .route("/session/{id}/element/{eid}/text", get(handle_elem_text))
            .route("/session/{id}/element/{eid}/name", get(handle_elem_name))
            .route("/session/{id}/element/{eid}/rect", get(handle_elem_rect))
            .route(
                "/session/{id}/element/{eid}/attribute/{name}",
                get(handle_elem_attr),
            )
            .route(
                "/session/{id}/element/{eid}/property/{name}",
                get(handle_elem_prop),
            )
            .route("/session/{id}/element/{eid}/clear", post(handle_elem_clear))
            .route("/session/{id}/element/{eid}/value", post(handle_elem_value))
            .route("/session/{id}/element/{eid}/click", post(handle_elem_click))
            .route("/session/{id}/execute/sync", post(handle_execute_sync))
            .route("/session/{id}/screenshot", get(handle_screenshot))
            .fallback(handle_fallback)
            .with_state(Arc::clone(&state));

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind webdriver mock");
        let addr: SocketAddr = listener.local_addr().expect("webdriver local addr");
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        WebDriverMockHandle {
            state,
            base_url: format!("http://127.0.0.1:{}", addr.port()),
            _server_task: Arc::new(AbortOnDrop(task)),
        }
    }
}

impl WebDriverMockHandle {
    pub fn session_count(&self) -> usize {
        self.state.lock().unwrap().session_order.len()
    }

    pub fn active_sessions(&self) -> usize {
        self.state.lock().unwrap().active_sessions
    }

    pub fn max_concurrent_sessions(&self) -> usize {
        self.state.lock().unwrap().max_concurrent_sessions
    }

    pub fn all_sessions_closed(&self) -> bool {
        let guard = self.state.lock().unwrap();
        !guard.session_order.is_empty() && guard.sessions.values().all(|s| s.telemetry.closed)
    }

    pub fn session_telemetry(&self, index: usize) -> Option<SessionTelemetry> {
        let guard = self.state.lock().unwrap();
        let sid = guard.session_order.get(index)?;
        guard.sessions.get(sid).map(|s| s.telemetry.clone())
    }

    pub fn all_telemetries(&self) -> Vec<SessionTelemetry> {
        let guard = self.state.lock().unwrap();
        guard
            .session_order
            .iter()
            .filter_map(|sid| guard.sessions.get(sid).map(|s| s.telemetry.clone()))
            .collect()
    }

    pub fn unhandled_requests(&self) -> Vec<UnhandledRequest> {
        self.state.lock().unwrap().unhandled_requests.clone()
    }

    pub async fn wait_for_stage(
        &self,
        session_idx: usize,
        target: DomStage,
        timeout: Duration,
    ) -> Result<(), String> {
        let notify = { self.state.lock().unwrap().stage_notify.clone() };
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            {
                let guard = self.state.lock().unwrap();
                if let Some(sid) = guard.session_order.get(session_idx) {
                    if let Some(sess) = guard.sessions.get(sid) {
                        if sess.telemetry.current_stage >= target {
                            return Ok(());
                        }
                    }
                }
            }
            let now = tokio::time::Instant::now();
            if now >= deadline {
                return Err(format!(
                    "Timed out waiting for session[{session_idx}] stage {target:?}"
                ));
            }
            let _ = tokio::time::timeout(deadline - now, notify.notified()).await;
        }
    }

    pub async fn wait_for_session_closed(
        &self,
        session_idx: usize,
        timeout: Duration,
    ) -> Result<(), String> {
        let notify = { self.state.lock().unwrap().stage_notify.clone() };
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            {
                let guard = self.state.lock().unwrap();
                if let Some(sid) = guard.session_order.get(session_idx) {
                    if let Some(sess) = guard.sessions.get(sid) {
                        if sess.telemetry.closed {
                            return Ok(());
                        }
                    }
                }
            }
            let now = tokio::time::Instant::now();
            if now >= deadline {
                return Err(format!(
                    "Timed out waiting for session[{session_idx}] to close"
                ));
            }
            let _ = tokio::time::timeout(deadline - now, notify.notified()).await;
        }
    }
}

fn w3c_error(status: StatusCode, error: &str, message: &str) -> Response {
    (
        status,
        Json(json!({
            "value": {
                "error": error,
                "message": message,
                "stacktrace": ""
            }
        })),
    )
        .into_response()
}

fn current_elements(session: &mut LiveSession) -> Vec<DomElement> {
    let stage = session.telemetry.current_stage;
    match stage {
        DomStage::SessionCreated => vec![],
        DomStage::LoginStep1 => vec![
            DomElement {
                eid: "tckn".into(),
                tag: "input".into(),
                id: Some("tckn".into()),
                classes: vec![],
                text: String::new(),
                displayed: true,
                enabled: true,
                selected: false,
                attributes: HashMap::from([("id".into(), "tckn".into()), ("type".into(), "text".into())]),
                width: 240.0,
                height: 36.0,
            },
            DomElement {
                eid: "fake_password".into(),
                tag: "input".into(),
                id: Some("fake_password".into()),
                classes: vec![],
                text: String::new(),
                displayed: true,
                enabled: true,
                selected: false,
                attributes: HashMap::from([
                    ("id".into(), "fake_password".into()),
                    ("type".into(), "password".into()),
                ]),
                width: 240.0,
                height: 36.0,
            },
            DomElement {
                eid: "normalGirisBtn".into(),
                tag: "button".into(),
                id: Some("normalGirisBtn".into()),
                classes: vec!["btn-primary".into()],
                text: "Giriş Yap".into(),
                displayed: true,
                enabled: true,
                selected: false,
                attributes: HashMap::from([("id".into(), "normalGirisBtn".into())]),
                width: 140.0,
                height: 40.0,
            },
        ],
        DomStage::SecurityConfirmStep2 => {
            if session.scenario.fail_at_step == Some(FailAtStep::SecurityNext) {
                vec![]
            } else {
                vec![DomElement {
                    eid: "securityNextButton".into(),
                    tag: "button".into(),
                    id: Some("securityNextButton".into()),
                    classes: vec!["btn-primary".into()],
                    text: "Devam Et".into(),
                    displayed: true,
                    enabled: true,
                    selected: false,
                    attributes: HashMap::from([("id".into(), "securityNextButton".into())]),
                    width: 160.0,
                    height: 40.0,
                }]
            }
        }
        DomStage::OtpEntryStep3 => {
            if session.scenario.fail_at_step == Some(FailAtStep::OtpField) {
                return vec![];
            }
            session.otp_poll_count += 1;
            if session.otp_poll_count <= session.scenario.otp_field_missing_polls {
                return vec![];
            }
            let otp_displayed = match session.security_clicked_at {
                Some(t) if !session.scenario.otp_field_delay.is_zero() => {
                    t.elapsed() >= session.scenario.otp_field_delay
                }
                _ => true,
            };
            vec![
                DomElement {
                    eid: "otpGirilen".into(),
                    tag: "input".into(),
                    id: Some("otpGirilen".into()),
                    classes: vec!["otp-input".into()],
                    text: String::new(),
                    displayed: otp_displayed,
                    enabled: true,
                    selected: false,
                    attributes: HashMap::from([("id".into(), "otpGirilen".into())]),
                    width: 180.0,
                    height: 36.0,
                },
                DomElement {
                    eid: "otpNextButton".into(),
                    tag: "button".into(),
                    id: Some("otpNextButton".into()),
                    classes: vec!["btn-primary".into()],
                    text: "Doğrula".into(),
                    displayed: true,
                    enabled: true,
                    selected: false,
                    attributes: HashMap::from([("id".into(), "otpNextButton".into())]),
                    width: 140.0,
                    height: 40.0,
                },
            ]
        }
        DomStage::DashboardStep4 => vec![DomElement {
            eid: "cmdLnk_kendiKrediNotum".into(),
            tag: "a".into(),
            id: Some("cmdLnk_kendiKrediNotum".into()),
            classes: vec!["menu-link".into()],
            text: "Kredi Notum".into(),
            displayed: true,
            enabled: true,
            selected: false,
            attributes: HashMap::from([("id".into(), "cmdLnk_kendiKrediNotum".into())]),
            width: 180.0,
            height: 30.0,
        }],
        DomStage::KrediNotuInfoStep5 => match session.scenario.devam_mode {
            DevamButtonMode::ById => vec![DomElement {
                eid: "devamBtn".into(),
                tag: "button".into(),
                id: Some("devamBtn".into()),
                classes: vec![],
                text: "Devam".into(),
                displayed: true,
                enabled: true,
                selected: false,
                attributes: HashMap::from([("id".into(), "devamBtn".into())]),
                width: 140.0,
                height: 40.0,
            }],
            DevamButtonMode::XPathOnly => vec![DomElement {
                eid: "devamXpathBtn".into(),
                tag: "button".into(),
                id: Some("altContinue".into()),
                classes: vec![],
                text: "Devam Et".into(),
                displayed: true,
                enabled: true,
                selected: false,
                attributes: HashMap::from([("id".into(), "altContinue".into())]),
                width: 140.0,
                height: 40.0,
            }],
        },
        DomStage::AgreementsStep6 => {
            let mut elems = vec![DomElement {
                eid: "sozlesmeOncesiBilgilendirmeFormuId".into(),
                tag: "input".into(),
                id: Some("sozlesmeOncesiBilgilendirmeFormuId".into()),
                classes: vec!["ui-chkbox-input".into()],
                text: String::new(),
                displayed: false, // PrimeFaces hidden input
                enabled: true,
                selected: session.cb1_checked,
                attributes: HashMap::from([
                    ("id".into(), "sozlesmeOncesiBilgilendirmeFormuId".into()),
                    ("type".into(), "checkbox".into()),
                ]),
                width: 0.0,
                height: 0.0,
            }];

            if session.scenario.fail_at_step != Some(FailAtStep::Agreement2) {
                elems.push(DomElement {
                    eid: "hizmetSozlesmesiOnay_input".into(),
                    tag: "input".into(),
                    id: Some("hizmetSozlesmesiOnay_input".into()),
                    classes: vec!["ui-chkbox-input".into()],
                    text: String::new(),
                    displayed: false, // PrimeFaces hidden input
                    enabled: true,
                    selected: session.cb2_checked,
                    attributes: HashMap::from([
                        ("id".into(), "hizmetSozlesmesiOnay_input".into()),
                        ("type".into(), "checkbox".into()),
                    ]),
                    width: 0.0,
                    height: 0.0,
                });
            }

            let proceed_elem = match &session.scenario.proceed_mode {
                ProceedButtonMode::DevamBtn2 => DomElement {
                    eid: "proceed_btn".into(),
                    tag: "button".into(),
                    id: Some("devamBtn2".into()),
                    classes: vec![],
                    text: "Devam Et".into(),
                    displayed: true,
                    enabled: true,
                    selected: false,
                    attributes: HashMap::from([("id".into(), "devamBtn2".into())]),
                    width: 160.0,
                    height: 40.0,
                },
                ProceedButtonMode::XPathDevam => DomElement {
                    eid: "proceed_btn".into(),
                    tag: "button".into(),
                    id: Some("altBtn".into()),
                    classes: vec![],
                    text: "Devam".into(),
                    displayed: true,
                    enabled: true,
                    selected: false,
                    attributes: HashMap::from([("id".into(), "altBtn".into())]),
                    width: 160.0,
                    height: 40.0,
                },
                ProceedButtonMode::OdemeButton => DomElement {
                    eid: "proceed_btn".into(),
                    tag: "button".into(),
                    id: Some("frm_odemeButton_submit".into()),
                    classes: vec![],
                    text: "Onayla".into(),
                    displayed: true,
                    enabled: true,
                    selected: false,
                    attributes: HashMap::from([("id".into(), "frm_odemeButton_submit".into())]),
                    width: 160.0,
                    height: 40.0,
                },
                ProceedButtonMode::XPathOdeme => DomElement {
                    eid: "proceed_btn".into(),
                    tag: "button".into(),
                    id: Some("payBtn".into()),
                    classes: vec![],
                    text: "Ödemeyi Gerçekleştir".into(),
                    displayed: true,
                    enabled: true,
                    selected: false,
                    attributes: HashMap::from([("id".into(), "payBtn".into())]),
                    width: 180.0,
                    height: 40.0,
                },
                ProceedButtonMode::CustomId(cid) => DomElement {
                    eid: "proceed_btn".into(),
                    tag: "button".into(),
                    id: Some(cid.clone()),
                    classes: vec![],
                    text: "Custom Proceed".into(),
                    displayed: true,
                    enabled: true,
                    selected: false,
                    attributes: HashMap::from([("id".into(), cid.clone())]),
                    width: 160.0,
                    height: 40.0,
                },
                ProceedButtonMode::CustomText { id: cid, text } => DomElement {
                    eid: "proceed_btn".into(),
                    tag: "button".into(),
                    id: Some(cid.clone()),
                    classes: vec![],
                    text: text.clone(),
                    displayed: true,
                    enabled: true,
                    selected: false,
                    attributes: HashMap::from([("id".into(), cid.clone())]),
                    width: 160.0,
                    height: 40.0,
                },
            };
            elems.push(proceed_elem);
            elems
        }
        DomStage::ResultStep7 => {
            session.score_poll_count += 1;
            let mut elems = Vec::new();
            let delayed_out = session.score_poll_count <= session.scenario.score_missing_polls;
            if !delayed_out {
                match &session.scenario.score_selector_mode {
                    ScoreSelectorMode::DefaultClass => {
                        if let Some(txt) = &session.scenario.score_text {
                            elems.push(DomElement {
                                eid: "score_val".into(),
                                tag: "div".into(),
                                id: Some("scoreResult".into()),
                                classes: vec!["findeks-score-value".into()],
                                text: txt.clone(),
                                displayed: true,
                                enabled: true,
                                selected: false,
                                attributes: HashMap::from([
                                    ("id".into(), "scoreResult".into()),
                                    ("class".into(), "findeks-score-value".into()),
                                ]),
                                width: 120.0,
                                height: 48.0,
                            });
                        }
                    }
                    ScoreSelectorMode::FallbackSixthSpan => {
                        if let Some(txt) = &session.scenario.score_text {
                            elems.push(DomElement {
                                eid: "score_val".into(),
                                tag: "span".into(),
                                id: Some("s6".into()),
                                classes: vec!["credit-score-box".into()],
                                text: txt.clone(),
                                displayed: true,
                                enabled: true,
                                selected: false,
                                attributes: HashMap::from([
                                    ("id".into(), "s6".into()),
                                    ("class".into(), "credit-score-box".into()),
                                ]),
                                width: 100.0,
                                height: 32.0,
                            });
                        }
                    }
                    ScoreSelectorMode::Custom {
                        id,
                        class,
                        data_test,
                    } => {
                        if let Some(txt) = &session.scenario.score_text {
                            let mut attrs = HashMap::new();
                            if !id.is_empty() {
                                attrs.insert("id".into(), id.clone());
                            }
                            if !class.is_empty() {
                                attrs.insert("class".into(), class.clone());
                            }
                            if let Some(dt) = data_test {
                                attrs.insert("data-test".into(), dt.clone());
                            }
                            elems.push(DomElement {
                                eid: "score_val".into(),
                                tag: "div".into(),
                                id: if id.is_empty() { None } else { Some(id.clone()) },
                                classes: if class.is_empty() {
                                    vec![]
                                } else {
                                    vec![class.clone()]
                                },
                                text: txt.clone(),
                                displayed: true,
                                enabled: true,
                                selected: false,
                                attributes: attrs,
                                width: 120.0,
                                height: 40.0,
                            });
                        }
                    }
                    ScoreSelectorMode::Absent => {}
                    ScoreSelectorMode::CanvasOnly => {
                        elems.push(DomElement {
                            eid: "creditScoreCanvas".into(),
                            tag: "canvas".into(),
                            id: Some("creditScoreCanvas".into()),
                            classes: vec!["findeks-canvas".into()],
                            text: String::new(),
                            displayed: true,
                            enabled: true,
                            selected: false,
                            attributes: HashMap::from([
                                ("id".into(), "creditScoreCanvas".into()),
                                ("class".into(), "findeks-canvas".into()),
                            ]),
                            width: 320.0,
                            height: 180.0,
                        });
                    }
                }
            }

            if let Some(lbl) = &session.scenario.label_text {
                let mut attrs = HashMap::from([("class".into(), "score-rating".into())]);
                if let Some(dt) = &session.scenario.label_data_test {
                    attrs.insert("data-test".into(), dt.clone());
                }
                elems.push(DomElement {
                    eid: "score_label".into(),
                    tag: "div".into(),
                    id: Some("scoreRating".into()),
                    classes: vec!["score-rating".into()],
                    text: lbl.clone(),
                    displayed: true,
                    enabled: true,
                    selected: false,
                    attributes: attrs,
                    width: 100.0,
                    height: 24.0,
                });
            }
            elems
        }
    }
}

fn split_css_union(selector: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut bracket_depth = 0usize;
    let mut paren_depth = 0usize;
    let mut quote: Option<char> = None;

    for (idx, ch) in selector.char_indices() {
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => quote = Some(ch),
            '[' => bracket_depth += 1,
            ']' => bracket_depth = bracket_depth.saturating_sub(1),
            '(' => paren_depth += 1,
            ')' => paren_depth = paren_depth.saturating_sub(1),
            ',' if bracket_depth == 0 && paren_depth == 0 => {
                parts.push(selector[start..idx].trim());
                start = idx + 1;
            }
            _ => {}
        }
    }
    let tail = selector[start..].trim();
    if !tail.is_empty() {
        parts.push(tail);
    }
    parts
}

fn matches_single_css(elem: &DomElement, sel: &str) -> bool {
    let s = sel.trim();
    if s.is_empty() {
        return false;
    }
    matches_single_css_owned(elem, s, &[])
}

fn matches_single_css_owned(elem: &DomElement, raw: &str, not_clauses: &[String]) -> bool {
    let mut working = raw.trim().to_string();
    // Extract additional :not(...) if more than one
    let mut all_nots = not_clauses.to_vec();
    while let Some(not_idx) = working.find(":not(") {
        if let Some(end_rel) = working[not_idx + 5..].find(')') {
            let inner = working[not_idx + 5..not_idx + 5 + end_rel]
                .trim()
                .to_string();
            all_nots.push(inner);
            working = format!(
                "{}{}",
                &working[..not_idx],
                &working[not_idx + 6 + end_rel..]
            );
        } else {
            break;
        }
    }

    for neg in &all_nots {
        if matches_single_css(elem, neg) {
            return false;
        }
    }

    let mut rest = working.as_str().trim();
    if rest.is_empty() {
        return false;
    }

    // Optional leading tag name
    let first_special = rest.find(['#', '.', '[']);
    if let Some(pos) = first_special {
        if pos > 0 {
            let tag = &rest[..pos];
            if tag != "*" && !elem.tag.eq_ignore_ascii_case(tag) {
                return false;
            }
            rest = &rest[pos..];
        }
    } else {
        // Pure tag selector
        return rest == "*" || elem.tag.eq_ignore_ascii_case(rest);
    }

    while !rest.is_empty() {
        if let Some(after_hash) = rest.strip_prefix('#') {
            let end = after_hash.find(['#', '.', '[']).unwrap_or(after_hash.len());
            let id_req = &after_hash[..end];
            if elem.id.as_deref() != Some(id_req) {
                return false;
            }
            rest = &after_hash[end..];
        } else if let Some(after_dot) = rest.strip_prefix('.') {
            let end = after_dot.find(['#', '.', '[']).unwrap_or(after_dot.len());
            let cls_req = &after_dot[..end];
            if !elem.classes.iter().any(|c| c == cls_req) {
                return false;
            }
            rest = &after_dot[end..];
        } else if let Some(after_open) = rest.strip_prefix('[') {
            let Some(close_idx) = after_open.find(']') else {
                return false;
            };
            let expr = after_open[..close_idx].trim();
            if let Some((attr, val_raw)) = expr.split_once("*=") {
                let attr = attr.trim();
                let val = val_raw.trim().trim_matches('"').trim_matches('\'');
                let actual = elem
                    .attributes
                    .get(attr)
                    .map(|s| s.as_str())
                    .unwrap_or("");
                if !actual.contains(val) {
                    return false;
                }
            } else if let Some((attr, val_raw)) = expr.split_once('=') {
                let attr = attr.trim();
                let val = val_raw.trim().trim_matches('"').trim_matches('\'');
                let actual = elem
                    .attributes
                    .get(attr)
                    .map(|s| s.as_str())
                    .unwrap_or("");
                if actual != val {
                    return false;
                }
            } else if !elem.attributes.contains_key(expr) {
                return false;
            }
            rest = &after_open[close_idx + 1..];
        } else {
            return false;
        }
    }
    true
}

fn matches_xpath(elem: &DomElement, xpath: &str) -> bool {
    let xp = xpath.trim();
    // Match //tag[contains(normalize-space(.), 'text')] or contains(., 'text')
    if let Some(idx) = xp.find("contains(") {
        if let Some(tag_part) = xp.strip_prefix("//") {
            let tag = tag_part.split('[').next().unwrap_or("*").trim();
            if tag != "*" && !elem.tag.eq_ignore_ascii_case(tag) {
                return false;
            }
        }
        let after = &xp[idx + 9..];
        if let Some(comma) = after.find(',') {
            let lit = after[comma + 1..]
                .split(')')
                .next()
                .unwrap_or("")
                .trim()
                .trim_matches('\'')
                .trim_matches('"');
            return elem.text.contains(lit);
        }
    }
    // Match //tag[@id='val'] or //*[@id='val']
    if let Some(id_idx) = xp.find("@id=") {
        if let Some(tag_part) = xp.strip_prefix("//") {
            let tag = tag_part.split('[').next().unwrap_or("*").trim();
            if tag != "*" && !elem.tag.eq_ignore_ascii_case(tag) {
                return false;
            }
        }
        let after = &xp[id_idx + 4..];
        let val = after
            .split(']')
            .next()
            .unwrap_or("")
            .trim()
            .trim_matches('\'')
            .trim_matches('"');
        return elem.id.as_deref() == Some(val);
    }
    false
}

fn matches_selector(elem: &DomElement, using: &str, value: &str) -> bool {
    match using {
        "css selector" => split_css_union(value)
            .into_iter()
            .any(|part| matches_single_css(elem, part)),
        "xpath" => matches_xpath(elem, value),
        _ => false,
    }
}

async fn handle_status() -> Json<Value> {
    Json(json!({
        "value": {
            "ready": true,
            "message": "mock chromedriver ready"
        }
    }))
}

async fn handle_new_session(
    State(state): State<Arc<Mutex<MockState>>>,
    Json(payload): Json<Value>,
) -> Response {
    let mut guard = state.lock().unwrap();
    let scenario = guard
        .scenario_queue
        .pop_front()
        .unwrap_or_else(|| guard.default_scenario.clone());

    if scenario.fail_session_create {
        return w3c_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "session not created",
            "Mock configured to fail session creation",
        );
    }

    guard.next_session_seq += 1;
    let sid = format!("mock-session-{}", guard.next_session_seq);
    let caps = payload
        .get("capabilities")
        .cloned()
        .unwrap_or_else(|| payload.clone());

    let live = LiveSession {
        scenario,
        telemetry: SessionTelemetry {
            session_id: sid.clone(),
            created_at: Instant::now(),
            capabilities_received: caps,
            navigated_urls: Vec::new(),
            typed_values: HashMap::new(),
            native_clicked_elements: Vec::new(),
            js_clicked_elements: Vec::new(),
            cdp_commands: Vec::new(),
            stealth_executed: false,
            stage_history: vec![DomStage::SessionCreated],
            current_stage: DomStage::SessionCreated,
            closed: false,
            screenshot_requested: false,
            query_history: Vec::new(),
        },
        current_url: "about:blank".into(),
        current_title: "".into(),
        security_clicked_at: None,
        otp_poll_count: 0,
        score_poll_count: 0,
        cb1_checked: false,
        cb2_checked: false,
    };

    guard.sessions.insert(sid.clone(), live);
    guard.session_order.push(sid.clone());
    guard.active_sessions += 1;
    if guard.active_sessions > guard.max_concurrent_sessions {
        guard.max_concurrent_sessions = guard.active_sessions;
    }
    guard.stage_notify.notify_waiters();

    (
        StatusCode::OK,
        Json(json!({
            "value": {
                "sessionId": sid,
                "capabilities": {
                    "browserName": "chrome",
                    "browserVersion": "124.0.0.0"
                }
            }
        })),
    )
        .into_response()
}

async fn handle_delete_session(
    State(state): State<Arc<Mutex<MockState>>>,
    Path(id): Path<String>,
) -> Response {
    let mut guard = state.lock().unwrap();
    let Some(sess) = guard.sessions.get_mut(&id) else {
        return w3c_error(StatusCode::NOT_FOUND, "invalid session id", "Unknown session");
    };
    if !sess.telemetry.closed {
        sess.telemetry.closed = true;
        guard.active_sessions = guard.active_sessions.saturating_sub(1);
    }
    guard.stage_notify.notify_waiters();
    (StatusCode::OK, Json(json!({ "value": null }))).into_response()
}

async fn handle_post_timeouts(
    State(state): State<Arc<Mutex<MockState>>>,
    Path(id): Path<String>,
) -> Response {
    let guard = state.lock().unwrap();
    if !guard.sessions.contains_key(&id) {
        return w3c_error(StatusCode::NOT_FOUND, "invalid session id", "Unknown session");
    }
    (StatusCode::OK, Json(json!({ "value": null }))).into_response()
}

async fn handle_get_timeouts(
    State(state): State<Arc<Mutex<MockState>>>,
    Path(id): Path<String>,
) -> Response {
    let guard = state.lock().unwrap();
    if !guard.sessions.contains_key(&id) {
        return w3c_error(StatusCode::NOT_FOUND, "invalid session id", "Unknown session");
    }
    (
        StatusCode::OK,
        Json(json!({ "value": { "implicit": 0, "pageLoad": 300000, "script": 30000 } })),
    )
        .into_response()
}

async fn handle_cdp_execute(
    State(state): State<Arc<Mutex<MockState>>>,
    Path(id): Path<String>,
    Json(payload): Json<Value>,
) -> Response {
    let mut guard = state.lock().unwrap();
    let Some(sess) = guard.sessions.get_mut(&id) else {
        return w3c_error(StatusCode::NOT_FOUND, "invalid session id", "Unknown session");
    };
    let cmd = payload
        .get("cmd")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let params = payload.get("params").cloned().unwrap_or(Value::Null);
    if cmd.contains("addScriptToEvaluateOnNewDocument") {
        if let Some(src) = params.get("source").and_then(|v| v.as_str()) {
            if src.contains("webdriver") {
                sess.telemetry.stealth_executed = true;
            }
        }
    }
    sess.telemetry.cdp_commands.push((cmd, params));
    (StatusCode::OK, Json(json!({ "value": { "identifier": "1" } }))).into_response()
}

async fn handle_post_url(
    State(state): State<Arc<Mutex<MockState>>>,
    Path(id): Path<String>,
    Json(payload): Json<Value>,
) -> Response {
    let mut guard = state.lock().unwrap();
    let notify = guard.stage_notify.clone();
    let Some(sess) = guard.sessions.get_mut(&id) else {
        return w3c_error(StatusCode::NOT_FOUND, "invalid session id", "Unknown session");
    };
    if sess.scenario.fail_at_url {
        return w3c_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "unknown error",
            "net::ERR_CONNECTION_REFUSED",
        );
    }
    let url = payload
        .get("url")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    sess.current_url = url.clone();
    sess.current_title = "Findeks Giriş".into();
    sess.telemetry.navigated_urls.push(url);
    sess.telemetry.current_stage = DomStage::LoginStep1;
    sess.telemetry.stage_history.push(DomStage::LoginStep1);
    notify.notify_waiters();
    (StatusCode::OK, Json(json!({ "value": null }))).into_response()
}

async fn handle_get_url(
    State(state): State<Arc<Mutex<MockState>>>,
    Path(id): Path<String>,
) -> Response {
    let guard = state.lock().unwrap();
    let Some(sess) = guard.sessions.get(&id) else {
        return w3c_error(StatusCode::NOT_FOUND, "invalid session id", "Unknown session");
    };
    (StatusCode::OK, Json(json!({ "value": sess.current_url }))).into_response()
}

async fn handle_get_title(
    State(state): State<Arc<Mutex<MockState>>>,
    Path(id): Path<String>,
) -> Response {
    let guard = state.lock().unwrap();
    let Some(sess) = guard.sessions.get(&id) else {
        return w3c_error(StatusCode::NOT_FOUND, "invalid session id", "Unknown session");
    };
    (StatusCode::OK, Json(json!({ "value": sess.current_title }))).into_response()
}

async fn handle_get_source(
    State(state): State<Arc<Mutex<MockState>>>,
    Path(id): Path<String>,
) -> Response {
    let mut guard = state.lock().unwrap();
    let Some(sess) = guard.sessions.get_mut(&id) else {
        return w3c_error(StatusCode::NOT_FOUND, "invalid session id", "Unknown session");
    };
    let elems = current_elements(sess);
    let body: String = elems
        .into_iter()
        .map(|e| {
            let id_attr = e
                .id
                .map(|i| format!(" id=\"{i}\""))
                .unwrap_or_default();
            let cls_attr = if e.classes.is_empty() {
                String::new()
            } else {
                format!(" class=\"{}\"", e.classes.join(" "))
            };
            format!("<{}{}{}>{}</{}>", e.tag, id_attr, cls_attr, e.text, e.tag)
        })
        .collect();
    let html = format!("<html><head><title>{}</title></head><body>{body}</body></html>", sess.current_title);
    (StatusCode::OK, Json(json!({ "value": html }))).into_response()
}

async fn handle_find_element(
    State(state): State<Arc<Mutex<MockState>>>,
    Path(id): Path<String>,
    Json(payload): Json<Value>,
) -> Response {
    let mut guard = state.lock().unwrap();
    let Some(sess) = guard.sessions.get_mut(&id) else {
        return w3c_error(StatusCode::NOT_FOUND, "invalid session id", "Unknown session");
    };
    let using = payload
        .get("using")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let value = payload
        .get("value")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    sess.telemetry
        .query_history
        .push((using.to_string(), value.to_string()));

    let elems = current_elements(sess);
    if let Some(found) = elems.into_iter().find(|e| matches_selector(e, using, value)) {
        (StatusCode::OK, Json(json!({ "value": { EID_KEY: found.eid } }))).into_response()
    } else {
        w3c_error(
            StatusCode::NOT_FOUND,
            "no such element",
            &format!("no such element: Unable to locate element: {using} {value}"),
        )
    }
}

async fn handle_find_elements(
    State(state): State<Arc<Mutex<MockState>>>,
    Path(id): Path<String>,
    Json(payload): Json<Value>,
) -> Response {
    let mut guard = state.lock().unwrap();
    let Some(sess) = guard.sessions.get_mut(&id) else {
        return w3c_error(StatusCode::NOT_FOUND, "invalid session id", "Unknown session");
    };
    let using = payload
        .get("using")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let value = payload
        .get("value")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    sess.telemetry
        .query_history
        .push((using.to_string(), value.to_string()));

    let elems = current_elements(sess);
    let matched: Vec<Value> = elems
        .into_iter()
        .filter(|e| matches_selector(e, using, value))
        .map(|e| json!({ EID_KEY: e.eid }))
        .collect();
    (StatusCode::OK, Json(json!({ "value": matched }))).into_response()
}

fn find_elem_in_session(sess: &mut LiveSession, eid: &str) -> Option<DomElement> {
    current_elements(sess).into_iter().find(|e| e.eid == eid)
}

async fn handle_elem_displayed(
    State(state): State<Arc<Mutex<MockState>>>,
    Path((id, eid)): Path<(String, String)>,
) -> Response {
    let mut guard = state.lock().unwrap();
    let Some(sess) = guard.sessions.get_mut(&id) else {
        return w3c_error(StatusCode::NOT_FOUND, "invalid session id", "Unknown session");
    };
    match find_elem_in_session(sess, &eid) {
        Some(el) => (StatusCode::OK, Json(json!({ "value": el.displayed }))).into_response(),
        None => w3c_error(StatusCode::NOT_FOUND, "stale element reference", "Stale element"),
    }
}

async fn handle_elem_enabled(
    State(state): State<Arc<Mutex<MockState>>>,
    Path((id, eid)): Path<(String, String)>,
) -> Response {
    let mut guard = state.lock().unwrap();
    let Some(sess) = guard.sessions.get_mut(&id) else {
        return w3c_error(StatusCode::NOT_FOUND, "invalid session id", "Unknown session");
    };
    match find_elem_in_session(sess, &eid) {
        Some(el) => (StatusCode::OK, Json(json!({ "value": el.enabled }))).into_response(),
        None => w3c_error(StatusCode::NOT_FOUND, "stale element reference", "Stale element"),
    }
}

async fn handle_elem_selected(
    State(state): State<Arc<Mutex<MockState>>>,
    Path((id, eid)): Path<(String, String)>,
) -> Response {
    let mut guard = state.lock().unwrap();
    let Some(sess) = guard.sessions.get_mut(&id) else {
        return w3c_error(StatusCode::NOT_FOUND, "invalid session id", "Unknown session");
    };
    match find_elem_in_session(sess, &eid) {
        Some(el) => (StatusCode::OK, Json(json!({ "value": el.selected }))).into_response(),
        None => w3c_error(StatusCode::NOT_FOUND, "stale element reference", "Stale element"),
    }
}

async fn handle_elem_text(
    State(state): State<Arc<Mutex<MockState>>>,
    Path((id, eid)): Path<(String, String)>,
) -> Response {
    let mut guard = state.lock().unwrap();
    let Some(sess) = guard.sessions.get_mut(&id) else {
        return w3c_error(StatusCode::NOT_FOUND, "invalid session id", "Unknown session");
    };
    match find_elem_in_session(sess, &eid) {
        Some(el) => (StatusCode::OK, Json(json!({ "value": el.text }))).into_response(),
        None => w3c_error(StatusCode::NOT_FOUND, "stale element reference", "Stale element"),
    }
}

async fn handle_elem_name(
    State(state): State<Arc<Mutex<MockState>>>,
    Path((id, eid)): Path<(String, String)>,
) -> Response {
    let mut guard = state.lock().unwrap();
    let Some(sess) = guard.sessions.get_mut(&id) else {
        return w3c_error(StatusCode::NOT_FOUND, "invalid session id", "Unknown session");
    };
    match find_elem_in_session(sess, &eid) {
        Some(el) => (StatusCode::OK, Json(json!({ "value": el.tag }))).into_response(),
        None => w3c_error(StatusCode::NOT_FOUND, "stale element reference", "Stale element"),
    }
}

async fn handle_elem_rect(
    State(state): State<Arc<Mutex<MockState>>>,
    Path((id, eid)): Path<(String, String)>,
) -> Response {
    let mut guard = state.lock().unwrap();
    let Some(sess) = guard.sessions.get_mut(&id) else {
        return w3c_error(StatusCode::NOT_FOUND, "invalid session id", "Unknown session");
    };
    match find_elem_in_session(sess, &eid) {
        Some(el) => (
            StatusCode::OK,
            Json(json!({
                "value": { "x": 0.0, "y": 0.0, "width": el.width, "height": el.height }
            })),
        )
            .into_response(),
        None => w3c_error(StatusCode::NOT_FOUND, "stale element reference", "Stale element"),
    }
}

async fn handle_elem_attr(
    State(state): State<Arc<Mutex<MockState>>>,
    Path((id, eid, name)): Path<(String, String, String)>,
) -> Response {
    let mut guard = state.lock().unwrap();
    let Some(sess) = guard.sessions.get_mut(&id) else {
        return w3c_error(StatusCode::NOT_FOUND, "invalid session id", "Unknown session");
    };
    match find_elem_in_session(sess, &eid) {
        Some(el) => {
            let val = el.attributes.get(&name).cloned();
            (StatusCode::OK, Json(json!({ "value": val }))).into_response()
        }
        None => w3c_error(StatusCode::NOT_FOUND, "stale element reference", "Stale element"),
    }
}

async fn handle_elem_prop(
    State(state): State<Arc<Mutex<MockState>>>,
    Path((id, eid, name)): Path<(String, String, String)>,
) -> Response {
    let mut guard = state.lock().unwrap();
    let Some(sess) = guard.sessions.get_mut(&id) else {
        return w3c_error(StatusCode::NOT_FOUND, "invalid session id", "Unknown session");
    };
    match find_elem_in_session(sess, &eid) {
        Some(el) => {
            let val: Value = match name.as_str() {
                "value" => json!(sess.telemetry.typed_values.get(&eid).cloned().unwrap_or_default()),
                "checked" => json!(el.selected),
                "tagName" => json!(el.tag.to_uppercase()),
                _ => el
                    .attributes
                    .get(&name)
                    .map(|s| json!(s))
                    .unwrap_or(Value::Null),
            };
            (StatusCode::OK, Json(json!({ "value": val }))).into_response()
        }
        None => w3c_error(StatusCode::NOT_FOUND, "stale element reference", "Stale element"),
    }
}

async fn handle_elem_clear(
    State(state): State<Arc<Mutex<MockState>>>,
    Path((id, eid)): Path<(String, String)>,
) -> Response {
    let mut guard = state.lock().unwrap();
    let Some(sess) = guard.sessions.get_mut(&id) else {
        return w3c_error(StatusCode::NOT_FOUND, "invalid session id", "Unknown session");
    };
    let Some(el) = find_elem_in_session(sess, &eid) else {
        return w3c_error(StatusCode::NOT_FOUND, "stale element reference", "Stale element");
    };
    if !el.displayed || !el.enabled {
        return w3c_error(
            StatusCode::BAD_REQUEST,
            "element not interactable",
            &format!("Element {eid} is hidden or disabled; cannot clear"),
        );
    }
    sess.telemetry.typed_values.insert(eid, String::new());
    (StatusCode::OK, Json(json!({ "value": null }))).into_response()
}

async fn handle_elem_value(
    State(state): State<Arc<Mutex<MockState>>>,
    Path((id, eid)): Path<(String, String)>,
    Json(payload): Json<Value>,
) -> Response {
    let mut guard = state.lock().unwrap();
    let Some(sess) = guard.sessions.get_mut(&id) else {
        return w3c_error(StatusCode::NOT_FOUND, "invalid session id", "Unknown session");
    };
    let Some(el) = find_elem_in_session(sess, &eid) else {
        return w3c_error(StatusCode::NOT_FOUND, "stale element reference", "Stale element");
    };
    if !el.displayed || !el.enabled {
        return w3c_error(
            StatusCode::BAD_REQUEST,
            "element not interactable",
            &format!("Element {eid} is hidden or disabled; cannot send keys"),
        );
    }
    let text = payload
        .get("text")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    sess.telemetry
        .typed_values
        .entry(eid)
        .or_default()
        .push_str(text);
    (StatusCode::OK, Json(json!({ "value": null }))).into_response()
}

async fn handle_elem_click(
    State(state): State<Arc<Mutex<MockState>>>,
    Path((id, eid)): Path<(String, String)>,
) -> Response {
    let (sms_hook, notify) = {
        let mut guard = state.lock().unwrap();
        let notify = guard.stage_notify.clone();
        let Some(sess) = guard.sessions.get_mut(&id) else {
            return w3c_error(StatusCode::NOT_FOUND, "invalid session id", "Unknown session");
        };
        let Some(el) = find_elem_in_session(sess, &eid) else {
            return w3c_error(StatusCode::NOT_FOUND, "stale element reference", "Stale element");
        };
        if !el.displayed || !el.enabled {
            return w3c_error(
                StatusCode::BAD_REQUEST,
                "element not interactable",
                &format!("Element {eid} is hidden or disabled; JS click required"),
            );
        }
        sess.telemetry.native_clicked_elements.push(eid.clone());

        let mut hook_to_run: Option<SmsHook> = None;
        match (sess.telemetry.current_stage, eid.as_str()) {
            (DomStage::LoginStep1, "normalGirisBtn") => {
                let tc_non_empty = sess
                    .telemetry
                    .typed_values
                    .get("tckn")
                    .is_some_and(|v| !v.is_empty());
                let pw_non_empty = sess
                    .telemetry
                    .typed_values
                    .get("fake_password")
                    .is_some_and(|v| !v.is_empty());
                if !tc_non_empty || !pw_non_empty {
                    return w3c_error(
                        StatusCode::BAD_REQUEST,
                        "element not interactable",
                        "tckn and fake_password must be non-empty before clicking normalGirisBtn",
                    );
                }
                sess.telemetry.current_stage = DomStage::SecurityConfirmStep2;
                sess.current_title = "Güvenlik Teyidi".into();
                sess.telemetry
                    .stage_history
                    .push(DomStage::SecurityConfirmStep2);
            }
            (DomStage::SecurityConfirmStep2, "securityNextButton") => {
                sess.telemetry.current_stage = DomStage::OtpEntryStep3;
                sess.current_title = "SMS Doğrulama".into();
                sess.security_clicked_at = Some(Instant::now());
                sess.telemetry.stage_history.push(DomStage::OtpEntryStep3);
                hook_to_run = sess.scenario.on_sms_triggered.clone();
            }
            (DomStage::OtpEntryStep3, "otpNextButton") => {
                let valid_otp = sess
                    .telemetry
                    .typed_values
                    .get("otpGirilen")
                    .is_some_and(|v| v.len() == 6 && v.bytes().all(|b| b.is_ascii_digit()));
                if !valid_otp {
                    return w3c_error(
                        StatusCode::BAD_REQUEST,
                        "invalid argument",
                        "otpGirilen must contain a 6-digit string before clicking otpNextButton",
                    );
                }
                sess.telemetry.current_stage = DomStage::DashboardStep4;
                sess.current_url = "https://isube.findeks.com/ers/dashboard.xhtml".into();
                sess.current_title = "Findeks Anasayfa".into();
                sess.telemetry.stage_history.push(DomStage::DashboardStep4);
            }
            (DomStage::DashboardStep4, "cmdLnk_kendiKrediNotum") => {
                sess.telemetry.current_stage = DomStage::KrediNotuInfoStep5;
                sess.current_url = "https://isube.findeks.com/ers/krediNotuInfo.xhtml".into();
                sess.current_title = "Findeks Kredi Notu".into();
                sess.telemetry
                    .stage_history
                    .push(DomStage::KrediNotuInfoStep5);
            }
            (DomStage::KrediNotuInfoStep5, "devamBtn" | "devamXpathBtn") => {
                sess.telemetry.current_stage = DomStage::AgreementsStep6;
                sess.current_url = "https://isube.findeks.com/ers/agreements.xhtml".into();
                sess.current_title = "Sözleşmeler".into();
                sess.telemetry.stage_history.push(DomStage::AgreementsStep6);
            }
            (DomStage::AgreementsStep6, "proceed_btn") => {
                if sess.scenario.require_agreements_js_click
                    && !(sess.cb1_checked && sess.cb2_checked)
                {
                    return w3c_error(
                        StatusCode::BAD_REQUEST,
                        "element click intercepted",
                        "Agreements checkboxes must be clicked via JS before proceeding",
                    );
                }
                sess.telemetry.current_stage = DomStage::ResultStep7;
                sess.current_url = "https://isube.findeks.com/ers/krediNotuSonuc.xhtml".into();
                sess.current_title = "Kredi Notu Sonucu".into();
                sess.telemetry.stage_history.push(DomStage::ResultStep7);
            }
            _ => {}
        }
        (hook_to_run, notify)
    };

    if let Some(hook) = sms_hook {
        hook();
    }
    notify.notify_waiters();
    (StatusCode::OK, Json(json!({ "value": null }))).into_response()
}

async fn handle_execute_sync(
    State(state): State<Arc<Mutex<MockState>>>,
    Path(id): Path<String>,
    Json(payload): Json<Value>,
) -> Response {
    let mut guard = state.lock().unwrap();
    let Some(sess) = guard.sessions.get_mut(&id) else {
        return w3c_error(StatusCode::NOT_FOUND, "invalid session id", "Unknown session");
    };

    let script = payload
        .get("script")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let args = payload
        .get("args")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    if script.contains("webdriver") {
        sess.telemetry.stealth_executed = true;
        return (StatusCode::OK, Json(json!({ "value": null }))).into_response();
    }

    if script.contains(".click()") {
        if let Some(first) = args.first() {
            if let Some(eid) = first.get(EID_KEY).and_then(|v| v.as_str()) {
                sess.telemetry.js_clicked_elements.push(eid.to_string());
                if eid == "sozlesmeOncesiBilgilendirmeFormuId" {
                    sess.cb1_checked = true;
                } else if eid == "hizmetSozlesmesiOnay_input" {
                    sess.cb2_checked = true;
                }
                return (StatusCode::OK, Json(json!({ "value": null }))).into_response();
            }
        }
    }

    // Diagnostic JS fallback: return camelCase RawDomDiag payload matching DIAGNOSTIC_SCRIPT
    if script.contains("canvas") || script.contains("score") {
        let elems = current_elements(sess);
        let score_candidates: Vec<String> = elems
            .iter()
            .filter(|e| {
                let id_match = e
                    .id
                    .as_deref()
                    .is_some_and(|id| id.contains("score") || id.contains("not"));
                let cls_match = e
                    .classes
                    .iter()
                    .any(|c| c.contains("score") || c.contains("not"));
                id_match || cls_match
            })
            .take(10)
            .map(|e| {
                let id_part = e
                    .id
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(|s| format!("#{s}"))
                    .unwrap_or_default();
                let cls_part = if e.classes.is_empty() {
                    String::new()
                } else {
                    format!(
                        ".{}",
                        e.classes
                            .iter()
                            .take(2)
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(".")
                    )
                };
                let txt = e
                    .text
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                let short_txt: String = txt.chars().take(40).collect();
                format!("{}{id_part}{cls_part}: \"{short_txt}\"", e.tag)
            })
            .collect();

        let mut has_non_zero_canvas = false;
        let canvas_elements: Vec<String> = elems
            .iter()
            .filter(|e| e.tag == "canvas")
            .map(|e| {
                let id_part = e
                    .id
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(|s| format!("#{s}"))
                    .unwrap_or_default();
                let cls_part = if e.classes.is_empty() {
                    String::new()
                } else {
                    format!(
                        ".{}",
                        e.classes
                            .iter()
                            .take(2)
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(".")
                    )
                };
                let w = e.width.round() as i64;
                let h = e.height.round() as i64;
                if w > 0 && h > 0 {
                    has_non_zero_canvas = true;
                }
                format!("canvas{id_part}{cls_part} ({w}x{h})")
            })
            .collect();

        return (
            StatusCode::OK,
            Json(json!({
                "value": {
                    "scoreCandidates": score_candidates,
                    "canvasElements": canvas_elements,
                    "hasNonZeroCanvas": has_non_zero_canvas
                }
            })),
        )
            .into_response();
    }

    (StatusCode::OK, Json(json!({ "value": null }))).into_response()
}

async fn handle_screenshot(
    State(state): State<Arc<Mutex<MockState>>>,
    Path(id): Path<String>,
) -> Response {
    let mut guard = state.lock().unwrap();
    let Some(sess) = guard.sessions.get_mut(&id) else {
        return w3c_error(StatusCode::NOT_FOUND, "invalid session id", "Unknown session");
    };
    sess.telemetry.screenshot_requested = true;
    if sess.scenario.fail_screenshot {
        return w3c_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "unable to capture screen",
            "Mock configured to fail screenshot",
        );
    }
    (
        StatusCode::OK,
        Json(json!({ "value": VALID_1X1_PNG_BASE64 })),
    )
        .into_response()
}

async fn handle_fallback(
    State(state): State<Arc<Mutex<MockState>>>,
    method: axum::http::Method,
    uri: axum::http::Uri,
) -> Response {
    state.lock().unwrap().unhandled_requests.push(UnhandledRequest {
        method: method.to_string(),
        path: uri.path().to_string(),
    });
    w3c_error(
        StatusCode::NOT_FOUND,
        "unknown command",
        &format!("Unhandled mock W3C route: {} {}", method, uri.path()),
    )
}
