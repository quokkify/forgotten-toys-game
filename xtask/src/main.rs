mod attic;
mod backgrounds;
mod bench;
mod boss;
mod changed;
mod gallery;
mod memory;
mod pen;
mod shot;
mod sprites;
mod town;
mod weight;

use std::io::read_to_string;
use std::path::Path;
use std::process::exit;

use anyhow::{Context, anyhow, bail};

const USAGE: &str = "usage: cargo run -p xtask -- sprites
       cargo run -p xtask -- backgrounds <folder>
       cargo run -p xtask -- changed-crates < <list of files>
       cargo run -p xtask -- content-size
       cargo run -p xtask -- weight <check | page limit pack-limit total> [--all] [--with <path> ...]
       cargo run -p xtask -- gallery [--open]
       cargo run -p xtask -- boss [<enemy> ...] [--seconds 30] [--seed 1] [--open]
       cargo run -p xtask -- shot [--map town] [--at 24.5,30] [--angle 0] [--size 1920x1080] <out.png>
       cargo run -p xtask -- bench <app|safari|safari-webgl2> <report> <processes> <commit> <out.json>";

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../data");
    match args.first().map(String::as_str) {
        Some("sprites") => {
            for (name, image) in sprites::all() {
                let path = data.join(format!("sprites/{name}.png"));
                image.save(path).with_context(|| name)?;
            }
            Ok(())
        }
        Some("backgrounds") => {
            let to = args.get(1).context(USAGE)?;
            let art = Path::new(env!("CARGO_MANIFEST_DIR")).join("../art/ui");
            backgrounds::make(&art, Path::new(to))
        }
        // For `./check quick`.
        Some("changed-crates") => {
            let mut members = Vec::new();
            for entry in std::fs::read_dir(data.join(".."))? {
                let entry = entry?;
                if entry.path().join("Cargo.toml").is_file() {
                    members.push(entry.file_name().to_string_lossy().into_owned());
                }
            }
            let members: Vec<_> = members.iter().map(String::as_str).collect();
            let files = read_to_string(std::io::stdin())?;
            println!("{}", changed::tests(&members, files.lines()));
            Ok(())
        }
        // For `./size`.
        Some("content-size") => {
            let bundle =
                content::load(&data).map_err(|errors| anyhow!("invalid content: {errors:?}"))?;
            let weight::ContentSize { first, heaviest } = weight::content_size(&bundle);
            let (map, bytes) = heaviest;
            println!("{first} {bytes} {map}");
            Ok(())
        }
        // For `./size why`. What goes wrong is told to the owner, and not in the way of Rust.
        Some("weight") => {
            if let Err(error) = weight::run(&data, &args[1..]) {
                eprintln!("{error:#}");
                exit(1);
            }
            Ok(())
        }
        Some("gallery") => gallery::run(&data, &args[1..]),
        Some("boss") => boss::run(&data, &args[1..]),
        Some("shot") => shot::run(&data, &args[1..]),
        Some("bench") => bench::run(&args[1..]),
        _ => bail!(USAGE),
    }
}
