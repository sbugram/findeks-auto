use std::future::Future;
use std::pin::Pin;
use std::sync::OnceLock;
use std::time::Duration;

use regex::Regex;

use crate::error::Result;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

static OTP_REGEX: OnceLock<Regex> = OnceLock::new();

/// Extracts the first standalone 6-digit OTP token from an SMS or Redis value.
pub fn extract_otp(text: &str) -> Option<String> {
    let regex = OTP_REGEX.get_or_init(|| Regex::new(r"\b\d{6}\b").expect("valid OTP regex"));
    regex.find(text).map(|m| m.as_str().to_string())
}

pub trait OtpProvider: Send + Sync {
    /// Prepares the provider before triggering an SMS OTP (e.g. clearing stale Redis keys).
    fn prepare(&self) -> BoxFuture<'_, Result<()>>;

    /// Waits up to `timeout` for a valid 6-digit OTP.
    fn wait_for_otp(&self, timeout: Duration) -> BoxFuture<'_, Result<String>>;
}

#[cfg(test)]
mod tests {
    use super::extract_otp;

    #[test]
    fn extracts_turkish_sms_otp() {
        assert_eq!(
            extract_otp("Giriş için şifreniz: 123456 B001").as_deref(),
            Some("123456")
        );
        assert_eq!(
            extract_otp("Şifreniz: 987654.").as_deref(),
            Some("987654")
        );
        assert_eq!(extract_otp("654321").as_deref(), Some("654321"));
    }

    #[test]
    fn rejects_consumed_and_invalid_digit_lengths() {
        assert_eq!(extract_otp("consumed"), None);
        assert_eq!(extract_otp(""), None);
        assert_eq!(extract_otp("   "), None);
        assert_eq!(extract_otp("12345"), None);
        assert_eq!(extract_otp("1234567"), None);
        assert_eq!(extract_otp("abc123456def"), None);
    }

    #[test]
    fn returns_first_match_on_multiple() {
        assert_eq!(
            extract_otp("Kod: 111222 Ref: 333444").as_deref(),
            Some("111222")
        );
    }
}
