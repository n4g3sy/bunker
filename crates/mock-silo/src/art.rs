//! Artwork painted from an id: the same picture on every run, a different one for every id.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};

use axum::body::Bytes;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::{ImageEncoder, Rgb, RgbImage, Rgba, RgbaImage};
use jiff::Timestamp;

/// Encoded pictures kept in memory, at most.
const CACHE_BYTES: usize = 48 * 1024 * 1024;
/// A signed link lasts at least this long.
const LINK_SECONDS: i64 = 4 * 3600;

/// FNV-1a: stable across builds, unlike the standard hasher.
pub(crate) fn hash(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |acc, b| (acc ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum ArtKind {
    Poster,
    Backdrop,
    Logo,
    Photo,
    Still,
}

impl ArtKind {
    const ALL: [ArtKind; 5] = [ArtKind::Poster, ArtKind::Backdrop, ArtKind::Logo, ArtKind::Photo, ArtKind::Still];

    pub fn name(self) -> &'static str {
        match self {
            ArtKind::Poster => "poster",
            ArtKind::Backdrop => "backdrop",
            ArtKind::Logo => "logo",
            ArtKind::Photo => "photo",
            ArtKind::Still => "still",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.name() == name)
    }

    /// The widths the server caches, smallest first.
    pub fn ladder(self) -> &'static [u32] {
        match self {
            ArtKind::Poster => &[300, 500, 1000],
            ArtKind::Backdrop => &[300, 780, 1280, 1920, 2560],
            ArtKind::Logo => &[500, 1280],
            ArtKind::Photo => &[300, 500],
            ArtKind::Still => &[300, 500, 1280],
        }
    }

    /// The width of `image_size=small|medium|large|original`.
    pub fn named(self, size: &str) -> u32 {
        let [small, medium, large, original] = match self {
            ArtKind::Poster => [300, 500, 1000, 1000],
            ArtKind::Backdrop => [300, 1920, 2560, 2560],
            ArtKind::Logo => [500, 500, 1280, 1280],
            ArtKind::Photo => [300, 500, 500, 500],
            ArtKind::Still => [300, 500, 1280, 1280],
        };
        match size {
            "small" => small,
            "large" => large,
            "original" => original,
            _ => medium,
        }
    }

    /// The narrowest cached width at least `wanted`, else the widest.
    pub fn rung(self, wanted: u32) -> u32 {
        let ladder = self.ladder();
        *ladder.iter().find(|&&w| w >= wanted).unwrap_or(&ladder[ladder.len() - 1])
    }

    fn height(self, width: u32) -> u32 {
        match self {
            ArtKind::Poster | ArtKind::Photo => width * 3 / 2,
            ArtKind::Backdrop | ArtKind::Still => width * 9 / 16,
            ArtKind::Logo => width * 2 / 5,
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            ArtKind::Logo => "png",
            _ => "jpg",
        }
    }

    pub fn content_type(self) -> &'static str {
        match self {
            ArtKind::Logo => "image/png",
            _ => "image/jpeg",
        }
    }
}

/// A signed, expiring path on this server. Rounded to the hour so that it stays the same
/// for a while and the client's cache is useful.
pub(crate) fn signed_path(path: &str) -> String {
    let expires = (Timestamp::now().as_second() / 3600 + 1) * 3600 + LINK_SECONDS;
    format!("{path}?exp={expires}&sig={}", signature(path, expires))
}

fn signature(path: &str, expires: i64) -> String {
    format!("{:016x}", hash(&format!("art-key{path}{expires}")))
}

pub(crate) fn signature_is_valid(path: &str, expires: &str, sig: &str) -> bool {
    expires.parse::<i64>().is_ok_and(|e| e > Timestamp::now().as_second() && signature(path, e) == sig)
}

pub(crate) fn url(kind: ArtKind, id: &str, width: u32) -> String {
    signed_path(&format!("/api/v2/artwork/{}/{id}/w{width}.{}", kind.name(), kind.extension()))
}

