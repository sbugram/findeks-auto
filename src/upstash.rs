use std::fmt;
use std::time::Duration;

use reqwest::Client;
use serde::Deserialize;
use serde_json::Value;
use tokio::time::Instant;

use crate::config::is_loopback_url;
use crate::error::{FindeksError, Result};
use crate::otp::{extract_otp, BoxFuture, OtpProvider};

pub const OTP_KEY: &str = "findeks_otp";

#[derive(Debug, Deserialize)]
struct UpstashResponse {
    result: Option<Value>,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Clone)]
pub struct UpstashClient {
    base_url: String,
    token: String,
    poll_interval: Duration,
    client: Client,
}

impl fmt::Debug for UpstashClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UpstashClient")
            .field("base_url", &self.base_url)
            .field("token", &"[REDACTED]")
            .field("poll_interval", &self.poll_interval)
            .finish()
    }
}

pub fn build_no_proxy_client() -> Result<Client> {
    Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| FindeksError::Upstash {
            status: None,
            message: format!("Failed to build HTTP client: {e}"),
        })
}

impl UpstashClient {
    pub fn new(
        base_url: impl Into<String>,
        token: impl Into<String>,
        poll_interval: Duration,
    ) -> Result<Self> {
        let trimmed = base_url.into().trim().trim_end_matches('/').to_string();
        let client = if is_loopback_url(&trimmed) {
            build_no_proxy_client()?
        } else {
            Client::builder()
                .timeout(Duration::from_secs(30))
                .build()
                .map_err(|e| FindeksError::Upstash {
                    status: None,
                    message: format!("Failed to build Upstash HTTP client: {e}"),
                })?
        };
        Ok(Self::with_client(trimmed, token, poll_interval, client))
    }

    pub fn with_client(
        base_url: impl Into<String>,
        token: impl Into<String>,
        poll_interval: Duration,
        client: Client,
    ) -> Self {
        let trimmed_url = base_url.into().trim().trim_end_matches('/').to_string();
        Self {
            base_url: trimmed_url,
            token: token.into(),
            poll_interval,
            client,
        }
    }

    pub async fn clear_otp(&self) -> Result<()> {
        let del_url = format!("{}/del/{OTP_KEY}", self.base_url);
        let resp = match self
            .client
            .get(&del_url)
            .bearer_auth(&self.token)
            .send()
            .await
        {
            Ok(r) => r,
            Err(err) => {
                tracing::warn!("[Upstash] Failed to clear old OTP (non-fatal): {err}");
                return Ok(());
            }
        };

        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();

        if status.is_success() && !body.contains("NOPERM") {
            tracing::info!("[Upstash] Cleared old OTP from Redis.");
            return Ok(());
        }

        if body.contains("NOPERM") {
            tracing::warn!(
                "[Upstash] Token lacks DEL permission (NOPERM). Overwriting key with \"consumed\" instead."
            );
            let set_url = format!("{}/set/{OTP_KEY}/consumed", self.base_url);
            match self
                .client
                .get(&set_url)
                .bearer_auth(&self.token)
                .send()
                .await
            {
                Ok(set_resp) if set_resp.status().is_success() => {
                    tracing::info!("[Upstash] Marked old OTP key as consumed.");
                }
                Ok(set_resp) => {
                    let set_status = set_resp.status();
                    let set_body = set_resp.text().await.unwrap_or_default();
                    tracing::warn!(
                        "[Upstash] Failed fallback SET consumed (non-fatal) [{set_status}]: {set_body}"
                    );
                }
                Err(set_err) => {
                    tracing::warn!(
                        "[Upstash] Failed fallback SET consumed (non-fatal): {set_err}"
                    );
                }
            }
            return Ok(());
        }

        tracing::warn!(
            "[Upstash] Failed to clear old OTP (non-fatal) [{status}]: {body}"
        );
        Ok(())
    }

    pub async fn wait_for_otp(&self, timeout: Duration) -> Result<String> {
        let get_url = format!("{}/get/{OTP_KEY}", self.base_url);
        let deadline = Instant::now() + timeout;

        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }

            let max_req_timeout = Duration::from_secs(30);
            let req_timeout = remaining.min(max_req_timeout);
            let clamped_to_deadline = remaining <= max_req_timeout;

            enum FetchOutcome {
                Ok(reqwest::StatusCode, String),
                Timeout,
                Err(FindeksError),
            }

