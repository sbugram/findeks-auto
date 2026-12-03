pub mod state;

use std::future::Future;

use axum::extract::rejection::JsonRejection;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{SecondsFormat, Utc};
use serde_json::{json, Value};
use tokio::net::TcpListener;

use crate::error::{FindeksError, Result};
use crate::otp::extract_otp;
use crate::server::state::OtpHub;

pub fn router(hub: OtpHub) -> Router {
    Router::new()
        .route("/health", get(health_handler))
        .route("/api/webhook/otp", post(webhook_otp_handler))
        .route("/api/otp-status", get(otp_status_handler))
        .with_state(hub)
}

pub async fn bind_listener(host: &str, port: u16) -> Result<TcpListener> {
    TcpListener::bind((host, port)).await.map_err(|e| {
        FindeksError::Server(format!("Failed to bind webhook server on {host}:{port}: {e}"))
    })
}

pub async fn start_server<F>(listener: TcpListener, hub: OtpHub, shutdown: F) -> Result<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    axum::serve(listener, router(hub))
        .with_graceful_shutdown(shutdown)
        .await
        .map_err(|e| FindeksError::Server(format!("Webhook server error: {e}")))
}

async fn health_handler() -> impl IntoResponse {
    (
        StatusCode::OK,
        Json(json!({
            "status": "ok",
            "timestamp": Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true),
        })),
    )
}

async fn webhook_otp_handler(
    State(hub): State<OtpHub>,
    payload: std::result::Result<Json<Value>, JsonRejection>,
) -> impl IntoResponse {
    let invalid_response = || {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "success": false,
                "message": "Invalid payload. Expected { \"message\": \"<SMS message string>\" }",
            })),
        )
    };

    let Ok(Json(value)) = payload else {
        return invalid_response();
    };

    let Some(message) = value
        .as_object()
        .and_then(|obj| obj.get("message"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    else {
        return invalid_response();
    };

    let Some(otp) = extract_otp(message) else {
        tracing::warn!("[Webhook] Received message without a valid 6-digit OTP.");
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({
                "success": false,
                "message": "No 6-digit OTP found in the provided message string.",
            })),
        );
    };

    tracing::info!("[Webhook] Valid 6-digit OTP received and forwarded.");
    hub.publish_otp(otp.clone());

    (
        StatusCode::OK,
        Json(json!({
            "success": true,
            "otp": otp,
            "message": "OTP extracted and forwarded.",
        })),
    )
}

