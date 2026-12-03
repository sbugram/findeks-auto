use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::json;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

#[derive(Debug, Clone)]
pub struct UpstashCall {
    pub timestamp: Instant,
    pub method: String,
    pub path: String,
    pub auth_header: Option<String>,
}

#[derive(Debug, Clone)]
pub enum UpstashDelMode {
    Ok,
    Noperm,
    HttpError(u16, String),
}

#[derive(Debug, Clone)]
pub enum UpstashSetMode {
    Ok,
    HttpError(u16, String),
}

#[derive(Debug, Clone)]
pub enum UpstashGetReply {
    JsonResult(Option<String>),
    DelayedJsonResult {
        delay: std::time::Duration,
        result: Option<String>,
    },
    HttpError(u16, String),
    MalformedJson(String),
}

#[derive(Debug)]
struct UpstashState {
    expected_token: Option<String>,
    del_mode: UpstashDelMode,
    set_consumed_mode: UpstashSetMode,
    get_queue: VecDeque<UpstashGetReply>,
    default_get_reply: UpstashGetReply,
    calls: Vec<UpstashCall>,
}

#[derive(Clone)]
pub struct UpstashMockHandle {
    state: Arc<Mutex<UpstashState>>,
    pub base_url: String,
    _server_task: Arc<AbortOnDrop>,
}

struct AbortOnDrop(JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub struct UpstashMockBuilder {
    expected_token: Option<String>,
    del_mode: UpstashDelMode,
    set_consumed_mode: UpstashSetMode,
    get_queue: VecDeque<UpstashGetReply>,
    default_get_reply: UpstashGetReply,
}

impl Default for UpstashMockBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl UpstashMockBuilder {
    pub fn new() -> Self {
        Self {
            expected_token: None,
            del_mode: UpstashDelMode::Ok,
            set_consumed_mode: UpstashSetMode::Ok,
            get_queue: VecDeque::new(),
            default_get_reply: UpstashGetReply::JsonResult(None),
        }
    }

    pub fn expected_token(mut self, token: impl Into<String>) -> Self {
        self.expected_token = Some(token.into());
        self
    }

    pub fn del_mode(mut self, mode: UpstashDelMode) -> Self {
        self.del_mode = mode;
        self
    }

    pub fn set_consumed_mode(mut self, mode: UpstashSetMode) -> Self {
        self.set_consumed_mode = mode;
        self
    }

    pub fn with_get_replies(mut self, replies: Vec<UpstashGetReply>) -> Self {
        self.get_queue = VecDeque::from(replies);
        self
    }

    pub fn default_get_reply(mut self, reply: UpstashGetReply) -> Self {
        self.default_get_reply = reply;
        self
    }

    pub async fn start(self) -> UpstashMockHandle {
        let state = Arc::new(Mutex::new(UpstashState {
            expected_token: self.expected_token,
            del_mode: self.del_mode,
            set_consumed_mode: self.set_consumed_mode,
            get_queue: self.get_queue,
            default_get_reply: self.default_get_reply,
            calls: Vec::new(),
        }));

        let app = Router::new()
            .route("/del/findeks_otp", get(handle_del))
            .route("/set/findeks_otp/consumed", get(handle_set_consumed))
            .route("/get/findeks_otp", get(handle_get))
            .fallback(handle_fallback)
            .with_state(Arc::clone(&state));

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind upstash mock");
        let addr: SocketAddr = listener.local_addr().expect("upstash local addr");
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        UpstashMockHandle {
            state,
            base_url: format!("http://127.0.0.1:{}", addr.port()),
            _server_task: Arc::new(AbortOnDrop(task)),
        }
    }
}

impl UpstashMockHandle {
    pub fn calls(&self) -> Vec<UpstashCall> {
        self.state.lock().unwrap().calls.clone()
    }

    pub fn call_count(&self) -> usize {
        self.state.lock().unwrap().calls.len()
    }

    pub fn push_get_reply(&self, reply: UpstashGetReply) {
        self.state.lock().unwrap().get_queue.push_back(reply);
    }

    pub fn set_default_get_reply(&self, reply: UpstashGetReply) {
        self.state.lock().unwrap().default_get_reply = reply;
    }
}

fn record_and_check_auth(
    state: &Arc<Mutex<UpstashState>>,
    method: &str,
    uri: &Uri,
    headers: &HeaderMap,
) -> Result<(), Response> {
    let auth_header = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());

    let mut guard = state.lock().unwrap();
    guard.calls.push(UpstashCall {
        timestamp: Instant::now(),
        method: method.to_string(),
        path: uri.path().to_string(),
        auth_header: auth_header.clone(),
    });

    if let Some(expected) = &guard.expected_token {
        let expected_bearer = format!("Bearer {expected}");
        if auth_header.as_deref() != Some(expected_bearer.as_str()) {
            return Err((
                StatusCode::UNAUTHORIZED,
                Json(json!({"error": "ERR invalid token"})),
            )
                .into_response());
        }
    }
    Ok(())
}