            let fetch_fut = async {
                let resp = match self
                    .client
                    .get(&get_url)
                    .bearer_auth(&self.token)
                    .timeout(req_timeout)
                    .send()
                    .await
                {
                    Ok(r) => r,
                    Err(e) => {
                        if clamped_to_deadline && e.is_timeout() {
                            return FetchOutcome::Timeout;
                        }
                        return FetchOutcome::Err(FindeksError::Upstash {
                            status: None,
                            message: format!("Upstash request failed: {e}"),
                        });
                    }
                };

                let status = resp.status();
                match resp.text().await {
                    Ok(body) => FetchOutcome::Ok(status, body),
                    Err(e) => {
                        if clamped_to_deadline && e.is_timeout() {
                            return FetchOutcome::Timeout;
                        }
                        FetchOutcome::Err(FindeksError::Upstash {
                            status: Some(status.as_u16()),
                            message: format!("Failed reading Upstash response body: {e}"),
                        })
                    }
                }
            };

            let (status, body) = match tokio::time::timeout(remaining, fetch_fut).await {
                Ok(FetchOutcome::Ok(status, body)) => (status, body),
                Ok(FetchOutcome::Timeout) | Err(_) => break,
                Ok(FetchOutcome::Err(err)) => return Err(err),
            };

            if !status.is_success() {
                return Err(FindeksError::Upstash {
                    status: Some(status.as_u16()),
                    message: format!("Upstash API error [{}]: {body}", status.as_u16()),
                });
            }

            let parsed: UpstashResponse =
                serde_json::from_str(&body).map_err(|e| FindeksError::Upstash {
                    status: Some(status.as_u16()),
                    message: format!("Invalid JSON from Upstash: {e}"),
                })?;

            if let Some(err_msg) = parsed.error {
                return Err(FindeksError::Upstash {
                    status: Some(status.as_u16()),
                    message: format!("Upstash API error [{}]: {err_msg}", status.as_u16()),
                });
            }

            match parsed.result {
                Some(Value::String(text)) => {
                    if let Some(otp) = extract_otp(&text) {
                        tracing::info!("[Upstash] Extracted 6-digit OTP.");
                        return Ok(otp);
                    }
                    tracing::warn!(
                        "[Upstash] Key '{OTP_KEY}' holds non-OTP string; continuing poll."
                    );
                }
                Some(_) => {
                    tracing::debug!("[Upstash] Key '{OTP_KEY}' holds non-string value; continuing poll.");
                }
                None => {
                    tracing::debug!("[Upstash] Key '{OTP_KEY}' is null; continuing poll.");
                }
            }

            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            tokio::time::sleep(self.poll_interval.min(remaining)).await;
        }

        Err(FindeksError::OtpTimeout {
            provider: "Upstash",
            timeout,
        })
    }
}

impl OtpProvider for UpstashClient {
    fn prepare(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(self.clear_otp())
    }

    fn wait_for_otp(&self, timeout: Duration) -> BoxFuture<'_, Result<String>> {
        Box::pin(self.wait_for_otp(timeout))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use serde_json::json;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

    use super::*;

    fn test_client(server: &MockServer, poll_interval: Duration) -> UpstashClient {
        let http = build_no_proxy_client().expect("no_proxy client");
        UpstashClient::with_client(format!("{}/", server.uri()), "secret-token", poll_interval, http)
    }

