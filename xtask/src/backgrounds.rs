//! The backgrounds of the menus for the browser, which loads them on their own: JPEG files, a
//! seventh as large as the PNG files that are built into the app.

use std::fs::{self, File};
use std::io::BufWriter;
use std::path::Path;

use anyhow::{Context, ensure};
use image::codecs::jpeg::JpegEncoder;

/// Of 100.
const QUALITY: u8 = 88;
const DENSITY: &str = "@4x.png";

/// Writes `<name>.jpg` into `to` for every `<name>@4x.png` in `from`.
pub fn make(from: &Path, to: &Path) -> anyhow::Result<()> {
    let mut count = 0;
    for entry in fs::read_dir(from).with_context(|| from.display().to_string())? {
        let path = entry?.path();
        let file = path.file_name().unwrap_or_default().to_string_lossy();
        let Some(name) = file.strip_suffix(DENSITY) else {
            continue;
        };
        let picture = image::open(&path).with_context(|| path.display().to_string())?;
        let target = to.join(format!("{name}.jpg"));
        let file = File::create(&target).with_context(|| target.display().to_string())?;
        let encoder = JpegEncoder::new_with_quality(BufWriter::new(file), QUALITY);
        picture.to_rgb8().write_with_encoder(encoder)?;
        count += 1;
    }
    ensure!(count > 0, "there is no background in {}", from.display());
    Ok(())
}
