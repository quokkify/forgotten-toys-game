//! Packs the pieces of the interface, `art/ui/*@8x.png`, as WebP files into `OUT_DIR`. The app is built
//! with those, which are much smaller, so the player of a browser waits less. The PNG files stay what
//! the artist changes.

use std::error::Error;
use std::path::PathBuf;
use std::{env, fs, io};

use webp::{Encoder, WebPConfig};

const ART: &str = "../art/ui";
/// The backgrounds are not pieces: they have another one.
const DENSITY: &str = "@8x.png";
/// Pieces with as many pixels are wood and cloth. Without any loss, they would be half of all the
/// pieces. The others are thin lines, which are to stay as they are.
const LARGE: u32 = 512 * 512;
/// Of 100. With less, the cloth loses its grain.
const QUALITY: f32 = 96.0;

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo::rerun-if-changed={ART}");
    let out = PathBuf::from(env::var("OUT_DIR")?).join("pieces");
    // Otherwise a piece whose file is gone would still be built in.
    match fs::remove_dir_all(&out) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
        _ => fs::create_dir(&out)?,
    }

    let mut config = WebPConfig::new().map_err(|()| "WebP does not work")?;
    // Also the colours of what cannot be seen, which costs next to nothing.
    config.exact = 1;
    // How hard to look for a smaller file. Harder takes seconds longer for a few kilobytes.
    config.method = 4;
    // Otherwise the colours of thin lines run.
    config.use_sharp_yuv = 1;

    for entry in fs::read_dir(ART)? {
        let path = entry?.path();
        let file = path.file_name().and_then(|file| file.to_str());
        let Some(name) = file.and_then(|file| file.strip_suffix(DENSITY)) else {
            continue;
        };
        let broken = |error: String| format!("{}: {error}", path.display());
        let picture = image::open(&path).map_err(|error| broken(error.to_string()))?;
        let picture = picture.into_rgba8();
        let large = picture.width() * picture.height() >= LARGE;
        config.lossless = i32::from(!large);
        config.quality = if large { QUALITY } else { 100.0 };
        let encoder = Encoder::from_rgba(&picture, picture.width(), picture.height());
        let packed = encoder.encode_advanced(&config);
        let packed = packed.map_err(|error| broken(format!("{error:?}")))?;
        fs::write(out.join(format!("{name}.webp")), &*packed)?;
    }
    Ok(())
}