    #[tokio::test]
    async fn clear_otp_success_and_auth_header() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/del/findeks_otp"))
            .and(header("authorization", "Bearer secret-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "result": 1 })))
            .expect(1)
            .mount(&server)
            .await;

        let client = test_client(&server, Duration::from_millis(10));
        client.clear_otp().await.expect("clear_otp should succeed");
    }

    #[tokio::test]
    async fn clear_otp_noperm_fallback() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/del/findeks_otp"))
            .and(header("authorization", "Bearer secret-token"))
            .respond_with(
                ResponseTemplate::new(403)
                    .set_body_json(json!({ "error": "NOPERM user has no DEL permission" })),
            )
            .expect(1)
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/set/findeks_otp/consumed"))
            .and(header("authorization", "Bearer secret-token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "result": "OK" })))
            .expect(1)
            .mount(&server)
            .await;

        let client = test_client(&server, Duration::from_millis(10));
        client
            .clear_otp()
            .await
            .expect("NOPERM fallback should succeed");
    }

    #[tokio::test]
    async fn clear_otp_transient_error_is_non_fatal() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/del/findeks_otp"))
            .respond_with(ResponseTemplate::new(500).set_body_string("Internal Redis Error"))
            .expect(1)
            .mount(&server)
            .await;

        let client = test_client(&server, Duration::from_millis(10));
        client
            .clear_otp()
            .await
            .expect("transient error on clear_otp must be non-fatal");
    }

    struct SequenceResponder {
        calls: Arc<AtomicUsize>,
    }

    impl Respond for SequenceResponder {
        fn respond(&self, _request: &Request) -> ResponseTemplate {
            let idx = self.calls.fetch_add(1, Ordering::SeqCst);
            match idx {
                0 => ResponseTemplate::new(200).set_body_json(json!({ "result": null })),
                1 => ResponseTemplate::new(200).set_body_json(json!({ "result": "consumed" })),
                2 => ResponseTemplate::new(200).set_body_json(json!({ "result": "12345" })),
                _ => ResponseTemplate::new(200)
                    .set_body_json(json!({ "result": "Giriş şifreniz: 654321" })),
            }
        }
    }

    #[tokio::test]
    async fn wait_for_otp_polls_until_valid_6_digit() {
        let server = MockServer::start().await;
        let calls = Arc::new(AtomicUsize::new(0));
        Mock::given(method("GET"))
            .and(path("/get/findeks_otp"))
            .and(header("authorization", "Bearer secret-token"))
            .respond_with(SequenceResponder {
                calls: Arc::clone(&calls),
            })
            .mount(&server)
            .await;

        let client = test_client(&server, Duration::from_millis(10));
        let otp = client
            .wait_for_otp(Duration::from_secs(2))
            .await
            .expect("should receive OTP on 4th poll");
        assert_eq!(otp, "654321");
        assert_eq!(calls.load(Ordering::SeqCst), 4);
    }

    #[tokio::test]
    async fn wait_for_otp_http_error() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/get/findeks_otp"))
            .respond_with(ResponseTemplate::new(401).set_body_string("Unauthorized"))
            .expect(1)
            .mount(&server)
            .await;

        let client = test_client(&server, Duration::from_millis(10));
        let err = client
            .wait_for_otp(Duration::from_secs(1))
            .await
            .expect_err("401 must error immediately");
        match err {
            FindeksError::Upstash { status, message } => {
                assert_eq!(status, Some(401));
                assert!(message.contains("Upstash API error [401]: Unauthorized"));
            }
            other => panic!("unexpected error: {other:?}"),
        }
    }

    #[tokio::test]
    async fn wait_for_otp_timeout() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/get/findeks_otp"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "result": null })))
            .mount(&server)
            .await;

        let client = test_client(&server, Duration::from_millis(15));
        let err = client
            .wait_for_otp(Duration::from_millis(60))
            .await
            .expect_err("polling null until deadline must timeout");
        assert!(matches!(
            err,
            FindeksError::OtpTimeout {
                provider: "Upstash",
                ..
            }
        ));
        assert_eq!(
            err.to_string(),
            "[Upstash] OTP not received within 60ms. Aborting."
        );
        assert!(!err.to_string().contains("within 0 seconds"));
    }

    #[tokio::test]
    async fn wait_for_otp_stalled_server_respects_short_deadline() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/get/findeks_otp"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({ "result": null }))
                    .set_delay(Duration::from_secs(5)),
            )
            .mount(&server)
            .await;

        let client = test_client(&server, Duration::from_millis(20));
        let start = tokio::time::Instant::now();
        let err = client
            .wait_for_otp(Duration::from_millis(300))
            .await
            .expect_err("stalled Upstash server must abort at deadline");
        let elapsed = start.elapsed();

        assert!(
            elapsed < Duration::from_secs(1),
            "expected timeout < 1s, took {elapsed:?}"
        );
        assert!(matches!(
            err,
            FindeksError::OtpTimeout {
                provider: "Upstash",
                ..
            }
        ));
        assert!(err.to_string().contains("300ms"), "got: {err}");
        assert!(!err.to_string().contains("within 0 seconds"));
    }

    #[tokio::test]
    async fn wait_for_otp_fails_fast_on_200_error_field() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/get/findeks_otp"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({ "error": "ERR wrong number of arguments" })),
            )
            .expect(1)
            .mount(&server)
            .await;

        let client = UpstashClient::new(format!("{}/", server.uri()), "secret-token", Duration::from_millis(10))
            .expect("UpstashClient::new on loopback should succeed");
        let err = client
            .wait_for_otp(Duration::from_secs(2))
            .await
            .expect_err("200 OK with error field must fail fast");
        match err {
            FindeksError::Upstash { status, message } => {
                assert_eq!(status, Some(200));
                assert!(message.contains("ERR wrong number of arguments"));
            }
            other => panic!("unexpected error: {other:?}"),
        }
    }

    #[test]
    fn debug_redacts_token_and_new_trims_trailing_slash() {
        let client = UpstashClient::new("http://127.0.0.1:9999///", "super-secret-upstash-tok", Duration::from_secs(5))
            .expect("loopback client");
        assert_eq!(client.base_url, "http://127.0.0.1:9999");
        let dbg = format!("{client:?}");
        assert!(!dbg.contains("super-secret-upstash-tok"));
        assert!(dbg.contains("[REDACTED]"));
    }
}
