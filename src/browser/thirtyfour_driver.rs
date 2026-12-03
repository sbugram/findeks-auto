use std::time::Duration;

use serde::Deserialize;
use thirtyfour::prelude::*;
use thirtyfour::ChromeCapabilities;
use tokio::time::Instant;

use crate::browser::{BrowserSession, DomDiagnostics, Selector};
use crate::config::is_loopback_url;
use crate::error::{FindeksError, Result};
use crate::otp::BoxFuture;

pub const CHROME_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36";
const STEALTH_SCRIPT: &str = "Object.defineProperty(navigator, 'webdriver', { get: () => undefined });";
const POLL_INTERVAL: Duration = Duration::from_millis(250);

const DIAGNOSTIC_SCRIPT: &str = r#"
const scoreEls = Array.from(document.querySelectorAll('[class*="score"], [id*="score"], [class*="not"], [id*="not"]')).slice(0, 10);
const scoreCandidates = scoreEls.map(el => {
  const tag = (el.tagName || '').toLowerCase();
  const id = el.id ? '#' + el.id : '';
  const cls = typeof el.className === 'string' && el.className.trim()
    ? '.' + el.className.trim().split(/\s+/).slice(0, 2).join('.')
    : '';
  const txt = (el.innerText || '').trim().replace(/\s+/g, ' ').slice(0, 40);
  return `${tag}${id}${cls}: "${txt}"`;
});
const canvases = Array.from(document.querySelectorAll('canvas'));
let hasNonZeroCanvas = false;
const canvasElements = canvases.map(c => {
  const rect = c.getBoundingClientRect();
  const w = Math.round(rect.width || 0);
  const h = Math.round(rect.height || 0);
  if (w > 0 && h > 0) hasNonZeroCanvas = true;
  const id = c.id ? '#' + c.id : '';
  const cls = typeof c.className === 'string' && c.className.trim()
    ? '.' + c.className.trim().split(/\s+/).slice(0, 2).join('.')
    : '';
  return `canvas${id}${cls} (${w}x${h})`;
});
return { scoreCandidates, canvasElements, hasNonZeroCanvas };
"#;

