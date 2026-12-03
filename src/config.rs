use std::fmt;
use std::path::PathBuf;

use crate::browser::Selector;
use crate::error::{FindeksError, Result};

pub const DEFAULT_LOGIN_URL: &str = "https://isube.findeks.com/ers/login.xhtml";
pub const DEFAULT_OTP_TIMEOUT_MS: u64 = 180_000;
pub const DEFAULT_OTP_POLL_INTERVAL_MS: u64 = 5_000;
pub const DEFAULT_WEBHOOK_HOST: &str = "0.0.0.0";
pub const DEFAULT_WEBHOOK_PORT: u16 = 3_000;
pub const DEFAULT_CRON_SCHEDULE: &str = "0 0 9 * * Tue";
pub const DEFAULT_RESULTS_FILE: &str = "./data/results.json";
pub const DEFAULT_SERVERLESS_ERROR_SHOTS_DIR: &str = "./errorShots";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunMode {
    Serverless,
    LocalServer,
}

#[derive(Clone)]
pub struct Config {
    pub mode: RunMode,
    pub tc_id: String,
    pub password: String,
    pub login_url: String,
    pub upstash_url: Option<String>,
    pub upstash_token: Option<String>,
    pub otp_timeout_ms: u64,
    pub otp_poll_interval_ms: u64,
    pub webhook_host: String,
    pub webhook_port: u16,
    pub cron_schedule: String,
    pub results_file: PathBuf,
    pub error_shots_dir: PathBuf,
    pub webdriver_url: Option<String>,
    pub headless: bool,
    pub score_selectors: Vec<Selector>,
    pub score_label_selectors: Vec<Selector>,
    pub proceed_selectors: Vec<Selector>,
}

impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Config")
            .field("mode", &self.mode)
            .field("tc_id", &self.tc_id)
            .field("password", &"[REDACTED]")
            .field("login_url", &self.login_url)
            .field("upstash_url", &self.upstash_url)
            .field(
                "upstash_token",
                &self.upstash_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("otp_timeout_ms", &self.otp_timeout_ms)
            .field("otp_poll_interval_ms", &self.otp_poll_interval_ms)
            .field("webhook_host", &self.webhook_host)
            .field("webhook_port", &self.webhook_port)
            .field("cron_schedule", &self.cron_schedule)
            .field("results_file", &self.results_file)
            .field("error_shots_dir", &self.error_shots_dir)
            .field("webdriver_url", &self.webdriver_url)
            .field("headless", &self.headless)
            .field("score_selectors", &self.score_selectors)
            .field("score_label_selectors", &self.score_label_selectors)
            .field("proceed_selectors", &self.proceed_selectors)
            .finish()
    }
}

impl Config {
    pub fn from_env(mode: RunMode) -> Result<Self> {
        dotenvy::dotenv().ok();
        Self::from_lookup(mode, |key| std::env::var(key).ok())
    }

