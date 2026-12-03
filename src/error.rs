use std::path::PathBuf;
use std::time::Duration;

use thiserror::Error;

pub type Result<T> = std::result::Result<T, FindeksError>;

pub(crate) fn format_timeout_duration(timeout: Duration) -> String {
    let ms = timeout.as_millis();
    if ms < 1_000 {
        format!("{ms}ms")
    } else if ms.is_multiple_of(1_000) {
        format!("{} seconds", ms / 1_000)
    } else {
        let formatted = format!("{:.3}", timeout.as_secs_f64());
        let trimmed = formatted.trim_end_matches('0').trim_end_matches('.');
        format!("{trimmed} seconds")
    }
}

#[derive(Debug, Error)]
pub enum FindeksError {
    #[error("Configuration error: {0}")]
    Config(String),

    #[error("{message}")]
    Upstash {
        status: Option<u16>,
        message: String,
    },

    #[error("Browser error: {0}")]
    Browser(String),

    #[error(
        "[{provider}] OTP not received within {}. Aborting.",
        format_timeout_duration(*timeout)
    )]
    OtpTimeout {
        provider: &'static str,
        timeout: Duration,
    },

    #[error("Credit score could not be retrieved (screenshot: {screenshot_path:?}): {diagnostics}")]
    ScoreNotFound {
        diagnostics: String,
        screenshot_path: Option<PathBuf>,
    },

    #[error("Automation failed at step '{step}': {detail}")]
    AutomationStep {
        step: &'static str,
        detail: String,
    },

    #[error("Server error: {0}")]
    Server(String),

    #[error("Persistence error: {0}")]
    Persistence(String),

    #[error("Cron schedule error: {0}")]
    Cron(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn otp_timeout_formats_subsecond_fractional_and_whole_seconds() {
        let sub = FindeksError::OtpTimeout {
            provider: "Upstash",
            timeout: Duration::from_millis(600),
        };
        assert_eq!(
            sub.to_string(),
            "[Upstash] OTP not received within 600ms. Aborting."
        );
        assert!(!sub.to_string().contains("within 0 seconds"));

        let zero = FindeksError::OtpTimeout {
            provider: "Webhook",
            timeout: Duration::ZERO,
        };
        assert_eq!(
            zero.to_string(),
            "[Webhook] OTP not received within 0ms. Aborting."
        );

        let frac = FindeksError::OtpTimeout {
            provider: "Webhook",
            timeout: Duration::from_millis(1_500),
        };
        assert_eq!(
            frac.to_string(),
            "[Webhook] OTP not received within 1.5 seconds. Aborting."
        );

        let whole = FindeksError::OtpTimeout {
            provider: "Upstash",
            timeout: Duration::from_secs(180),
        };
        assert_eq!(
            whole.to_string(),
            "[Upstash] OTP not received within 180 seconds. Aborting."
        );
    }
}
