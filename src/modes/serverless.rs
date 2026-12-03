use std::future::Future;
use std::time::Duration;

use crate::automation::{FindeksAutomation, ScoreResult, StepDelays};
use crate::browser::thirtyfour_driver::ThirtyfourSession;
use crate::browser::BrowserSession;
use crate::config::{Config, RunMode};
use crate::error::{FindeksError, Result};
use crate::otp::OtpProvider;
use crate::upstash::UpstashClient;

pub async fn run_serverless_with_connector<F, Fut>(
    config: &Config,
    connect_session: F,
    otp_provider: &dyn OtpProvider,
    delays: StepDelays,
) -> Result<ScoreResult>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<Box<dyn BrowserSession>>>,
{
    tracing::info!("[Serverless] Starting Findeks automation run...");
    let result =
        FindeksAutomation::run_with_connector(config, connect_session, otp_provider, delays)
            .await?;
    tracing::info!(
        "[Serverless] Credit score retrieved: score='{}', label='{}'",
        result.score,
        result.label.as_deref().unwrap_or("N/A")
    );
    Ok(result)
}

pub async fn run_serverless_with(
    config: &Config,
    session: Box<dyn BrowserSession>,
    otp_provider: &dyn OtpProvider,
    delays: StepDelays,
) -> Result<ScoreResult> {
    run_serverless_with_connector(config, || async move { Ok(session) }, otp_provider, delays).await
}

pub async fn run_serverless() -> Result<ScoreResult> {
    let config = Config::from_env(RunMode::Serverless)?;

    let upstash_url = config
        .upstash_url
        .as_deref()
        .ok_or_else(|| FindeksError::Config("UPSTASH_URL is required in Serverless mode".into()))?;
    let upstash_token = config.upstash_token.as_deref().ok_or_else(|| {
        FindeksError::Config("UPSTASH_TOKEN is required in Serverless mode".into())
    })?;

    let upstash = UpstashClient::new(
        upstash_url,
        upstash_token,
        Duration::from_millis(config.otp_poll_interval_ms),
    )?;

    let webdriver_url = config.webdriver_url.clone();
    let headless = config.headless;

    run_serverless_with_connector(
        &config,
        || async move {
            let session = ThirtyfourSession::connect(webdriver_url.as_deref(), headless).await?;
            Ok(Box::new(session) as Box<dyn BrowserSession>)
        },
        &upstash,
        StepDelays::production(),
    )
    .await
}
