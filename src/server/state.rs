use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::watch;
use tokio::time::Instant;

use crate::error::{FindeksError, Result};
use crate::otp::{BoxFuture, OtpProvider};

#[derive(Debug, Default)]
struct OtpState {
    last_otp: Option<String>,
    seq: u64,
    run_min_seq: u64,
    pending_otp: Option<(u64, String)>,
}

#[derive(Debug)]
struct OtpHubInner {
    state: Mutex<OtpState>,
    watch_tx: watch::Sender<u64>,
}

#[derive(Clone, Debug)]
pub struct OtpHub {
    inner: Arc<OtpHubInner>,
}

impl Default for OtpHub {
    fn default() -> Self {
        Self::new()
    }
}

impl OtpHub {
    pub fn new() -> Self {
        let (watch_tx, _) = watch::channel(0u64);
        Self {
            inner: Arc::new(OtpHubInner {
                state: Mutex::new(OtpState::default()),
                watch_tx,
            }),
        }
    }

    pub fn prepare_run(&self) {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        state.run_min_seq = state.seq;
        state.pending_otp = None;
    }

    pub fn publish_otp(&self, otp: String) {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        state.last_otp = Some(otp.clone());
        state.seq += 1;
        let seq = state.seq;
        state.pending_otp = Some((seq, otp));
        let _ = self.inner.watch_tx.send(seq);
    }

    pub fn consume_last_otp(&self) -> Option<String> {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        state.last_otp.take()
    }

    pub async fn wait_for_otp(&self, timeout: Duration) -> Result<String> {
        let mut rx = self.inner.watch_tx.subscribe();

        if let Some(otp) = self.take_valid_pending_otp() {
            return Ok(otp);
        }

        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(FindeksError::OtpTimeout {
                    provider: "Webhook",
                    timeout,
                });
            }

            match tokio::time::timeout(remaining, rx.changed()).await {
                Ok(Ok(())) => {
                    if let Some(otp) = self.take_valid_pending_otp() {
                        return Ok(otp);
                    }
                }
                Ok(Err(_closed)) => {
                    return Err(FindeksError::Server(
                        "OTP watch channel closed unexpectedly".to_string(),
                    ));
                }
                Err(_elapsed) => {
                    return Err(FindeksError::OtpTimeout {
                        provider: "Webhook",
                        timeout,
                    });
                }
            }
        }
    }

    fn take_valid_pending_otp(&self) -> Option<String> {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        match state.pending_otp.as_ref() {
            Some((seq, _)) if *seq > state.run_min_seq => {
                state.pending_otp.take().map(|(_, otp)| otp)
            }
            Some(_) => {
                state.pending_otp = None;
                None
            }
            None => None,
        }
    }
}

impl OtpProvider for OtpHub {
    fn prepare(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            self.prepare_run();
            Ok(())
        })
    }

    fn wait_for_otp(&self, timeout: Duration) -> BoxFuture<'_, Result<String>> {
        Box::pin(self.wait_for_otp(timeout))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn pre_wait_otp_after_prepare_is_not_dropped() {
        let hub = OtpHub::new();
        hub.prepare_run();
        hub.publish_otp("123456".to_string());

        let otp = hub
            .wait_for_otp(Duration::from_millis(200))
            .await
            .expect("OTP published after prepare_run must be received");
        assert_eq!(otp, "123456");
    }

    #[tokio::test]
    async fn stale_pre_run_otp_is_discarded_by_prepare() {
        let hub = OtpHub::new();
        hub.publish_otp("111111".to_string());
        hub.prepare_run();

        let err = hub
            .wait_for_otp(Duration::from_millis(50))
            .await
            .expect_err("stale OTP before prepare_run must time out");
        assert!(matches!(
            err,
            FindeksError::OtpTimeout {
                provider: "Webhook",
                ..
            }
        ));
        assert_eq!(
            err.to_string(),
            "[Webhook] OTP not received within 50ms. Aborting."
        );
        assert!(!err.to_string().contains("within 0 seconds"));
    }

    #[tokio::test]
    async fn concurrent_publish_wakes_waiter() {
        let hub = OtpHub::new();
        hub.prepare_run();

        let waiter_hub = hub.clone();
        let waiter =
            tokio::spawn(async move { waiter_hub.wait_for_otp(Duration::from_secs(2)).await });

        tokio::time::sleep(Duration::from_millis(25)).await;
        hub.publish_otp("654321".to_string());

        let otp = waiter
            .await
            .expect("join waiter")
            .expect("concurrent publish must wake waiter");
        assert_eq!(otp, "654321");
    }

    #[tokio::test]
    async fn consume_last_otp_is_independent_of_automation_waiter() {
        let hub = OtpHub::new();
        hub.prepare_run();
        hub.publish_otp("998877".to_string());

        // Polling /api/otp-status consumes last_otp once without stealing pending_otp.
        assert_eq!(hub.consume_last_otp().as_deref(), Some("998877"));
        assert_eq!(hub.consume_last_otp(), None);

        let otp = hub
            .wait_for_otp(Duration::from_millis(100))
            .await
            .expect("automation waiter must still receive OTP");
        assert_eq!(otp, "998877");
    }
}