impl From<WebDriverError> for FindeksError {
    fn from(err: WebDriverError) -> Self {
        Self::Browser(err.to_string())
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawDomDiag {
    #[serde(default)]
    score_candidates: Vec<String>,
    #[serde(default)]
    canvas_elements: Vec<String>,
    #[serde(default)]
    has_non_zero_canvas: bool,
}

pub fn build_chrome_capabilities(headless: bool) -> Result<ChromeCapabilities> {
    let mut caps = DesiredCapabilities::chrome();
    if headless {
        caps.add_arg("--headless=new")?;
    }
    for arg in [
        "--no-sandbox",
        "--disable-dev-shm-usage",
        "--disable-gpu",
        "--window-size=1920,1080",
        "--disable-blink-features=AutomationControlled",
        "--disable-extensions",
        "--disable-infobars",
        "--lang=tr-TR",
    ] {
        caps.add_arg(arg)?;
    }
    caps.add_arg(&format!("--user-agent={CHROME_USER_AGENT}"))?;
    caps.add_exclude_switch("enable-automation")?;
    Ok(caps)
}

fn to_by(selector: &Selector) -> By {
    match selector {
        Selector::Css(css) => By::Css(css.as_str()),
        Selector::XPath(xpath) => By::XPath(xpath.as_str()),
    }
}

pub struct ThirtyfourSession {
    driver: WebDriver,
}

impl ThirtyfourSession {
    pub async fn connect(webdriver_url: Option<&str>, headless: bool) -> Result<Self> {
        let caps = build_chrome_capabilities(headless)?;
        let driver = match webdriver_url {
            Some(url) => {
                if is_loopback_url(url) {
                    let client = reqwest::Client::builder()
                        .no_proxy()
                        .timeout(Duration::from_secs(120))
                        .build()
                        .map_err(|e| {
                            FindeksError::Browser(format!(
                                "Failed to build loopback WebDriver HTTP client: {e}"
                            ))
                        })?;
                    WebDriver::builder(url, caps).client(client).await?
                } else {
                    WebDriver::new(url, caps).await?
                }
            }
            None => WebDriver::managed(caps).await?,
        };

        if let Err(err) = driver
            .cdp()
            .page()
            .add_script_to_evaluate_on_new_document(STEALTH_SCRIPT)
            .await
        {
            tracing::debug!(
                "CDP add_script_to_evaluate_on_new_document skipped/unsupported: {err}"
            );
        }

        Ok(Self { driver })
    }
}

impl BrowserSession for ThirtyfourSession {
    fn goto(&self, url: &str) -> BoxFuture<'_, Result<()>> {
        let url = url.to_string();
        Box::pin(async move {
            self.driver.goto(&url).await?;
            Ok(())
        })
    }

    fn inject_webdriver_stealth(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            if let Err(err) = self
                .driver
                .cdp()
                .page()
                .add_script_to_evaluate_on_new_document(STEALTH_SCRIPT)
                .await
            {
                tracing::debug!("CDP stealth injection skipped/unsupported: {err}");
            }
            if let Err(err) = self.driver.execute(STEALTH_SCRIPT, Vec::new()).await {
                tracing::debug!("JS stealth fallback skipped/unsupported: {err}");
            }
            Ok(())
        })
    }

    fn current_url(&self) -> BoxFuture<'_, Result<String>> {
        Box::pin(async move { Ok(self.driver.current_url().await?.to_string()) })
    }

    fn page_title(&self) -> BoxFuture<'_, Result<String>> {
        Box::pin(async move { Ok(self.driver.title().await?) })
    }

    fn wait_displayed(&self, selector: &Selector, timeout: Duration) -> BoxFuture<'_, Result<()>> {
        let selector = selector.clone();
        Box::pin(async move {
            self.driver
                .query(to_by(&selector))
                .ignore_errors(true)
                .wait(timeout, POLL_INTERVAL)
                .and_displayed()
                .first()
                .await?;
            Ok(())
        })
    }

    fn wait_clickable(&self, selector: &Selector, timeout: Duration) -> BoxFuture<'_, Result<()>> {
        let selector = selector.clone();
        Box::pin(async move {
            self.driver
                .query(to_by(&selector))
                .ignore_errors(true)
                .wait(timeout, POLL_INTERVAL)
                .and_clickable()
                .first()
                .await?;
            Ok(())
        })
    }

    fn wait_exists(&self, selector: &Selector, timeout: Duration) -> BoxFuture<'_, Result<()>> {
        let selector = selector.clone();
        Box::pin(async move {
            self.driver
                .query(to_by(&selector))
                .ignore_errors(true)
                .wait(timeout, POLL_INTERVAL)
                .first()
                .await?;
            Ok(())
        })
    }

    fn clear_and_type(&self, selector: &Selector, value: &str) -> BoxFuture<'_, Result<()>> {
        let selector = selector.clone();
        let value = value.to_string();
        Box::pin(async move {
            let elem = self.driver.find(to_by(&selector)).await?;
            let _ = elem.click().await;
            elem.clear().await?;
            elem.send_keys(&value).await?;
            Ok(())
        })
    }

    fn click(&self, selector: &Selector) -> BoxFuture<'_, Result<()>> {
        let selector = selector.clone();
        Box::pin(async move {
            self.driver.find(to_by(&selector)).await?.click().await?;
            Ok(())
        })
    }

    fn js_click(&self, selector: &Selector) -> BoxFuture<'_, Result<()>> {
        let selector = selector.clone();
        Box::pin(async move {
            let elem = self.driver.find(to_by(&selector)).await?;
            let elem_json = elem.to_json()?;
            self.driver
                .execute("arguments[0].click();", vec![elem_json])
                .await?;
            Ok(())
        })
    }

    fn try_find_first_text(
        &self,
        selectors: &[Selector],
        timeout: Duration,
    ) -> BoxFuture<'_, Result<Option<(String, String)>>> {
        let selectors = selectors.to_vec();
        Box::pin(async move {
            let deadline = Instant::now() + timeout;
            loop {
                for sel in &selectors {
                    if let Ok(Some(elem)) = self
                        .driver
                        .query(to_by(sel))
                        .nowait()
                        .ignore_errors(true)
                        .and_displayed()
                        .first_opt()
                        .await
                    {
                        if let Ok(text) = elem.text().await {
                            let trimmed = text.trim().to_string();
                            if !trimmed.is_empty() {
                                return Ok(Some((sel.to_string(), trimmed)));
                            }
                        }
                    }
                }

                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return Ok(None);
                }
                tokio::time::sleep(POLL_INTERVAL.min(remaining)).await;
            }
        })
    }

    fn wait_clickable_any(
        &self,
        selectors: &[Selector],
        timeout: Duration,
    ) -> BoxFuture<'_, Result<Selector>> {
        let selectors = selectors.to_vec();
        Box::pin(async move {
            let deadline = Instant::now() + timeout;
            loop {
                for sel in &selectors {
                    if let Ok(Some(_)) = self
                        .driver
                        .query(to_by(sel))
                        .nowait()
                        .ignore_errors(true)
                        .and_clickable()
                        .first_opt()
                        .await
                    {
                        return Ok(sel.clone());
                    }
                }

                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return Err(FindeksError::Browser(format!(
                        "None of the {} candidate selectors became clickable within {}ms",
                        selectors.len(),
                        timeout.as_millis()
                    )));
                }
                tokio::time::sleep(POLL_INTERVAL.min(remaining)).await;
            }
        })
    }

    fn inspect_score_diagnostics(&self) -> BoxFuture<'_, Result<DomDiagnostics>> {
        Box::pin(async move {
            let url = self
                .driver
                .current_url()
                .await
                .map(|u| u.to_string())
                .unwrap_or_default();
            let title = self.driver.title().await.unwrap_or_default();

            let mut diag = DomDiagnostics {
                url,
                title,
                ..DomDiagnostics::default()
            };

            match self.driver.execute(DIAGNOSTIC_SCRIPT, Vec::new()).await {
                Ok(ret) => match ret.convert::<RawDomDiag>() {
                    Ok(raw) => {
                        diag.score_candidates = raw.score_candidates;
                        diag.canvas_elements = raw.canvas_elements;
                        diag.has_non_zero_canvas = raw.has_non_zero_canvas;
                    }
                    Err(err) => {
                        tracing::debug!("Diagnostic JSON conversion skipped: {err}");
                    }
                },
                Err(err) => {
                    tracing::debug!("Diagnostic script execution skipped: {err}");
                }
            }

            Ok(diag)
        })
    }

    fn screenshot_png(&self) -> BoxFuture<'_, Result<Vec<u8>>> {
        Box::pin(async move { Ok(self.driver.screenshot_as_png().await?) })
    }

    fn close(self: Box<Self>) -> BoxFuture<'static, Result<()>> {
        Box::pin(async move {
            let this = *self;
            this.driver.quit().await?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chrome_capabilities_match_wdio_parity_without_deprecated_extension_flag() {
        let headless_caps: Capabilities = build_chrome_capabilities(true)
            .expect("headless caps")
            .into();
        let json = serde_json::to_value(&headless_caps).expect("serialize caps");
        let chrome_opts = json
            .get("goog:chromeOptions")
            .expect("goog:chromeOptions must exist");

        let args: Vec<&str> = chrome_opts["args"]
            .as_array()
            .expect("args array")
            .iter()
            .filter_map(|v| v.as_str())
            .collect();

        assert!(args.contains(&"--headless=new"));
        assert!(args.contains(&"--no-sandbox"));
        assert!(args.contains(&"--disable-dev-shm-usage"));
        assert!(args.contains(&"--disable-gpu"));
        assert!(args.contains(&"--window-size=1920,1080"));
        assert!(args.contains(&"--disable-blink-features=AutomationControlled"));
        assert!(args.contains(&"--disable-extensions"));
        assert!(args.contains(&"--disable-infobars"));
        assert!(args.contains(&"--lang=tr-TR"));
        assert!(args.contains(&format!("--user-agent={CHROME_USER_AGENT}").as_str()));

        let excludes: Vec<&str> = chrome_opts["excludeSwitches"]
            .as_array()
            .expect("excludeSwitches array")
            .iter()
            .filter_map(|v| v.as_str())
            .collect();
        assert_eq!(excludes, vec!["enable-automation"]);
        assert!(chrome_opts.get("useAutomationExtension").is_none());

        let headed_caps: Capabilities = build_chrome_capabilities(false)
            .expect("headed caps")
            .into();
        let headed_json = serde_json::to_value(&headed_caps).expect("serialize headed caps");
        let headed_args: Vec<&str> = headed_json["goog:chromeOptions"]["args"]
            .as_array()
            .expect("headed args array")
            .iter()
            .filter_map(|v| v.as_str())
            .collect();
        assert!(!headed_args.contains(&"--headless=new"));
        assert!(!headed_args.contains(&"--headless"));
    }

    #[test]
    fn loopback_url_detection_handles_ports_and_ipv6() {
        assert!(is_loopback_url("http://127.0.0.1:9515"));
        assert!(is_loopback_url("http://localhost:4444/wd/hub"));
        assert!(is_loopback_url("http://[::1]:9515"));
        assert!(!is_loopback_url("https://selenium.example.com:4444"));
    }

    #[test]
    fn raw_dom_diag_deserializes_camel_case_populated_and_empty_defaults() {
        let populated = serde_json::json!({
            "scoreCandidates": ["div.scoreBox: \"\""],
            "canvasElements": ["canvas#creditScoreCanvas.findeks-canvas (320x180)"],
            "hasNonZeroCanvas": true
        });
        let parsed: RawDomDiag = serde_json::from_value(populated).expect("populated RawDomDiag");
        assert_eq!(parsed.score_candidates, vec!["div.scoreBox: \"\""]);
        assert_eq!(
            parsed.canvas_elements,
            vec!["canvas#creditScoreCanvas.findeks-canvas (320x180)"]
        );
        assert!(parsed.has_non_zero_canvas);

        let empty = serde_json::json!({});
        let parsed_empty: RawDomDiag = serde_json::from_value(empty).expect("empty RawDomDiag");
        assert!(parsed_empty.score_candidates.is_empty());
        assert!(parsed_empty.canvas_elements.is_empty());
        assert!(!parsed_empty.has_non_zero_canvas);
    }
}
