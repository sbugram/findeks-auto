use std::net::SocketAddr;

use tokio::sync::watch;

use crate::automation::{FindeksAutomation, StepDelays};
use crate::browser::thirtyfour_driver::ThirtyfourSession;
use crate::browser::BrowserSession;
use crate::config::{Config, RunMode};
use crate::error::{FindeksError, Result};
use crate::persistence::{ResultRecord, ResultSaver};
use crate::scheduler;
use crate::server;
use crate::server::state::OtpHub;

pub async fn run_local_automation_once(
    config: &Config,
    session: Box<dyn BrowserSession>,
    otp_hub: &OtpHub,
    result_saver: &ResultSaver,
    delays: StepDelays,
) -> Result<ResultRecord> {
    let score = FindeksAutomation::run(config, session, otp_hub, delays).await?;
    let record = result_saver.save_score(&score)?;
    tracing::info!(
        "[LocalServer] Credit score saved: score='{}', label='{}', timestamp='{}'",
        record.score,
        record.label.as_deref().unwrap_or("N/A"),
        record.timestamp
    );
    Ok(record)
}

pub async fn run_local_server() -> Result<()> {
    let config = Config::from_env(RunMode::LocalServer)?;
    let schedule = scheduler::parse_schedule(&config.cron_schedule)?;
    let result_saver = ResultSaver::new(&config.results_file);
    result_saver.ensure_dirs()?;

    let otp_hub = OtpHub::new();
    let listener = server::bind_listener(&config.webhook_host, config.webhook_port).await?;
    let local_addr = listener.local_addr().map_err(|e| {
        FindeksError::Server(format!("Failed to read bound webhook address: {e}"))
    })?;

    print_startup_banner(local_addr, &config);

    let (shutdown_tx, shutdown_rx) = watch::channel(false);

    let srv_rx = shutdown_rx.clone();
    let srv_hub = otp_hub.clone();
    let server_handle = tokio::spawn(async move {
        server::start_server(listener, srv_hub, wait_for_shutdown(srv_rx)).await
    });

    let sched_rx = shutdown_rx;
    let sched_config = config.clone();
    let sched_hub = otp_hub.clone();
    let sched_saver = result_saver.clone();
    let scheduler_handle = tokio::spawn(async move {
        scheduler::run_scheduler(
            schedule,
            wait_for_shutdown(sched_rx),
            move || {
                let cfg = sched_config.clone();
                let hub = sched_hub.clone();
                let saver = sched_saver.clone();
                async move {
                    match ThirtyfourSession::connect(cfg.webdriver_url.as_deref(), cfg.headless)
                        .await
                    {
                        Ok(session) => {
                            if let Err(err) = run_local_automation_once(
                                &cfg,
                                Box::new(session),
                                &hub,
                                &saver,
                                StepDelays::production(),
                            )
                            .await
                            {
                                tracing::error!("[Scheduler] Scheduled automation failed: {err}");
                            }
                        }
                        Err(err) => {
                            tracing::error!(
                                "[Scheduler] Failed to start browser session: {err}"
                            );
                        }
                    }
                }
            },
        )
        .await;
    });

    coordinate_shutdown(shutdown_tx, server_handle, scheduler_handle, shutdown_signal()).await
}

async fn coordinate_shutdown<S>(
    shutdown_tx: watch::Sender<bool>,
    server_handle: tokio::task::JoinHandle<Result<()>>,
    scheduler_handle: tokio::task::JoinHandle<()>,
    shutdown: S,
) -> Result<()>
where
    S: std::future::Future<Output = ()>,
{
    tokio::pin!(server_handle);
    tokio::pin!(scheduler_handle);
    let mut server_done = None;
    let mut scheduler_done = None;

    tokio::select! {
        _ = shutdown => {
            tracing::info!("[LocalServer] Shutdown signal received; stopping server and scheduler...");
        }
        res = &mut server_handle => {
            tracing::warn!("[LocalServer] Webhook server exited prematurely; initiating coordinated shutdown...");
            server_done = Some(res);
        }
        res = &mut scheduler_handle => {
            tracing::warn!("[LocalServer] Scheduler exited prematurely; initiating coordinated shutdown...");
            scheduler_done = Some(res);
        }
    }

    let _ = shutdown_tx.send(true);

    let server_res = match server_done {
        Some(res) => res,
        None => server_handle.await,
    };
    let scheduler_res = match scheduler_done {
        Some(res) => res,
        None => scheduler_handle.await,
    };

    match server_res {
        Ok(Ok(())) => {}
        Ok(Err(err)) => return Err(err),
        Err(join_err) => {
            return Err(FindeksError::Server(format!(
                "Webhook server task panicked: {join_err}"
            )));
        }
    }

    if let Err(join_err) = scheduler_res {
        return Err(FindeksError::Cron(format!(
            "Scheduler task panicked: {join_err}"
        )));
    }

    Ok(())
}