#[derive(Default)]
struct Cache {
    entries: HashMap<String, Bytes>,
    order: VecDeque<String>,
    bytes: usize,
}

#[derive(Default)]
pub(crate) struct Art {
    cache: Arc<Mutex<Cache>>,
    hashes: Mutex<HashMap<(ArtKind, String), String>>,
}

impl Art {
    /// The encoded picture, painted on first use.
    pub async fn get(&self, kind: ArtKind, id: &str, width: u32) -> Option<Bytes> {
        let key = format!("{}/{id}/{width}", kind.name());
        let id = id.to_owned();
        self.cached(key, move || encode(kind, &id, width)).await
    }

    /// A trickplay sheet: `grid` by `grid` tiles, the first `filled` of them painted.
    pub async fn sheet(&self, id: String, tile: (u32, u32), grid: u32, filled: u32) -> Option<Bytes> {
        let key = format!("sheet/{id}");
        self.cached(key, move || encode_sheet(&id, tile, grid, filled)).await
    }

    async fn cached(&self, key: String, paint: impl FnOnce() -> Option<Bytes> + Send + 'static) -> Option<Bytes> {
        let cache = Arc::clone(&self.cache);
        if let Some(found) = lock(&cache).entries.get(&key) {
            return Some(found.clone());
        }
        // Painting a wide backdrop takes long enough to hold up other requests.
        let painted = tokio::task::spawn_blocking(paint).await.ok().flatten()?;
        remember(&cache, key, painted.clone());
        Some(painted)
    }

    /// The `*_thumbhash` value: a tiny placeholder, base64.
    pub fn thumbhash(&self, kind: ArtKind, id: &str) -> String {
        let mut known = lock(&self.hashes);
        known
            .entry((kind, id.to_owned()))
            .or_insert_with(|| {
                let width = if kind.height(60) > 60 { 40 } else { 80 };
                let height = kind.height(width);
                let pixels = paint(kind, id, width, height).into_raw();
                let bytes = thumbhash::rgba_to_thumb_hash(width as usize, height as usize, &opaque(&pixels));
                base64::Engine::encode(&base64::engine::general_purpose::STANDARD, bytes)
            })
            .clone()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn remember(cache: &Mutex<Cache>, key: String, value: Bytes) {
    let mut cache = lock(cache);
    cache.bytes += value.len();
    if let Some(old) = cache.entries.insert(key.clone(), value) {
        cache.bytes -= old.len();
    } else {
        cache.order.push_back(key);
    }
    while cache.bytes > CACHE_BYTES {
        let Some(oldest) = cache.order.pop_front() else {
            return;
        };
        if let Some(gone) = cache.entries.remove(&oldest) {
            cache.bytes -= gone.len();
        }
    }
}

fn opaque(rgb: &[u8]) -> Vec<u8> {
    rgb.as_chunks::<3>().0.iter().flat_map(|&[r, g, b]| [r, g, b, 255]).collect()
}

fn encode(kind: ArtKind, id: &str, width: u32) -> Option<Bytes> {
    let height = kind.height(width);
    let mut out = Vec::new();
    if kind == ArtKind::Logo {
        let logo = paint_logo(id, width, height);
        PngEncoder::new(&mut out).write_image(&logo, width, height, image::ExtendedColorType::Rgba8).ok()?;
    } else {
        let picture = paint(kind, id, width, height);
        JpegEncoder::new_with_quality(&mut out, 84).encode_image(&picture).ok()?;
    }
    Some(Bytes::from(out))
}

fn encode_sheet(id: &str, (width, height): (u32, u32), grid: u32, filled: u32) -> Option<Bytes> {
    let mut sheet = RgbImage::new(width * grid, height * grid);
    for n in 0..filled.min(grid * grid) {
        let tile = paint(ArtKind::Still, &format!("{id}/{n}"), width, height);
        let (x, y) = ((n % grid) * width, (n / grid) * height);
        image::imageops::replace(&mut sheet, &tile, i64::from(x), i64::from(y));
    }
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, 80).encode_image(&sheet).ok()?;
    Some(Bytes::from(out))
}

/// Small deterministic generator (splitmix64).
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// In `[from, to)`.
    fn between(&mut self, from: f32, to: f32) -> f32 {
        from + (self.next() % 10_000) as f32 / 10_000.0 * (to - from)
    }
}

