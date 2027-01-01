use std::ffi::OsString;
use std::io::{self, IsTerminal};
use std::net::{Ipv4Addr, SocketAddr};
use std::process::ExitCode;
use std::str::FromStr;
use std::time::Duration;

use anyhow::{Context, bail};
use directories::ProjectDirs;
use server::{ServerConfig, StopReason, start};
use tracing::level_filters::LevelFilter;
use tracing_subscriber::filter::Targets;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

const PORT: u16 = 7777;
const USAGE: &str = "usage: server [--port N] [--data-dir DIR] [--content DIR] [--web DIR] \
                     [--exit-when-idle SECONDS] [--dev] [--bench]";

const EXIT_FAILURE: u8 = 1;
const EXIT_SAVE_FAILED: u8 = 2;
const EXIT_PORT_TAKEN: u8 = 3;

#[tokio::main]
async fn main() -> ExitCode {
    let level = std::env::var("RUST_LOG").ok();
    let level = level.and_then(|level| level.parse().ok());
    // `RUST_LOG` is for this crate, the only one of the game that logs. The libraries would print
    // the very bytes that clients send.
    let filter = Targets::new()
        .with_default(LevelFilter::WARN)
        .with_target(env!("CARGO_CRATE_NAME"), level.unwrap_or(LevelFilter::INFO));
    let lines = tracing_subscriber::fmt::layer()
        .with_ansi(io::stderr().is_terminal())
        .with_writer(io::stderr);
    tracing_subscriber::registry()
        .with(lines)
        .with(filter)
        .init();
    match run().await {
        Ok(StopReason::Requested | StopReason::Idle) => ExitCode::SUCCESS,
        Ok(StopReason::SaveFailed(_)) => ExitCode::from(EXIT_SAVE_FAILED),
        Ok(StopReason::Crashed(_)) => ExitCode::from(EXIT_FAILURE),
        Err(error) if is_port_taken(&error) => {
            eprintln!("{error:#}: is the server already running?");
            ExitCode::from(EXIT_PORT_TAKEN)
        }
        Err(error) => {
            eprintln!("{error:#}");
            ExitCode::from(EXIT_FAILURE)
        }
    }
}

async fn run() -> anyhow::Result<StopReason> {
    let mut server = start(config(std::env::args_os().skip(1))?).await?;
    let interrupted = tokio::select! {
        reason = server.wait() => return Ok(reason),
        interrupted = interruption() => interrupted,
    };
    interrupted.context("cannot listen to signals")?;
    Ok(server.shutdown().await)
}

fn config(mut args: impl Iterator<Item = OsString>) -> anyhow::Result<ServerConfig> {
    let mut port = PORT;
    let mut data_dir = None;
    let mut cfg = ServerConfig {
        bind: SocketAddr::from((Ipv4Addr::LOCALHOST, PORT)),
        data_dir: "".into(),
        content_dir: "data".into(),
        web_dir: None,
        exit_when_idle: None,
        dev: false,
        bench: false,
        #[cfg(feature = "test-hooks")]
        test: server::TestHooks::default(),
    };
    while let Some(flag) = args.next() {
        let flag = flag.to_string_lossy();
        let mut value = || {
            let value = args.next();
            value.with_context(|| format!("{flag} needs a value\n{USAGE}"))
        };
        match &*flag {
            "--port" => port = number(&flag, value()?)?,
            "--data-dir" => data_dir = Some(value()?.into()),
            "--content" => cfg.content_dir = value()?.into(),
            "--web" => cfg.web_dir = Some(value()?.into()),
            "--exit-when-idle" => {
                cfg.exit_when_idle = Some(Duration::from_secs(number(&flag, value()?)?));
            }
            "--dev" => cfg.dev = true,
            "--bench" => cfg.bench = true,
            _ => bail!("unknown argument {flag}\n{USAGE}"),
        }
    }
    if cfg.bench && data_dir.is_none() {
        // Or the characters of the player would be in it.
        bail!("--bench needs --data-dir\n{USAGE}");
    }
    cfg.bind.set_port(port);
    cfg.data_dir = match data_dir {
        Some(dir) => dir,
        None => ProjectDirs::from("", "", "forgotten-toys")
            .context("there is no home directory; use --data-dir")?
            .data_dir()
            .to_owned(),
    };
    Ok(cfg)
}

fn number<T: FromStr>(flag: &str, value: OsString) -> anyhow::Result<T> {
    let value = value.to_string_lossy();
    match value.parse() {
        Ok(number) => Ok(number),
        Err(_) => bail!("{flag} needs a number, not {value}\n{USAGE}"),
    }
}

fn is_port_taken(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<io::Error>()
        .is_some_and(|error| error.kind() == io::ErrorKind::AddrInUse)
}

/// Ctrl+C, or the polite way to end a process in the background.
async fn interruption() -> io::Result<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut terminate = signal(SignalKind::terminate())?;
        tokio::select! {
            interrupted = tokio::signal::ctrl_c() => interrupted,
            _ = terminate.recv() => Ok(()),
        }
    }
    #[cfg(not(unix))]
    tokio::signal::ctrl_c().await
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn parse(args: &str) -> anyhow::Result<ServerConfig> {
        config(args.split_whitespace().map(OsString::from))
    }

    #[test]
    fn flags_change_the_defaults() {
        let cfg = parse("").unwrap();
        assert_eq!(cfg.bind.to_string(), "127.0.0.1:7777");
        assert!(cfg.data_dir.ends_with("forgotten-toys"));
        assert_eq!(cfg.content_dir, Path::new("data"));
        assert_eq!((cfg.web_dir, cfg.exit_when_idle), (None, None));
        assert!(!cfg.dev && !cfg.bench);

        let cfg =
            parse("--port 0 --data-dir d --content c --web w --exit-when-idle 60 --dev --bench")
                .unwrap();
        assert_eq!(cfg.bind.to_string(), "127.0.0.1:0");
        assert_eq!(cfg.data_dir, Path::new("d"));
        assert_eq!(cfg.content_dir, Path::new("c"));
        assert_eq!(cfg.web_dir.as_deref(), Some(Path::new("w")));
        assert_eq!(cfg.exit_when_idle, Some(Duration::from_secs(60)));
        assert!(cfg.dev && cfg.bench);
    }

    #[test]
    fn wrong_flags_are_explained() {
        for (args, reason) in [
            ("--port", "--port needs a value"),
            ("--port 70000", "--port needs a number, not 70000"),
            ("--exit-when-idle soon", "--exit-when-idle needs a number"),
            ("--prot 1", "unknown argument --prot"),
            ("--bench", "--bench needs --data-dir"),
        ] {
            let error = parse(args).unwrap_err().to_string();
            assert!(error.contains(reason), "{error}");
            assert!(error.contains("usage: "), "{error}");
        }
    }
}