fn print_startup_banner(addr: SocketAddr, config: &Config) {
    let display_host = if addr.ip().is_unspecified() {
        "localhost".to_string()
    } else {
        addr.ip().to_string()
    };
    let port = addr.port();
    println!("============================================================");
    println!(" Findeks Auto - Local Server Mode");
    println!("============================================================");
    println!(" Webhook Server : http://{addr}");
    println!(" Health Check   : GET  http://{display_host}:{port}/health");
    println!(" OTP Webhook    : POST http://{display_host}:{port}/api/webhook/otp");
    println!(" OTP Status     : GET  http://{display_host}:{port}/api/otp-status");
    println!(" Cron Schedule  : {}", config.cron_schedule);
    println!(" Results File   : {}", config.results_file.display());
    println!(" Error Shots    : {}", config.error_shots_dir.display());
    println!();
    println!(" Example webhook test:");
    println!(
        "   curl -X POST http://{display_host}:{port}/api/webhook/otp -H \"Content-Type: application/json\" -d '{{\"message\":\"Giriş şifreniz: 123456\"}}'"
    );
    println!("============================================================");
}

async fn wait_for_shutdown(mut rx: watch::Receiver<bool>) {
    if *rx.borrow() {
        return;
    }
    while rx.changed().await.is_ok() {
        if *rx.borrow() {
            return;
        }
    }
}

async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(err) = tokio::signal::ctrl_c().await {
            tracing::error!("Failed to install Ctrl+C handler: {err}");
        }
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut stream) => {
                stream.recv().await;
            }
            Err(err) => {
                tracing::error!("Failed to install SIGTERM handler: {err}");
                std::future::pending::<()>().await;
            }
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {}
        _ = terminate => {}
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    use super::*;

    #[tokio::test]
    async fn coordinate_shutdown_drains_scheduler_when_server_exits_early() {
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let scheduler_drained = Arc::new(AtomicBool::new(false));
        let drained_flag = Arc::clone(&scheduler_drained);

        let server_handle = tokio::spawn(async move {
            Err(FindeksError::Server("simulated early server failure".into()))
        });
        let scheduler_handle = tokio::spawn(async move {
            wait_for_shutdown(shutdown_rx).await;
            drained_flag.store(true, Ordering::SeqCst);
        });

        let res = tokio::time::timeout(
            Duration::from_secs(2),
            coordinate_shutdown(
                shutdown_tx,
                server_handle,
                scheduler_handle,
                std::future::pending::<()>(),
            ),
        )
        .await
        .expect("must not hang waiting on pending shutdown_signal");

        assert!(scheduler_drained.load(Ordering::SeqCst));
        assert!(matches!(res, Err(FindeksError::Server(_))));
    }

    #[tokio::test]
    async fn coordinate_shutdown_drains_server_when_scheduler_exits_early() {
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let server_drained = Arc::new(AtomicBool::new(false));
        let drained_flag = Arc::clone(&server_drained);

        let server_handle = tokio::spawn(async move {
            wait_for_shutdown(shutdown_rx).await;
            drained_flag.store(true, Ordering::SeqCst);
            Ok(())
        });
        let scheduler_handle = tokio::spawn(async move {
            panic!("simulated scheduler panic");
        });

        let res = tokio::time::timeout(
            Duration::from_secs(2),
            coordinate_shutdown(
                shutdown_tx,
                server_handle,
                scheduler_handle,
                std::future::pending::<()>(),
            ),
        )
        .await
        .expect("must not hang waiting on pending shutdown_signal");

        assert!(server_drained.load(Ordering::SeqCst));
        assert!(matches!(res, Err(FindeksError::Cron(_))));
    }
}
