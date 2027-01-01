//! The drawing primitives of `assets/toys-arena-mockup.html`.

use image::{Pixel, Rgba, RgbaImage};

pub const OUTLINE: Rgba<u8> = hex(0x0d0b14);

pub const fn hex(rgb: u32) -> Rgba<u8> {
    let [_, r, g, b] = rgb.to_be_bytes();
    Rgba([r, g, b, 255])
}

pub fn alpha(rgb: u32, a: u8) -> Rgba<u8> {
    let [r, g, b, _] = hex(rgb).0;
    Rgba([r, g, b, a])
}

/// `Math.round` of JavaScript, so that ported coordinates land on the same pixels.
fn round(v: f32) -> i32 {
    (v + 0.5).floor() as i32
}

pub struct Pen(pub RgbaImage);

impl Pen {
    pub fn new(width: u32, height: u32) -> Self {
        Self(RgbaImage::new(width, height))
    }

    fn dot(&mut self, colour: Rgba<u8>, x: i32, y: i32) {
        if let (Ok(x), Ok(y)) = (u32::try_from(x), u32::try_from(y))
            && let Some(pixel) = self.0.get_pixel_mut_checked(x, y)
        {
            pixel.blend(&colour);
        }
    }

    pub fn rect(&mut self, colour: Rgba<u8>, x: f32, y: f32, width: f32, height: f32) {
        let (x, y) = (round(x), round(y));
        for j in 0..round(height) {
            for i in 0..round(width) {
                self.dot(colour, x + i, y + j);
            }
        }
    }

    pub fn ellipse(&mut self, colour: Rgba<u8>, cx: f32, cy: f32, rx: f32, ry: f32) {
        for j in -(ry.floor() as i32)..=ry.floor() as i32 {
            let level = (j * j) as f32 / ((ry + 0.4) * (ry + 0.4));
            let half = round(rx * (1.0 - level).max(0.0).sqrt());
            for i in -half..=half {
                self.dot(colour, round(cx) + i, round(cy) + j);
            }
        }
    }

    pub fn disc(&mut self, colour: Rgba<u8>, cx: f32, cy: f32, r: f32) {
        self.ellipse(colour, cx, cy, r, r);
    }

    pub fn line(&mut self, colour: Rgba<u8>, from: (f32, f32), to: (f32, f32), thickness: f32) {
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let steps = dx.abs().max(dy.abs()).max(1.0);
        for i in 0..=steps as u32 {
            let t = i as f32 / steps;
            self.rect(
                colour,
                from.0 + dx * t,
                from.1 + dy * t,
                thickness,
                thickness,
            );
        }
    }

    /// Replaces the right half with a mirror image of the left one.
    pub fn mirror(&mut self) {
        let width = self.0.width();
        for y in 0..self.0.height() {
            for x in 0..width / 2 {
                let pixel = *self.0.get_pixel(x, y);
                self.0.put_pixel(width - 1 - x, y, pixel);
            }
        }
    }

    /// Surrounds everything drawn so far with a one pixel dark line.
    pub fn outline(&mut self) {
        self.outline_of(OUTLINE);
    }

    /// An outline of another colour, for what would be lost on a dark ground.
    pub fn outline_of(&mut self, colour: Rgba<u8>) {
        let source = self.0.clone();
        let solid = |x: Option<u32>, y: Option<u32>| {
            x.zip(y)
                .and_then(|(x, y)| source.get_pixel_checked(x, y))
                .is_some_and(|p| p.0[3] > 0)
        };
        for (x, y, pixel) in self.0.enumerate_pixels_mut() {
            let (cx, cy) = (Some(x), Some(y));
            if !solid(cx, cy)
                && (solid(x.checked_sub(1), cy)
                    || solid(Some(x + 1), cy)
                    || solid(cx, y.checked_sub(1))
                    || solid(cx, Some(y + 1)))
            {
                *pixel = colour;
            }
        }
    }
}

/// The mulberry32 generator of the sketch: the same seed always draws the same grain.
pub struct Rng(pub u32);

impl Rng {
    pub fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x6D2B_79F5);
        let s = self.0;
        let mut t = (s ^ (s >> 15)).wrapping_mul(1 | s);
        t = t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t)) ^ t;
        ((t ^ (t >> 14)) as f64 / 4_294_967_296.0) as f32
    }
}
