//! The backgrounds of the menus for the browser, which loads them on their own: WebP files, a
//! twentieth as large as the PNG files that are built into the app.

use std::fs;
use std::path::Path;

use anyhow::{Context, anyhow, ensure};
use webp::{Encoder, WebPConfig};

/// Of 100.
const QUALITY: f32 = 88.0;
/// Of 6. The page is built once, but everyone downloads it.
const METHOD: i32 = 6;
const DENSITY: &str = "@4x.png";

/// Writes `<name>.webp` into `to` for every `<name>@4x.png` in `from`.
pub fn make(from: &Path, to: &Path) -> anyhow::Result<()> {
    let mut config = WebPConfig::new().map_err(|()| anyhow!("WebP does not work"))?;
    config.quality = QUALITY;
    config.method = METHOD;
    let mut count = 0;
    for entry in fs::read_dir(from).with_context(|| from.display().to_string())? {
        let path = entry?.path();
        let file = path.file_name().unwrap_or_default().to_string_lossy();
        let Some(name) = file.strip_suffix(DENSITY) else {
            continue;
        };
        let picture = image::open(&path).with_context(|| path.display().to_string())?;
        let picture = picture.into_rgb8();
        let encoder = Encoder::from_rgb(&picture, picture.width(), picture.height());
        let packed = encoder.encode_advanced(&config);
        let packed = packed.map_err(|error| anyhow!("{}: {error:?}", path.display()))?;
        let target = to.join(format!("{name}.webp"));
        fs::write(&target, &*packed).with_context(|| target.display().to_string())?;
        count += 1;
    }
    ensure!(count > 0, "there is no background in {}", from.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use image::{DynamicImage, ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};
    use tempfile::TempDir;

    use super::*;

    #[test]
    fn every_background_is_packed_and_nothing_else() {
        let (from, to) = (TempDir::new().unwrap(), TempDir::new().unwrap());
        let sky = |x: u32, y: u32| [(x / 2) as u8, (y / 2) as u8, 90];
        let picture = RgbImage::from_fn(320, 180, |x, y| Rgb(sky(x, y)));
        picture.save(from.path().join("bg_new@4x.png")).unwrap();
        let piece = RgbaImage::from_pixel(8, 8, Rgba([1, 2, 3, 4]));
        piece.save(from.path().join("button@8x.png")).unwrap();

        make(from.path(), to.path()).unwrap();

        let made = fs::read_dir(to.path()).unwrap();
        let made: Vec<_> = made.map(|file| file.unwrap().file_name()).collect();
        assert_eq!(made, ["bg_new.webp"]);
        let file = fs::read(to.path().join("bg_new.webp")).unwrap();
        assert_eq!(image::guess_format(&file).unwrap(), ImageFormat::WebP);
        // With an alpha, it would take a third more memory once it is unpacked.
        let DynamicImage::ImageRgb8(packed) = image::load_from_memory(&file).unwrap() else {
            panic!("it has an alpha");
        };
        assert_eq!(packed.dimensions(), picture.dimensions());
        let both = packed.as_raw().iter().zip(picture.as_raw());
        let lost: f64 = both.map(|(a, b)| f64::from(a.abs_diff(*b))).sum();
        let lost = lost / picture.as_raw().len() as f64;
        assert!(lost < 2.0, "it differs by {lost}");
    }

    #[test]
    fn a_folder_without_backgrounds_is_an_error() {
        let (from, to) = (TempDir::new().unwrap(), TempDir::new().unwrap());
        assert!(make(from.path(), to.path()).is_err());
    }
}
