use std::process::ExitCode;

use clap::{CommandFactory, Parser, Subcommand, ValueEnum};

use findeks_auto::config::RunMode;
use findeks_auto::modes::{local_server, serverless};

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum CliMode {
    Serverless,
    Server,
}

#[derive(Debug, Parser)]
#[command(
    name = "findeks-auto",
    version,
    about = "Automated Findeks credit score retrieval (Serverless & Local Server)"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,

    #[arg(long, value_enum)]
    mode: Option<CliMode>,
}

#[derive(Debug, Subcommand, Clone, Copy, PartialEq, Eq)]
enum Commands {
    /// Run Findeks automation once via Upstash Redis OTP polling
    Serverless,
    /// Start the local HTTP webhook server and weekly cron scheduler
    Server,
}

fn resolve_run_mode(
    command: Option<Commands>,
    mode_flag: Option<CliMode>,
    findeks_mode_env: Option<&str>,
    ci_env: Option<&str>,
) -> std::result::Result<Option<RunMode>, String> {
    if let Some(cmd) = command {
        return Ok(Some(match cmd {
            Commands::Serverless => RunMode::Serverless,
            Commands::Server => RunMode::LocalServer,
        }));
    }

    if let Some(flag) = mode_flag {
        return Ok(Some(match flag {
            CliMode::Serverless => RunMode::Serverless,
            CliMode::Server => RunMode::LocalServer,
        }));
    }

    if let Some(raw) = findeks_mode_env
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return match raw.to_ascii_lowercase().as_str() {
            "serverless" => Ok(Some(RunMode::Serverless)),
            "server" | "local" | "local_server" | "local-server" => Ok(Some(RunMode::LocalServer)),
            _ => Err(format!(
                "Invalid FINDEKS_MODE value '{raw}'. Expected 'serverless' or 'server'."
            )),
        };
    }

    if let Some(ci) = ci_env.map(str::trim) {
        if ci.eq_ignore_ascii_case("true") {
            return Ok(Some(RunMode::Serverless));
        }
    }

    Ok(None)
}

fn parse_rust_log_level(raw: Option<&str>) -> tracing::level_filters::LevelFilter {
    use tracing::level_filters::LevelFilter;

    let Some(val) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return LevelFilter::INFO;
    };

    let parse_level = |token: &str| match token.trim().to_ascii_lowercase().as_str() {
        "off" => Some(LevelFilter::OFF),
        "error" => Some(LevelFilter::ERROR),
        "warn" => Some(LevelFilter::WARN),
        "info" => Some(LevelFilter::INFO),
        "debug" => Some(LevelFilter::DEBUG),
        "trace" => Some(LevelFilter::TRACE),
        _ => None,
    };

    let mut global_level: Option<LevelFilter> = None;
    let mut crate_level: Option<LevelFilter> = None;

    for directive in val.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        if let Some((target, lvl_str)) = directive.split_once('=') {
            if let Some(lvl) = parse_level(lvl_str) {
                let t = target.trim();
                if t.eq_ignore_ascii_case("findeks_auto") || t == "*" {
                    crate_level = Some(lvl);
                }
            }
        } else if let Some(lvl) = parse_level(directive) {
            global_level = Some(lvl);
        }
    }

    crate_level.or(global_level).unwrap_or(LevelFilter::INFO)
}

#[tokio::main]
async fn main() -> ExitCode {
    dotenvy::dotenv().ok();
    let max_level = parse_rust_log_level(std::env::var("RUST_LOG").ok().as_deref());
    tracing_subscriber::fmt().with_max_level(max_level).init();

    let cli = Cli::parse();
    let findeks_mode_env = std::env::var("FINDEKS_MODE").ok();
    let ci_env = std::env::var("CI").ok();

    let mode = match resolve_run_mode(
        cli.command,
        cli.mode,
        findeks_mode_env.as_deref(),
        ci_env.as_deref(),
    ) {
        Ok(Some(mode)) => mode,
        Ok(None) => {
            let _ = Cli::command().print_help();
            eprintln!("\nSpecify a subcommand (`serverless` or `server`), `--mode`, or `FINDEKS_MODE`.");
            return ExitCode::from(2);
        }
        Err(msg) => {
            tracing::error!("{msg}");
            eprintln!("Error: {msg}");
            return ExitCode::from(2);
        }
    };

    let outcome = match mode {
        RunMode::Serverless => serverless::run_serverless().await.map(|result| {
            println!(
                "Credit Score: {} (Label: {})",
                result.score,
                result.label.as_deref().unwrap_or("N/A")
            );
        }),
        RunMode::LocalServer => local_server::run_local_server().await,
    };

    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            tracing::error!("{err}");
            eprintln!("Error: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_subcommands_and_mode_flag() {
        assert_eq!(
            resolve_run_mode(Some(Commands::Serverless), None, Some(""), None).unwrap(),
            Some(RunMode::Serverless)
        );
        assert_eq!(
            resolve_run_mode(Some(Commands::Server), None, Some("bogus"), None).unwrap(),
            Some(RunMode::LocalServer)
        );
        assert_eq!(
            resolve_run_mode(None, Some(CliMode::Server), None, Some("true")).unwrap(),
            Some(RunMode::LocalServer)
        );
    }

    #[test]
    fn resolves_env_and_ci_fallbacks() {
        assert_eq!(
            resolve_run_mode(None, None, Some("serverless"), None).unwrap(),
            Some(RunMode::Serverless)
        );
        assert_eq!(
            resolve_run_mode(None, None, Some("SERVER"), None).unwrap(),
            Some(RunMode::LocalServer)
        );
        assert_eq!(
            resolve_run_mode(None, None, Some("local-server"), None).unwrap(),
            Some(RunMode::LocalServer)
        );
        assert_eq!(
            resolve_run_mode(None, None, Some(""), Some("true")).unwrap(),
            Some(RunMode::Serverless)
        );
        assert_eq!(
            resolve_run_mode(None, None, None, Some("TRUE")).unwrap(),
            Some(RunMode::Serverless)
        );
        assert_eq!(
            resolve_run_mode(None, None, Some("  "), Some("false")).unwrap(),
            None
        );
        assert!(resolve_run_mode(None, None, Some("invalid"), None).is_err());
    }

    #[test]
    fn parses_rust_log_levels_with_info_default() {
        use tracing::level_filters::LevelFilter;

        assert_eq!(parse_rust_log_level(None), LevelFilter::INFO);
        assert_eq!(parse_rust_log_level(Some("")), LevelFilter::INFO);
        assert_eq!(parse_rust_log_level(Some("bogus")), LevelFilter::INFO);
        assert_eq!(parse_rust_log_level(Some("off")), LevelFilter::OFF);
        assert_eq!(parse_rust_log_level(Some("ERROR")), LevelFilter::ERROR);
        assert_eq!(parse_rust_log_level(Some("warn")), LevelFilter::WARN);
        assert_eq!(parse_rust_log_level(Some("info")), LevelFilter::INFO);
        assert_eq!(parse_rust_log_level(Some("debug")), LevelFilter::DEBUG);
        assert_eq!(parse_rust_log_level(Some("trace")), LevelFilter::TRACE);
        assert_eq!(
            parse_rust_log_level(Some("warn,findeks_auto=debug")),
            LevelFilter::DEBUG
        );
        assert_eq!(
            parse_rust_log_level(Some("debug,findeks_auto=off")),
            LevelFilter::OFF
        );
    }
}