async fn otp_status_handler(State(hub): State<OtpHub>) -> impl IntoResponse {
    match hub.consume_last_otp() {
        Some(otp) => (
            StatusCode::OK,
            Json(json!({
                "ready": true,
                "otp": otp,
            })),
        ),
        None => (
            StatusCode::OK,
            Json(json!({
                "ready": false,
                "otp": Value::Null,
            })),
        ),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use axum::body::{to_bytes, Body};
    use axum::http::{header, Request, StatusCode};
    use tokio::sync::oneshot;
    use tower::ServiceExt;

    use super::*;
    use crate::upstash::build_no_proxy_client;

    async fn json_body(resp: axum::response::Response) -> (StatusCode, Value) {
        let status = resp.status();
        let bytes = to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .expect("read body");
        let json: Value = serde_json::from_slice(&bytes).expect("valid JSON response");
        (status, json)
    }

    #[tokio::test]
    async fn health_returns_ok_and_utc_timestamp() {
        let app = router(OtpHub::new());
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        let (status, body) = json_body(resp).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["status"], "ok");
        let ts = body["timestamp"].as_str().expect("timestamp string");
        assert!(ts.ends_with('Z'), "expected UTC Z timestamp, got {ts}");
        chrono::DateTime::parse_from_rfc3339(ts).expect("valid RFC3339 timestamp");
    }

    #[tokio::test]
    async fn webhook_rejects_invalid_payloads_with_400_json() {
        let hub = OtpHub::new();

        let bad_requests = vec![
            // Missing Content-Type
            Request::builder()
                .method("POST")
                .uri("/api/webhook/otp")
                .body(Body::from(r#"{"message":"123456"}"#))
                .unwrap(),
            // Malformed JSON
            Request::builder()
                .method("POST")
                .uri("/api/webhook/otp")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from("{not-json"))
                .unwrap(),
            // Non-object JSON
            Request::builder()
                .method("POST")
                .uri("/api/webhook/otp")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from("[1,2,3]"))
                .unwrap(),
            // Missing message field
            Request::builder()
                .method("POST")
                .uri("/api/webhook/otp")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from("{}"))
                .unwrap(),
            // Non-string message field
            Request::builder()
                .method("POST")
                .uri("/api/webhook/otp")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"message":123456}"#))
                .unwrap(),
            // Empty message string
            Request::builder()
                .method("POST")
                .uri("/api/webhook/otp")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"message":""}"#))
                .unwrap(),
        ];

        for req in bad_requests {
            let resp = router(hub.clone()).oneshot(req).await.unwrap();
            let (status, body) = json_body(resp).await;
            assert_eq!(status, StatusCode::BAD_REQUEST);
            assert_eq!(body["success"], false);
            assert_eq!(
                body["message"],
                "Invalid payload. Expected { \"message\": \"<SMS message string>\" }"
            );
        }
    }

    #[tokio::test]
    async fn webhook_returns_422_when_no_6_digit_otp_found() {
        let hub = OtpHub::new();

        for msg in ["   ", "Şifreniz yok", "12345", "1234567", "abc123456def"] {
            let req = Request::builder()
                .method("POST")
                .uri("/api/webhook/otp")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({ "message": msg }).to_string()))
                .unwrap();

            let resp = router(hub.clone()).oneshot(req).await.unwrap();
            let (status, body) = json_body(resp).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
            assert_eq!(body["success"], false);
            assert_eq!(
                body["message"],
                "No 6-digit OTP found in the provided message string."
            );
        }
    }

    #[tokio::test]
    async fn webhook_200_forwards_otp_and_status_is_consume_once() {
        let hub = OtpHub::new();
        hub.prepare_run();

        let post_req = Request::builder()
            .method("POST")
            .uri("/api/webhook/otp")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({ "message": "Giriş şifreniz: 482910 B001" }).to_string(),
            ))
            .unwrap();

        let (status, body) = json_body(router(hub.clone()).oneshot(post_req).await.unwrap()).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["success"], true);
        assert_eq!(body["otp"], "482910");
        assert_eq!(body["message"], "OTP extracted and forwarded.");

        // 1st GET /api/otp-status consumes OTP
        let status_req1 = Request::builder()
            .uri("/api/otp-status")
            .body(Body::empty())
            .unwrap();
        let (st1, b1) = json_body(router(hub.clone()).oneshot(status_req1).await.unwrap()).await;
        assert_eq!(st1, StatusCode::OK);
        assert_eq!(b1, json!({ "ready": true, "otp": "482910" }));

        // 2nd GET /api/otp-status returns ready=false, otp=null
        let status_req2 = Request::builder()
            .uri("/api/otp-status")
            .body(Body::empty())
            .unwrap();
        let (st2, b2) = json_body(router(hub.clone()).oneshot(status_req2).await.unwrap()).await;
        assert_eq!(st2, StatusCode::OK);
        assert_eq!(b2, json!({ "ready": false, "otp": null }));

        // Automation waiter still gets the OTP!
        let waited = hub
            .wait_for_otp(Duration::from_millis(100))
            .await
            .expect("automation waiter must receive published OTP");
        assert_eq!(waited, "482910");
    }

    #[tokio::test]
    async fn live_ephemeral_server_accepts_requests_and_shuts_down() {
        let hub = OtpHub::new();
        hub.prepare_run();

        let listener = bind_listener("127.0.0.1", 0)
            .await
            .expect("bind ephemeral port");
        let addr = listener.local_addr().expect("local addr");

        let (tx, rx) = oneshot::channel::<()>();
        let server_hub = hub.clone();
        let server_task = tokio::spawn(async move {
            start_server(listener, server_hub, async {
                let _ = rx.await;
            })
            .await
        });

        let client = build_no_proxy_client().expect("no_proxy client");
        let health: Value = client
            .get(format!("http://{addr}/health"))
            .send()
            .await
            .expect("GET /health")
            .json()
            .await
            .expect("health JSON");
        assert_eq!(health["status"], "ok");

        let post_resp = client
            .post(format!("http://{addr}/api/webhook/otp"))
            .json(&json!({ "message": "Findeks kodunuz: 777888" }))
            .send()
            .await
            .expect("POST /api/webhook/otp");
        assert_eq!(post_resp.status(), reqwest::StatusCode::OK);

        let waited = hub
            .wait_for_otp(Duration::from_secs(1))
            .await
            .expect("live webhook should deliver OTP to OtpHub");
        assert_eq!(waited, "777888");

        let _ = tx.send(());
        server_task
            .await
            .expect("join server")
            .expect("server exited cleanly");
    }
}
