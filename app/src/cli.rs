//! The command line of the app. Its messages are for the player: `./play` hands them on.

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, bail, ensure};
use app::{AppOptions, USUAL_PROFILE};
use directories::ProjectDirs;
use log::{LevelFilter, Log, Metadata, Record};
use protocol::is_profile_name;

const URL: &str = "ws://127.0.0.1:7777/ws";
const USAGE: &str = "ключи: [--profile ИМЯ] [--url ws://АДРЕС:ПОРТ/ws] [--settings-dir ПАПКА] \
                     [--bench СЕКУНДЫ]";

/// Prints what goes wrong in the game and its libraries.
struct Stderr;

impl Log for Stderr {
    fn enabled(&self, _: &Metadata) -> bool {
        true
    }

    fn log(&self, record: &Record) {
        eprintln!("{} {}: {}", record.level(), record.target(), record.args());
    }

    fn flush(&self) {}
}

pub fn main() -> ExitCode {
    // Fails only if there is a logger already.
    let _ = log::set_logger(&Stderr);
    log::set_max_level(LevelFilter::Warn);
    let played = options(std::env::args_os().skip(1)).and_then(|(url, opts)| app::run(url, opts));
    match played {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            // `mac/start` shows the player what follows this word.
            eprintln!("Ошибка: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn options(mut args: impl Iterator<Item = OsString>) -> anyhow::Result<(String, AppOptions)> {
    let mut url = URL.to_owned();
    let mut profile = USUAL_PROFILE.to_owned();
    let mut settings_dir = None;
    let mut bench = None;
    while let Some(flag) = args.next() {
        let flag = flag.to_string_lossy();
        let mut value = || {
            let value = args.next();
            value.with_context(|| format!("после {flag} нужно значение\n{USAGE}"))
        };
        match &*flag {
            "--url" => url = value()?.to_string_lossy().into_owned(),
            "--profile" => profile = value()?.to_string_lossy().into_owned(),
            "--settings-dir" => settings_dir = Some(PathBuf::from(value()?)),
            "--bench" => bench = Some(seconds(&value()?)?),
            _ => bail!("неизвестный ключ {flag}\n{USAGE}"),
        }
    }
    ensure!(
        is_profile_name(&profile),
        "имя профиля – от 1 до 32 букв, цифр, «-» и «_», а не «{profile}»"
    );
    let (settings_dir, shelf_dir) = match settings_dir {
        Some(dir) => (dir.clone(), dir.join("shelf")),
        None => {
            let dirs = ProjectDirs::from("", "", "forgotten-toys")
                .context("не найдена домашняя папка, укажите --settings-dir")?;
            (dirs.config_dir().to_owned(), dirs.cache_dir().join("packs"))
        }
    };
    let opts = AppOptions {
        profile,
        settings_dir,
        shelf_dir,
        bench,
    };
    Ok((url, opts))
}

fn seconds(value: &OsStr) -> anyhow::Result<u32> {
    let value = value.to_string_lossy();
    match value.parse() {
        Ok(secs @ 1..) => Ok(secs),
        _ => bail!("после --bench нужно целое число секунд, а не «{value}»"),
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn parse(args: &[&str]) -> anyhow::Result<(String, AppOptions)> {
        options(args.iter().map(OsString::from))
    }

    #[test]
    fn flags_change_the_defaults() {
        let (url, opts) = parse(&[]).unwrap();
        assert_eq!((&*url, &*opts.profile), (URL, "player"));
        assert!(opts.settings_dir.ends_with("forgotten-toys"));
        assert!(opts.shelf_dir.ends_with("packs"));
        assert!(!opts.shelf_dir.starts_with(opts.settings_dir));
        assert_eq!(opts.bench, None);

        let args = "--url ws://a/ws --profile друг --settings-dir d --bench 60";
        let args: Vec<&str> = args.split(' ').collect();
        let (url, opts) = parse(&args).unwrap();
        assert_eq!((&*url, &*opts.profile), ("ws://a/ws", "друг"));
        assert_eq!(opts.settings_dir, Path::new("d"));
        // A measurement in a folder of its own leaves nothing anywhere else.
        assert_eq!(opts.shelf_dir, Path::new("d/shelf"));
        assert_eq!(opts.bench, Some(60));
    }

    #[test]
    fn wrong_flags_are_explained() {
        for (args, reason) in [
            (&["--profile"][..], "после --profile нужно значение"),
            (&["--profil", "a"], "неизвестный ключ --profil"),
            (&["--profile", "мой друг"], "а не «мой друг»"),
            (&["--bench", "0"], "целое число секунд, а не «0»"),
        ] {
            let error = parse(args).err().unwrap().to_string();
            assert!(error.contains(reason), "{error}");
        }
    }
}