    pub fn from_lookup<F>(mode: RunMode, mut lookup: F) -> Result<Self>
    where
        F: FnMut(&str) -> Option<String>,
    {
        let tc_id = lookup_trimmed_non_empty(&mut lookup, "FINDEKS_TC")
            .or_else(|| lookup_trimmed_non_empty(&mut lookup, "FINDEKS_TC_ID"))
            .ok_or_else(|| {
                FindeksError::Config(
                    "Missing required credential: FINDEKS_TC (or FINDEKS_TC_ID)".to_string(),
                )
            })?;

        let password = lookup("FINDEKS_PASSWORD")
            .filter(|v| !v.trim().is_empty())
            .ok_or_else(|| {
                FindeksError::Config("Missing required credential: FINDEKS_PASSWORD".to_string())
            })?;

        let login_url = lookup_trimmed_non_empty(&mut lookup, "FINDEKS_LOGIN_URL")
            .unwrap_or_else(|| DEFAULT_LOGIN_URL.to_string());
        validate_http_url("FINDEKS_LOGIN_URL", &login_url)?;

        let upstash_url = lookup_trimmed_non_empty(&mut lookup, "UPSTASH_URL")
            .map(|url| url.trim_end_matches('/').to_string())
            .filter(|url| !url.is_empty());
        if let Some(ref url) = upstash_url {
            validate_http_url("UPSTASH_URL", url)?;
        }

        let upstash_token = lookup_trimmed_non_empty(&mut lookup, "UPSTASH_TOKEN");

        if mode == RunMode::Serverless {
            if upstash_url.is_none() {
                return Err(FindeksError::Config(
                    "UPSTASH_URL is required in Serverless mode".to_string(),
                ));
            }
            if upstash_token.is_none() {
                return Err(FindeksError::Config(
                    "UPSTASH_TOKEN is required in Serverless mode".to_string(),
                ));
            }
        }

        let otp_timeout_ms = parse_positive_u64(
            lookup_trimmed_non_empty(&mut lookup, "OTP_TIMEOUT_MS").as_deref(),
            "OTP_TIMEOUT_MS",
            DEFAULT_OTP_TIMEOUT_MS,
        )?;

        let otp_poll_interval_ms = parse_positive_u64(
            lookup_trimmed_non_empty(&mut lookup, "OTP_POLL_INTERVAL_MS").as_deref(),
            "OTP_POLL_INTERVAL_MS",
            DEFAULT_OTP_POLL_INTERVAL_MS,
        )?;

        let webhook_host = lookup_trimmed_non_empty(&mut lookup, "WEBHOOK_HOST")
            .unwrap_or_else(|| DEFAULT_WEBHOOK_HOST.to_string());

        let webhook_port = match lookup_trimmed_non_empty(&mut lookup, "WEBHOOK_PORT") {
            Some(raw) => raw.parse::<u16>().map_err(|e| {
                FindeksError::Config(format!("Invalid WEBHOOK_PORT '{raw}': {e}"))
            })?,
            None => DEFAULT_WEBHOOK_PORT,
        };

        let cron_schedule = lookup_trimmed_non_empty(&mut lookup, "CRON_SCHEDULE")
            .unwrap_or_else(|| DEFAULT_CRON_SCHEDULE.to_string());

        let results_file = lookup_trimmed_non_empty(&mut lookup, "RESULTS_FILE")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_RESULTS_FILE));

        let error_shots_dir = match lookup_trimmed_non_empty(&mut lookup, "ERROR_SHOTS_DIR") {
            Some(dir) => PathBuf::from(dir),
            None => match mode {
                RunMode::Serverless => PathBuf::from(DEFAULT_SERVERLESS_ERROR_SHOTS_DIR),
                RunMode::LocalServer => results_file
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .map(|p| p.join("screenshots"))
                    .unwrap_or_else(|| PathBuf::from("./screenshots")),
            },
        };

        let webdriver_url = lookup_trimmed_non_empty(&mut lookup, "WEBDRIVER_URL")
            .map(|url| url.trim_end_matches('/').to_string())
            .filter(|url| !url.is_empty());
        if let Some(ref url) = webdriver_url {
            validate_http_url("WEBDRIVER_URL", url)?;
        }

        let headless = match lookup_trimmed_non_empty(&mut lookup, "HEADLESS") {
            Some(raw) => parse_bool(&raw, "HEADLESS")?,
            None => true,
        };

        let score_selectors = parse_selector_list(
            lookup("FINDEKS_SCORE_SELECTORS").as_deref(),
            default_score_selectors(),
        )?;

        let score_label_selectors = parse_selector_list(
            lookup("FINDEKS_SCORE_LABEL_SELECTORS").as_deref(),
            default_score_label_selectors(),
        )?;

        let proceed_selectors = parse_selector_list(
            lookup("FINDEKS_PROCEED_SELECTORS").as_deref(),
            default_proceed_selectors(),
        )?;

        Ok(Self {
            mode,
            tc_id,
            password,
            login_url,
            upstash_url,
            upstash_token,
            otp_timeout_ms,
            otp_poll_interval_ms,
            webhook_host,
            webhook_port,
            cron_schedule,
            results_file,
            error_shots_dir,
            webdriver_url,
            headless,
            score_selectors,
            score_label_selectors,
            proceed_selectors,
        })
    }
}

