pub mod thirtyfour_driver;

use std::fmt;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::{FindeksError, Result};
use crate::otp::BoxFuture;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selector {
    Css(String),
    XPath(String),
}

impl Selector {
    pub fn parse(raw: &str) -> Result<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(FindeksError::Config("Selector cannot be empty".to_string()));
        }

        if let Some(prefix) = trimmed.get(..6) {
            if prefix.eq_ignore_ascii_case("xpath:") {
                let xpath = trimmed[6..].trim();
                if xpath.is_empty() {
                    return Err(FindeksError::Config(
                        "XPath selector after 'xpath:' cannot be empty".to_string(),
                    ));
                }
                return Ok(Self::XPath(xpath.to_string()));
            }
        }

        if trimmed.starts_with("//") || trimmed.starts_with("(//") {
            return Ok(Self::XPath(trimmed.to_string()));
        }

        Ok(Self::Css(trimmed.to_string()))
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::Css(s) | Self::XPath(s) => s,
        }
    }
}

impl fmt::Display for Selector {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DomDiagnostics {
    pub url: String,
    pub title: String,
    pub score_candidates: Vec<String>,
    pub canvas_elements: Vec<String>,
    pub has_non_zero_canvas: bool,
}

impl DomDiagnostics {
    pub fn summary(&self) -> String {
        let mut parts = vec![
            format!("url={}", self.url),
            format!("title={}", self.title),
            format!(
                "score_candidates({}): [{}]",
                self.score_candidates.len(),
                self.score_candidates.join("; ")
            ),
            format!(
                "canvas_elements({}): [{}]",
                self.canvas_elements.len(),
                self.canvas_elements.join("; ")
            ),
        ];
        if self.has_non_zero_canvas {
            parts.push("Possible <canvas>-rendered credit score detected".to_string());
        }
        parts.join(" | ")
    }
}

impl fmt::Display for DomDiagnostics {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.summary())
    }
}

pub trait BrowserSession: Send + Sync {
    fn goto(&self, url: &str) -> BoxFuture<'_, Result<()>>;
    fn inject_webdriver_stealth(&self) -> BoxFuture<'_, Result<()>>;
    fn current_url(&self) -> BoxFuture<'_, Result<String>>;
    fn page_title(&self) -> BoxFuture<'_, Result<String>>;
    fn wait_displayed(&self, selector: &Selector, timeout: Duration) -> BoxFuture<'_, Result<()>>;
    fn wait_clickable(&self, selector: &Selector, timeout: Duration) -> BoxFuture<'_, Result<()>>;
    fn wait_exists(&self, selector: &Selector, timeout: Duration) -> BoxFuture<'_, Result<()>>;
    fn clear_and_type(&self, selector: &Selector, value: &str) -> BoxFuture<'_, Result<()>>;
    fn click(&self, selector: &Selector) -> BoxFuture<'_, Result<()>>;
    fn js_click(&self, selector: &Selector) -> BoxFuture<'_, Result<()>>;
    fn try_find_first_text(
        &self,
        selectors: &[Selector],
        timeout: Duration,
    ) -> BoxFuture<'_, Result<Option<(String, String)>>>;
    fn wait_clickable_any(
        &self,
        selectors: &[Selector],
        timeout: Duration,
    ) -> BoxFuture<'_, Result<Selector>>;
    fn inspect_score_diagnostics(&self) -> BoxFuture<'_, Result<DomDiagnostics>>;
    fn screenshot_png(&self) -> BoxFuture<'_, Result<Vec<u8>>>;
    fn close(self: Box<Self>) -> BoxFuture<'static, Result<()>>;
}