type Color = [f32; 3];

fn hsl(hue: f32, saturation: f32, lightness: f32) -> Color {
    let chroma = (1.0 - (2.0 * lightness - 1.0).abs()) * saturation;
    let sector = hue.rem_euclid(360.0) / 60.0;
    let x = chroma * (1.0 - (sector % 2.0 - 1.0).abs());
    let [r, g, b] = match sector as u32 {
        0 => [chroma, x, 0.0],
        1 => [x, chroma, 0.0],
        2 => [0.0, chroma, x],
        3 => [0.0, x, chroma],
        4 => [x, 0.0, chroma],
        _ => [chroma, 0.0, x],
    };
    let m = lightness - chroma / 2.0;
    [(r + m) * 255.0, (g + m) * 255.0, (b + m) * 255.0]
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

/// 1 inside a shape, 0 outside, with a soft edge of `soft` around distance zero.
fn cover(distance: f32, soft: f32) -> f32 {
    (0.5 - distance / soft).clamp(0.0, 1.0)
}

/// The layout of a picture, in units of its height.
struct Scene {
    sky_top: Color,
    sky_low: Color,
    glow: Color,
    ink: Color,
    sun: (f32, f32, f32),
    horizon: f32,
    ridges: [(f32, f32, f32, f32); 3],
    style: u64,
    figure: f32,
}

impl Scene {
    fn new(dice: &mut Dice, aspect: f32) -> Self {
        let hue = dice.between(0.0, 360.0);
        let turn = dice.between(30.0, 160.0);
        let dark = dice.between(0.10, 0.22);
        Self {
            sky_top: hsl(hue, dice.between(0.35, 0.6), dark),
            sky_low: hsl(hue + turn, dice.between(0.4, 0.7), dice.between(0.45, 0.66)),
            glow: hsl(hue + turn + 20.0, 0.8, 0.82),
            ink: hsl(hue - 20.0, 0.35, 0.07),
            sun: (dice.between(0.2, 0.8) * aspect, dice.between(0.18, 0.5), dice.between(0.05, 0.17)),
            horizon: dice.between(0.58, 0.74),
            ridges: std::array::from_fn(|_| {
                (dice.between(3.0, 9.0), dice.between(0.0, 6.3), dice.between(11.0, 23.0), dice.between(0.02, 0.09))
            }),
            style: dice.next() % 4,
            figure: dice.between(0.25, 0.75) * aspect,
        }
    }

    fn at(&self, x: f32, y: f32, px: f32) -> Color {
        let mut color = mix(self.sky_top, self.sky_low, y / self.horizon);
        let (sx, sy, r) = self.sun;
        let from_sun = ((x - sx).powi(2) + (y - sy).powi(2)).sqrt();
        color = mix(color, self.glow, (1.0 - from_sun / (r * 4.0)).max(0.0).powi(2) * 0.6);
        color = mix(color, self.glow, cover(from_sun - r, px * 1.5));
        match self.style {
            // Mountain ridges, each nearer and darker.
            0 => {
                for (layer, &(wave, phase, fine, height)) in (0_u8..).zip(&self.ridges) {
                    let base = self.horizon + f32::from(layer) * 0.09;
                    let top =
                        base - (x * wave + phase).sin().abs() * height * 1.6 - (x * fine + phase).sin() * height * 0.25;
                    let shade = mix(self.sky_low, self.ink, 0.45 + f32::from(layer) * 0.27);
                    color = mix(color, shade, cover(top - y, px * 1.5));
                }
            }
            // Water under the horizon, with broken reflections.
            1 => {
                if y > self.horizon {
                    let depth = (y - self.horizon) / (1.0 - self.horizon);
                    color = mix(self.sky_low, self.ink, 0.35 + depth * 0.6);
                    let ripple = ((y * 190.0).sin() + (y * 71.0 + x * 9.0).sin()) * 0.5;
                    let path = (1.0 - (x - sx).abs() / (r * (1.2 + depth * 3.0))).max(0.0);
                    color = mix(color, self.glow, path * ripple.max(0.0));
                }
            }
            // Arches, one inside the other.
            2 => {
                for ring in 0_u8..4 {
                    let radius = 0.62 - f32::from(ring) * 0.13;
                    let dx = x - self.figure;
                    let dy = (y - self.horizon).min(0.0);
                    let inside = cover((dx * dx + dy * dy).sqrt() - radius * 0.62, px * 1.5);
                    let shade = mix(self.ink, self.sky_low, f32::from(ring) * 0.22);
                    color = mix(color, shade, inside * f32::from(u8::from(y < 0.93)));
                }
                color = mix(color, self.ink, cover(0.93 - y, px * 1.5));
            }
            // Slanted shafts of light over a flat ground.
            _ => {
                let beam = ((x * 0.9 + y * 0.55) * 14.0 + self.ridges[0].1).sin();
                color = mix(color, self.glow, beam.max(0.0).powi(6) * 0.35 * (1.0 - y));
                color = mix(color, self.ink, cover(self.horizon + 0.08 - y, px * 1.5));
            }
        }
        // A lone figure gives the picture a scale.
        let ground = if self.style == 2 { 0.93 } else { self.horizon + 0.1 };
        let dx = x - self.figure;
        let head = (dx * dx + (y - (ground - 0.105)).powi(2)).sqrt() - 0.017;
        let body = (dx * dx / 0.55 + (y - (ground - 0.045)).powi(2) / 4.0).sqrt() - 0.027;
        mix(color, self.ink, cover(head.min(body), px * 1.5))
    }
}

/// A face that is nobody's: a head and shoulders against a soft ground.
struct Portrait {
    back: Color,
    light: Color,
    skin: Color,
    hair: Color,
    coat: Color,
    hair_size: f32,
}

impl Portrait {
    fn new(dice: &mut Dice) -> Self {
        let hue = dice.between(0.0, 360.0);
        Self {
            back: hsl(hue, 0.35, 0.22),
            light: hsl(hue + 40.0, 0.45, 0.55),
            skin: hsl(dice.between(16.0, 34.0), 0.45, dice.between(0.32, 0.74)),
            hair: hsl(dice.between(8.0, 45.0), 0.35, dice.between(0.08, 0.45)),
            coat: hsl(hue + dice.between(90.0, 270.0), 0.3, dice.between(0.15, 0.38)),
            hair_size: dice.between(1.04, 1.34),
        }
    }

    /// `x` from 0 to 2/3, `y` from 0 to 1.
    fn at(&self, x: f32, y: f32, px: f32) -> Color {
        let dx = x - 1.0 / 3.0;
        let lit = 1.0 - ((x - 0.1).powi(2) + (y - 0.15).powi(2)).sqrt();
        let mut color = mix(self.back, self.light, lit);
        let oval =
            |cy: f32, rx: f32, ry: f32| (((dx / rx).powi(2) + ((y - cy) / ry).powi(2)).sqrt() - 1.0) * rx.min(ry);
        let hair = oval(0.38, 0.16 * self.hair_size, 0.20 * self.hair_size);
        color = mix(color, self.hair, cover(hair, px * 1.5));
        color = mix(color, self.coat, cover(oval(1.05, 0.34, 0.36), px * 1.5));
        let neck = (dx.abs() - 0.055).max((y - 0.64).abs() - 0.1);
        color = mix(color, mix(self.skin, self.hair, 0.2), cover(neck, px * 1.5));
        let face = oval(0.42, 0.135, 0.175);
        let shade = mix(self.skin, self.hair, (dx * 2.2).max(0.0));
        mix(color, shade, cover(face, px * 1.5))
    }
}

fn paint(kind: ArtKind, id: &str, width: u32, height: u32) -> RgbImage {
    // Poster, backdrop and logo of a title share their seed, hence their colours.
    let mut dice = Dice(hash(id));
    let aspect = width as f32 / height as f32;
    let px = 1.0 / height as f32;
    let scene = Scene::new(&mut dice, aspect);
    let portrait = Portrait::new(&mut dice);
    RgbImage::from_fn(width, height, |ix, iy| {
        let (x, y) = (ix as f32 * px, iy as f32 * px);
        let color = if kind == ArtKind::Photo { portrait.at(x, y, px) } else { scene.at(x, y, px) };
        let vignette = 1.0 - ((x / aspect - 0.5).powi(2) + (y - 0.5).powi(2)) * 0.55;
        // Grain hides the banding of flat gradients.
        let grain = (ix.wrapping_mul(73_856_093) ^ iy.wrapping_mul(19_349_663)) % 1009;
        let grain = (grain % 11) as f32 - 5.0;
        Rgb(color.map(|c| (c * vignette + grain).clamp(0.0, 255.0) as u8))
    })
}

/// A wordmark without letters: an emblem and strokes of uneven widths, on transparency.
fn paint_logo(id: &str, width: u32, height: u32) -> RgbaImage {
    let mut dice = Dice(hash(id) ^ 0x006c_6f67_6f00);
    let px = 1.0 / height as f32;
    let aspect = width as f32 / height as f32;
    let emblem = dice.next() % 3;
    let mut strokes = Vec::new();
    let mut at = 0.95;
    while at < aspect - 0.2 {
        let wide = dice.between(0.07, 0.24).min(aspect - 0.1 - at);
        strokes.push((at, wide, dice.between(0.0, 0.16)));
        at += wide + 0.055;
    }
    RgbaImage::from_fn(width, height, |ix, iy| {
        let (x, y) = (ix as f32 * px, iy as f32 * px);
        let (dx, dy) = (x - 0.5, y - 0.5);
        let mark = match emblem {
            0 => ((dx * dx + dy * dy).sqrt() - 0.26).abs() - 0.055,
            1 => dx.abs() + dy.abs() - 0.32,
            _ => (dx.abs() - 0.24).max(dy.abs() - 0.24),
        };
        let distance = strokes.iter().fold(mark, |best, &(from, wide, drop)| {
            let across = (from - x).max(x - from - wide);
            let along = (0.3 + drop - y).max(y - 0.7);
            best.min(across.max(along))
        });
        Rgba([244, 241, 234, (cover(distance, px * 1.5) * 255.0) as u8])
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_id_same_picture() {
        let paint = |id| encode(ArtKind::Poster, id, 300);
        assert_eq!(paint("a"), paint("a"));
        assert_ne!(paint("a"), paint("b"));
    }

    #[test]
    fn widths_snap_to_the_ladder() {
        assert_eq!(ArtKind::Poster.rung(301), 500);
        assert_eq!(ArtKind::Poster.rung(5000), 1000);
    }

    #[test]
    fn links_are_signed() {
        let link = signed_path("/x");
        let (path, query) = link.split_once('?').unwrap();
        let (exp, sig) = query.split_once("&sig=").unwrap();
        let exp = exp.strip_prefix("exp=").unwrap();
        assert!(signature_is_valid(path, exp, sig));
        assert!(!signature_is_valid("/y", exp, sig));
    }
}