pub fn default_score_selectors() -> Vec<Selector> {
    vec![
        Selector::Css(r#"[class*="scoreValue"]"#.to_string()),
        Selector::Css(r#"[class*="score-value"]"#.to_string()),
        Selector::Css(".findeks-score-value".to_string()),
        Selector::Css(r#"[class*="findeksScore"]"#.to_string()),
        Selector::Css(".score-number".to_string()),
        Selector::Css(
            r#"span[class*="score"]:not([class*="label"]):not([class*="category"])"#.to_string(),
        ),
    ]
}

pub fn default_score_label_selectors() -> Vec<Selector> {
    vec![
        Selector::Css(r#"[class*="score-label"]"#.to_string()),
        Selector::Css(r#"[class*="scoreLabel"]"#.to_string()),
        Selector::Css(r#"[class*="score-category"]"#.to_string()),
        Selector::Css(".score-rating".to_string()),
    ]
}

pub fn default_proceed_selectors() -> Vec<Selector> {
    vec![
        Selector::Css("button#devamBtn2".to_string()),
        Selector::XPath("//button[contains(normalize-space(.), 'Devam')]".to_string()),
        Selector::Css(r#"button[id*="odemeButton"]"#.to_string()),
        Selector::XPath(
            "//button[contains(normalize-space(.), 'Ödemeyi Gerçekleştir')]".to_string(),
        ),
    ]
}

fn lookup_trimmed_non_empty<F>(lookup: &mut F, key: &str) -> Option<String>
where
    F: FnMut(&str) -> Option<String>,
{
    lookup(key)
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

pub(crate) fn is_loopback_url(url: &str) -> bool {
    let after_scheme = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
    let authority = after_scheme.split(['/', '?', '#']).next().unwrap_or("");
    let host_part = authority.rsplit('@').next().unwrap_or(authority);
    let host = if let Some(rest) = host_part.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else if host_part.eq_ignore_ascii_case("::1") {
        "::1"
    } else {
        host_part.split(':').next().unwrap_or("")
    };
    matches!(
        host.to_ascii_lowercase().as_str(),
        "127.0.0.1" | "localhost" | "::1"
    )
}

fn validate_http_url(name: &str, url: &str) -> Result<()> {
    let after_scheme = if url
        .get(..7)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("http://"))
    {
        &url[7..]
    } else if url
        .get(..8)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("https://"))
    {
        &url[8..]
    } else {
        return Err(FindeksError::Config(format!(
            "{name} must start with http:// or https:// (got '{url}')"
        )));
    };

    let authority = after_scheme.split(['/', '?', '#']).next().unwrap_or("");
    let host_part = authority.rsplit('@').next().unwrap_or(authority);
    let (host, port_str) = if let Some(rest) = host_part.strip_prefix('[') {
        let Some((inner, after_bracket)) = rest.split_once(']') else {
            return Err(FindeksError::Config(format!(
                "{name} has an unclosed IPv6 host bracket (got '{url}')"
            )));
        };
        if after_bracket.is_empty() {
            (inner, None)
        } else if let Some(port) = after_bracket.strip_prefix(':') {
            (inner, Some(port))
        } else {
            return Err(FindeksError::Config(format!(
                "{name} has an invalid host (got '{url}')"
            )));
        }
    } else if let Some((h, p)) = host_part.split_once(':') {
        (h, Some(p))
    } else {
        (host_part, None)
    };

    if host.is_empty() || host.chars().any(char::is_whitespace) {
        return Err(FindeksError::Config(format!(
            "{name} must include a valid host (got '{url}')"
        )));
    }

    if let Some(raw_port) = port_str {
        if raw_port.is_empty() || !raw_port.chars().all(|c| c.is_ascii_digit()) {
            return Err(FindeksError::Config(format!(
                "{name} has an invalid port '{raw_port}' (got '{url}')"
            )));
        }
        let port = raw_port.parse::<u16>().map_err(|_| {
            FindeksError::Config(format!(
                "{name} has an out-of-range port '{raw_port}' (got '{url}')"
            ))
        })?;
        if port == 0 {
            return Err(FindeksError::Config(format!(
                "{name} port must be between 1 and 65535 (got '{url}')"
            )));
        }
    }
    Ok(())
}

fn parse_positive_u64(raw: Option<&str>, name: &str, default: u64) -> Result<u64> {
    match raw {
        None => Ok(default),
        Some(s) => {
            let val = s.parse::<u64>().map_err(|e| {
                FindeksError::Config(format!("Invalid {name} '{s}': {e}"))
            })?;
            if val == 0 {
                return Err(FindeksError::Config(format!(
                    "{name} must be greater than 0"
                )));
            }
            Ok(val)
        }
    }
}

fn parse_bool(raw: &str, name: &str) -> Result<bool> {
    match raw.to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" => Ok(true),
        "false" | "0" | "no" => Ok(false),
        _ => Err(FindeksError::Config(format!(
            "Invalid boolean for {name}: '{raw}'"
        ))),
    }
}

fn parse_selector_list(raw: Option<&str>, defaults: Vec<Selector>) -> Result<Vec<Selector>> {
    let Some(raw_str) = raw else {
        return Ok(defaults);
    };

    let mut raw_tokens = Vec::new();
    let mut start = 0usize;
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;

    for (idx, ch) in raw_str.char_indices() {
        if let Some(active_quote) = quote {
            if escaped {
                escaped = false;
                continue;
            }
            if ch == '\\' {
                escaped = true;
                continue;
            }
            if ch == active_quote {
                quote = None;
            }
            continue;
        }

        match ch {
            '\'' | '"' => quote = Some(ch),
            '(' => paren_depth += 1,
            ')' => {
                if paren_depth == 0 {
                    return Err(FindeksError::Config(format!(
                        "Unbalanced ')' in selector list: '{raw_str}'"
                    )));
                }
                paren_depth -= 1;
            }
            '[' => bracket_depth += 1,
            ']' => {
                if bracket_depth == 0 {
                    return Err(FindeksError::Config(format!(
                        "Unbalanced ']' in selector list: '{raw_str}'"
                    )));
                }
                bracket_depth -= 1;
            }
            ',' if paren_depth == 0 && bracket_depth == 0 => {
                raw_tokens.push(&raw_str[start..idx]);
                start = idx + ch.len_utf8();
            }
            _ => {}
        }
    }

    if quote.is_some() {
        return Err(FindeksError::Config(format!(
            "Unbalanced quote in selector list: '{raw_str}'"
        )));
    }
    if paren_depth != 0 {
        return Err(FindeksError::Config(format!(
            "Unbalanced parentheses in selector list: '{raw_str}'"
        )));
    }
    if bracket_depth != 0 {
        return Err(FindeksError::Config(format!(
            "Unbalanced brackets in selector list: '{raw_str}'"
        )));
    }

    raw_tokens.push(&raw_str[start..]);

    let tokens: Vec<&str> = raw_tokens
        .into_iter()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if tokens.is_empty() {
        return Ok(defaults);
    }
    tokens.into_iter().map(Selector::parse).collect()
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn lookup_from(pairs: &[(&str, &str)]) -> impl FnMut(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();
        move |key| map.get(key).cloned()
    }

    #[test]
    fn tc_precedence_and_fallback() {
        let cfg = Config::from_lookup(
            RunMode::LocalServer,
            lookup_from(&[
                ("FINDEKS_TC", "11111111111"),
                ("FINDEKS_TC_ID", "22222222222"),
                ("FINDEKS_PASSWORD", "secret"),
            ]),
        )
        .expect("FINDEKS_TC should take precedence");
        assert_eq!(cfg.tc_id, "11111111111");

        let cfg_fallback = Config::from_lookup(
            RunMode::LocalServer,
            lookup_from(&[
                ("FINDEKS_TC", "   "),
                ("FINDEKS_TC_ID", "22222222222"),
                ("FINDEKS_PASSWORD", "secret"),
            ]),
        )
        .expect("empty FINDEKS_TC should fall back to FINDEKS_TC_ID");
        assert_eq!(cfg_fallback.tc_id, "22222222222");

        let err = Config::from_lookup(
            RunMode::LocalServer,
            lookup_from(&[("FINDEKS_PASSWORD", "secret")]),
        )
        .expect_err("missing both TC vars must fail");
        assert!(matches!(err, FindeksError::Config(_)));
    }

    #[test]
    fn mode_upstash_validation() {
        let missing_url = Config::from_lookup(
            RunMode::Serverless,
            lookup_from(&[
                ("FINDEKS_TC", "11111111111"),
                ("FINDEKS_PASSWORD", "secret"),
                ("UPSTASH_TOKEN", "tok"),
            ]),
        )
        .expect_err("Serverless must reject missing UPSTASH_URL");
        assert!(matches!(missing_url, FindeksError::Config(_)));

        let missing_token = Config::from_lookup(
            RunMode::Serverless,
            lookup_from(&[
                ("FINDEKS_TC", "11111111111"),
                ("FINDEKS_PASSWORD", "secret"),
                ("UPSTASH_URL", "https://abc.upstash.io"),
            ]),
        )
        .expect_err("Serverless must reject missing UPSTASH_TOKEN");
        assert!(matches!(missing_token, FindeksError::Config(_)));

        let local_ok = Config::from_lookup(
            RunMode::LocalServer,
            lookup_from(&[
                ("FINDEKS_TC_ID", "11111111111"),
                ("FINDEKS_PASSWORD", "secret"),
            ]),
        )
        .expect("LocalServer must succeed without Upstash vars");
        assert!(local_ok.upstash_url.is_none());
        assert!(local_ok.upstash_token.is_none());
    }

    #[test]
    fn upstash_url_slash_trim() {
        let cfg = Config::from_lookup(
            RunMode::Serverless,
            lookup_from(&[
                ("FINDEKS_TC", "11111111111"),
                ("FINDEKS_PASSWORD", "secret"),
                ("UPSTASH_URL", "https://abc.upstash.io///"),
                ("UPSTASH_TOKEN", "tok"),
                ("WEBDRIVER_URL", "http://127.0.0.1:9515/"),
            ]),
        )
        .expect("valid config");
        assert_eq!(cfg.upstash_url.as_deref(), Some("https://abc.upstash.io"));
        assert_eq!(cfg.webdriver_url.as_deref(), Some("http://127.0.0.1:9515"));
    }

    #[test]
    fn defaults_and_error_shots_dir() {
        let serverless = Config::from_lookup(
            RunMode::Serverless,
            lookup_from(&[
                ("FINDEKS_TC", "11111111111"),
                ("FINDEKS_PASSWORD", "secret"),
                ("UPSTASH_URL", "https://abc.upstash.io"),
                ("UPSTASH_TOKEN", "tok"),
            ]),
        )
        .expect("valid serverless defaults");
        assert_eq!(serverless.login_url, DEFAULT_LOGIN_URL);
        assert_eq!(serverless.otp_timeout_ms, 180_000);
        assert_eq!(serverless.otp_poll_interval_ms, 5_000);
        assert_eq!(serverless.webhook_host, "0.0.0.0");
        assert_eq!(serverless.webhook_port, 3000);
        assert_eq!(serverless.cron_schedule, "0 0 9 * * Tue");
        assert_eq!(serverless.results_file, PathBuf::from("./data/results.json"));
        assert_eq!(serverless.error_shots_dir, PathBuf::from("./errorShots"));
        assert!(serverless.headless);
        assert_eq!(serverless.score_selectors.len(), 6);
        assert_eq!(serverless.score_label_selectors.len(), 4);
        assert_eq!(serverless.proceed_selectors.len(), 4);

        let local = Config::from_lookup(
            RunMode::LocalServer,
            lookup_from(&[
                ("FINDEKS_TC", "11111111111"),
                ("FINDEKS_PASSWORD", "secret"),
                ("RESULTS_FILE", "/var/lib/findeks/out.json"),
            ]),
        )
        .expect("valid local defaults");
        assert_eq!(
            local.error_shots_dir,
            PathBuf::from("/var/lib/findeks").join("screenshots")
        );

        let explicit = Config::from_lookup(
            RunMode::LocalServer,
            lookup_from(&[
                ("FINDEKS_TC", "11111111111"),
                ("FINDEKS_PASSWORD", "secret"),
                ("ERROR_SHOTS_DIR", "./custom_shots"),
            ]),
        )
        .expect("explicit override");
        assert_eq!(explicit.error_shots_dir, PathBuf::from("./custom_shots"));
    }

    #[test]
    fn invalid_numeric_and_bool_values() {
        for (key, val) in [
            ("OTP_TIMEOUT_MS", "0"),
            ("OTP_TIMEOUT_MS", "abc"),
            ("OTP_POLL_INTERVAL_MS", "0"),
            ("WEBHOOK_PORT", "70000"),
            ("HEADLESS", "maybe"),
            ("FINDEKS_LOGIN_URL", "ftp://findeks.com"),
            ("UPSTASH_URL", "not-a-url"),
            ("WEBDRIVER_URL", "ws://127.0.0.1:9515"),
        ] {
            let mut pairs = vec![
                ("FINDEKS_TC", "11111111111"),
                ("FINDEKS_PASSWORD", "secret"),
            ];
            if key != "UPSTASH_URL" {
                pairs.push(("UPSTASH_URL", "https://abc.upstash.io"));
            }
            pairs.push(("UPSTASH_TOKEN", "tok"));
            pairs.push((key, val));
            let err = Config::from_lookup(RunMode::Serverless, lookup_from(&pairs))
                .expect_err(&format!("expected error for {key}={val}"));
            assert!(matches!(err, FindeksError::Config(_)));
        }

        let zero_port = Config::from_lookup(
            RunMode::LocalServer,
            lookup_from(&[
                ("FINDEKS_TC", "11111111111"),
                ("FINDEKS_PASSWORD", "secret"),
                ("WEBHOOK_PORT", "0"),
                ("HEADLESS", "false"),
            ]),
        )
        .expect("WEBHOOK_PORT=0 and HEADLESS=false must be valid");
        assert_eq!(zero_port.webhook_port, 0);
        assert!(!zero_port.headless);
    }

    #[test]
    fn selector_override_parsing() {
        let cfg = Config::from_lookup(
            RunMode::LocalServer,
            lookup_from(&[
                ("FINDEKS_TC", "11111111111"),
                ("FINDEKS_PASSWORD", "secret"),
                (
                    "FINDEKS_SCORE_SELECTORS",
                    " .custom-score , , //div[@id='score'] , xpath: //span[@class='val'] ",
                ),
                ("FINDEKS_SCORE_LABEL_SELECTORS", " , , "),
            ]),
        )
        .expect("valid selector overrides");

        assert_eq!(
            cfg.score_selectors,
            vec![
                Selector::Css(".custom-score".to_string()),
                Selector::XPath("//div[@id='score']".to_string()),
                Selector::XPath("//span[@class='val']".to_string()),
            ]
        );
        assert_eq!(cfg.score_label_selectors, default_score_label_selectors());

        let err = Config::from_lookup(
            RunMode::LocalServer,
            lookup_from(&[
                ("FINDEKS_TC", "11111111111"),
                ("FINDEKS_PASSWORD", "secret"),
                ("FINDEKS_PROCEED_SELECTORS", "xpath:   "),
            ]),
        )
        .expect_err("empty xpath: must fail");
        assert!(matches!(err, FindeksError::Config(_)));
    }

    #[test]
    fn debug_redacts_secrets_and_validates_password_and_urls() {
        let cfg = Config::from_lookup(
            RunMode::Serverless,
            lookup_from(&[
                ("FINDEKS_TC", "11111111111"),
                ("FINDEKS_PASSWORD", "  my-raw-pass  "),
                ("UPSTASH_URL", "http://[::1]:8080/"),
                ("UPSTASH_TOKEN", "top-secret-token"),
                ("FINDEKS_LOGIN_URL", "http://localhost:9000/login"),
            ]),
        )
        .expect("valid config with raw password and ipv6 loopback");

        assert_eq!(cfg.password, "  my-raw-pass  ");
        assert_eq!(cfg.upstash_url.as_deref(), Some("http://[::1]:8080"));
        let dbg = format!("{cfg:?}");
        assert!(!dbg.contains("my-raw-pass"));
        assert!(!dbg.contains("top-secret-token"));
        assert!(dbg.contains("[REDACTED]"));

        let blank_pw = Config::from_lookup(
            RunMode::LocalServer,
            lookup_from(&[
                ("FINDEKS_TC", "11111111111"),
                ("FINDEKS_PASSWORD", "   \t\n "),
            ]),
        )
        .expect_err("whitespace-only password must fail");
        assert!(matches!(blank_pw, FindeksError::Config(_)));

        for bad_url in [
            "https://",
            "http://",
            "https:///path",
            "http://:8080",
            "http://[]",
            "http://[::1",
            "http://host name/login",
        ] {
            let err = Config::from_lookup(
                RunMode::LocalServer,
                lookup_from(&[
                    ("FINDEKS_TC", "11111111111"),
                    ("FINDEKS_PASSWORD", "secret"),
                    ("FINDEKS_LOGIN_URL", bad_url),
                ]),
            )
            .expect_err(&format!("expected error for FINDEKS_LOGIN_URL={bad_url}"));
            assert!(matches!(err, FindeksError::Config(_)));
        }

        assert!(is_loopback_url("http://127.0.0.1:8080"));
        assert!(is_loopback_url("http://localhost:3000"));
        assert!(is_loopback_url("http://[::1]:8080"));
        assert!(is_loopback_url("http://::1/"));
        assert!(!is_loopback_url("https://abc.upstash.io"));
    }

    #[test]
    fn selector_list_preserves_xpath_and_quoted_commas_and_rejects_unbalanced() {
        let env_example = r#"button#devamBtn2,xpath://button[contains(normalize-space(.), 'Devam')],button[id*="odemeButton"]"#;
        let parsed = parse_selector_list(Some(env_example), vec![]).expect("env.example:44");
        assert_eq!(
            parsed,
            vec![
                Selector::Css("button#devamBtn2".to_string()),
                Selector::XPath("//button[contains(normalize-space(.), 'Devam')]".to_string()),
                Selector::Css(r#"button[id*="odemeButton"]"#.to_string()),
            ]
        );

        let quoted =
            r#"a[title="a,b"],xpath://button[contains(., 'a,b')],span[data-x="escaped\"q,c"]"#;
        let parsed_quoted = parse_selector_list(Some(quoted), vec![]).expect("quoted commas");
        assert_eq!(
            parsed_quoted,
            vec![
                Selector::Css(r#"a[title="a,b"]"#.to_string()),
                Selector::XPath("//button[contains(., 'a,b')]".to_string()),
                Selector::Css(r#"span[data-x="escaped\"q,c"]"#.to_string()),
            ]
        );

        // Parentheses inside quotes do not break paren balancing
        let paren_in_quote = r#"a[title="foo)"],div.ok"#;
        assert_eq!(
            parse_selector_list(Some(paren_in_quote), vec![]).unwrap(),
            vec![
                Selector::Css(r#"a[title="foo)"]"#.to_string()),
                Selector::Css("div.ok".to_string()),
            ]
        );

        for bad in [
            r#"a[title="unclosed]"#,
            "xpath://button[contains(., 'Devam']",
            "xpath://button[contains(., 'Devam')",
            "div)",
            "div]",
            r#"a[title="escaped\"]"#,
        ] {
            let err = parse_selector_list(Some(bad), vec![])
                .expect_err(&format!("expected error for unbalanced selector '{bad}'"));
            assert!(matches!(err, FindeksError::Config(_)));
        }
    }

    #[test]
    fn validate_http_url_case_insensitive_scheme_and_port_bounds() {
        let cfg = Config::from_lookup(
            RunMode::Serverless,
            lookup_from(&[
                ("FINDEKS_TC", "11111111111"),
                ("FINDEKS_PASSWORD", "secret"),
                ("FINDEKS_LOGIN_URL", "HTTPS://isube.findeks.com/ers/login.xhtml"),
                ("UPSTASH_URL", "HTTP://[::1]:8080/"),
                ("UPSTASH_TOKEN", "tok"),
                ("WEBDRIVER_URL", "Http://127.0.0.1:9515/"),
            ]),
        )
        .expect("case-insensitive schemes and valid ports must pass");
        assert_eq!(
            cfg.login_url,
            "HTTPS://isube.findeks.com/ers/login.xhtml"
        );
        assert_eq!(cfg.upstash_url.as_deref(), Some("HTTP://[::1]:8080"));
        assert_eq!(cfg.webdriver_url.as_deref(), Some("Http://127.0.0.1:9515"));

        for bad_port_url in [
            "http://127.0.0.1:notaport",
            "http://127.0.0.1:70000",
            "http://127.0.0.1:0",
            "http://127.0.0.1:",
            "http://[::1]:notaport",
            "http://[::1]:70000",
            "http://[::1]:0",
            "http://example.com:+80/path",
        ] {
            let err = validate_http_url("TEST_URL", bad_port_url)
                .expect_err(&format!("expected invalid port rejection for '{bad_port_url}'"));
            assert!(matches!(err, FindeksError::Config(_)));
        }
    }
}