async fn handle_del(
    State(state): State<Arc<Mutex<UpstashState>>>,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    if let Err(resp) = record_and_check_auth(&state, "GET", &uri, &headers) {
        return resp;
    }
    let mode = state.lock().unwrap().del_mode.clone();
    match mode {
        UpstashDelMode::Ok => (StatusCode::OK, Json(json!({"result": 1}))).into_response(),
        UpstashDelMode::Noperm => (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "NOPERM this user has no permissions to run the 'del' command"})),
        )
            .into_response(),
        UpstashDelMode::HttpError(code, body) => {
            let status = StatusCode::from_u16(code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
            (status, body).into_response()
        }
    }
}

async fn handle_set_consumed(
    State(state): State<Arc<Mutex<UpstashState>>>,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    if let Err(resp) = record_and_check_auth(&state, "GET", &uri, &headers) {
        return resp;
    }
    let mode = state.lock().unwrap().set_consumed_mode.clone();
    match mode {
        UpstashSetMode::Ok => (StatusCode::OK, Json(json!({"result": "OK"}))).into_response(),
        UpstashSetMode::HttpError(code, body) => {
            let status = StatusCode::from_u16(code).unwrap_or(StatusCode::FORBIDDEN);
            (status, body).into_response()
        }
    }
}

async fn handle_get(
    State(state): State<Arc<Mutex<UpstashState>>>,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    if let Err(resp) = record_and_check_auth(&state, "GET", &uri, &headers) {
        return resp;
    }
    let reply = {
        let mut guard = state.lock().unwrap();
        guard
            .get_queue
            .pop_front()
            .unwrap_or_else(|| guard.default_get_reply.clone())
    };
    match reply {
        UpstashGetReply::JsonResult(val) => {
            (StatusCode::OK, Json(json!({"result": val}))).into_response()
        }
        UpstashGetReply::DelayedJsonResult { delay, result } => {
            tokio::time::sleep(delay).await;
            (StatusCode::OK, Json(json!({"result": result}))).into_response()
        }
        UpstashGetReply::HttpError(code, body) => {
            let status = StatusCode::from_u16(code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
            (status, body).into_response()
        }
        UpstashGetReply::MalformedJson(raw) => (
            StatusCode::OK,
            [(axum::http::header::CONTENT_TYPE, "application/json")],
            raw,
        )
            .into_response(),
    }
}

async fn handle_fallback(
    State(state): State<Arc<Mutex<UpstashState>>>,
    method: axum::http::Method,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    let _ = record_and_check_auth(&state, method.as_str(), &uri, &headers);
    (
        StatusCode::NOT_FOUND,
        Json(json!({"error": format!("unexpected upstash path: {}", uri.path())})),
    )
        .into_response()
}
