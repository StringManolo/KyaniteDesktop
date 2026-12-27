//! Icons for the desktop (and the panel): the PNG named by the `Icon=` key of
//! a .desktop file when one is installed, otherwise a generated icon (a
//! coloured tile with the first letter, a folder, a document).
//! SVG icons are not supported (there is no SVG decoder in the binary).

use std::collections::HashMap;
use std::path::Path;

use crate::draw::{Canvas, Text};
use crate::logo::{self, Logo};
use crate::util;

const SIZES: [&str; 7] = [
    "48x48", "64x64", "128x128", "96x96", "72x72", "256x256", "32x32",
];
const MAX_PNG_BYTES: u64 = 4 << 20;

const TILES: [(u32, u32); 8] = [
    (0x4C9AD8, 0x2E6FA8),
    (0x55B88A, 0x2F8A5F),
    (0xE0894A, 0xB8602A),
    (0xB46FD0, 0x8446A6),
    (0xD8596B, 0xA93548),
    (0x4FBFC9, 0x2A8C97),
    (0xC9B04C, 0x9A8326),
    (0x7A8CA0, 0x516476),
];

fn data_dirs() -> Vec<String> {
    let mut v = Vec::new();
    match std::env::var("XDG_DATA_HOME") {
        Ok(d) if !d.is_empty() => v.push(d.trim_end_matches('/').to_string()),
        _ => v.push(format!("{}/.local/share", util::home())),
    }
    let xdg = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".to_string());
    for d in xdg.split(':') {
        if !d.is_empty() {
            v.push(d.trim_end_matches('/').to_string());
        }
    }
    v
}

/// Path of the PNG for an `Icon=` value: an absolute path, or a name looked up
/// in the hicolor theme and in pixmaps.
fn find_png(name: &str) -> Option<String> {
    if name.starts_with('/') {
        return if name.ends_with(".png") && Path::new(name).is_file() {
            Some(name.to_string())
        } else {
            None
        };
    }
    let name = name.strip_suffix(".png").unwrap_or(name);
    if name.is_empty() || name.contains('/') {
        return None;
    }
    for d in data_dirs() {
        for s in SIZES {
            let p = format!("{}/icons/hicolor/{}/apps/{}.png", d, s, name);
            if Path::new(&p).is_file() {
                return Some(p);
            }
        }
        for sub in ["pixmaps", "icons"] {
            let p = format!("{}/{}/{}.png", d, sub, name);
            if Path::new(&p).is_file() {
                return Some(p);
            }
        }
    }
    None
}

fn load_png(path: &str, size: usize) -> Option<Logo> {
    let meta = std::fs::metadata(path).ok()?;
    if meta.len() > MAX_PNG_BYTES {
        return None;
    }
    let data = std::fs::read(path).ok()?;
    logo::from_png(&data, size)
}

/// Opacity (0-255) of a pixel of a square with rounded corners.
fn corner_alpha(px: f32, py: f32, s: f32, r: f32) -> u8 {
    let cx = if px < r {
        r - px
    } else if px > s - r {
        px - (s - r)
    } else {
        0.0
    };
    let cy = if py < r {
        r - py
    } else if py > s - r {
        py - (s - r)
    } else {
        0.0
    };
    let d = (cx * cx + cy * cy).sqrt() - r; // > 0 outside the arc
    ((0.5 - d).clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Coloured rounded tile with the first letter of the name.
fn tile(name: &str, size: usize) -> Logo {
    let sum = name
        .bytes()
        .fold(0usize, |a, b| a.wrapping_mul(31).wrapping_add(b as usize));
    let (ca, cb) = TILES[sum % TILES.len()];
    let mut cv = Canvas::new(size, size);
    cv.vgrad(0, 0, size as i32, size as i32, ca, cb);
    let letter = name
        .chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().next().unwrap_or(c))
        .unwrap_or('?')
        .to_string();
    if let Ok(mut t) = Text::new(crate::panel::FONT, (size as f32 * 0.55).max(8.0)) {
        let w = t.measure(&letter);
        let base = t.baseline(0, size as i32);
        t.draw(&mut cv, (size as i32 - w) / 2, base, &letter, 0xFFFFFF);
    }
    round_logo(&cv, size)
}

/// The icon of terminals: a dark rounded tile with the ">_" prompt.
fn terminal_tile(size: usize) -> Logo {
    let mut cv = Canvas::new(size, size);
    cv.vgrad(0, 0, size as i32, size as i32, 0x252C36, 0x12161B);
    if let Ok(mut t) = Text::new(crate::panel::FONT, (size as f32 * 0.5).max(8.0)) {
        let label = ">_";
        let w = t.measure(label);
        let base = t.baseline(0, size as i32);
        t.draw(&mut cv, (size as i32 - w) / 2, base, label, 0x5BC0EB);
    }
    round_logo(&cv, size)
}

/// Is this application a terminal emulator (by icon or name)?
fn is_terminal(icon: &str, name: &str) -> bool {
    let n = name.trim().to_lowercase();
    icon == "kyanite-terminal"
        || icon.contains("xterm")
        || icon.contains("urxvt")
        || icon.ends_with("terminal")
        || n == "terminal"
        || n.contains("xterm")
        || n.ends_with(" terminal")
        || n.ends_with("term")
}

/// Square canvas -> logo with rounded corners.
fn round_logo(cv: &Canvas, size: usize) -> Logo {
    let r = (size as f32 * 0.18).max(2.0);
    let mut rgb = vec![0u32; size * size];
    let mut alpha = vec![0u8; size * size];
    for y in 0..size {
        for x in 0..size {
            let a = corner_alpha(x as f32 + 0.5, y as f32 + 0.5, size as f32, r);
            if a == 0 {
                continue;
            }
            let c = cv.buf[y * size + x];
            let ch = |s: u32| -> u32 { (((c >> s) & 0xFF) * a as u32 + 127) / 255 };
            rgb[y * size + x] = (ch(16) << 16) | (ch(8) << 8) | ch(0);
            alpha[y * size + x] = a;
        }
    }
    Logo::new(size, size, rgb, alpha)
}

/// A square image with a transparent background, painted with rectangles.
struct Layer {
    s: usize,
    rgb: Vec<u32>,
    alpha: Vec<u8>,
}

impl Layer {
    fn new(s: usize) -> Layer {
        Layer {
            s,
            rgb: vec![0; s * s],
            alpha: vec![0; s * s],
        }
    }

    /// Opaque rectangle; the size is given as fractions of the image.
    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, c: u32) {
        let s = self.s as f32;
        let x0 = (x * s).round().max(0.0) as usize;
        let y0 = (y * s).round().max(0.0) as usize;
        let x1 = (((x + w) * s).round().max(0.0) as usize).max(x0 + 1).min(self.s);
        let y1 = (((y + h) * s).round().max(0.0) as usize).max(y0 + 1).min(self.s);
        for yy in y0..y1 {
            for xx in x0..x1 {
                self.rgb[yy * self.s + xx] = c;
                self.alpha[yy * self.s + xx] = 255;
            }
        }
    }

    fn into_logo(self) -> Logo {
        Logo::new(self.s, self.s, self.rgb, self.alpha)
    }
}

fn folder(size: usize) -> Logo {
    let mut l = Layer::new(size);
    l.rect(0.06, 0.20, 0.40, 0.16, 0xC98F2E);
    l.rect(0.04, 0.30, 0.92, 0.60, 0xE3A93E);
    l.rect(0.04, 0.40, 0.92, 0.50, 0xF2C25B);
    l.rect(0.04, 0.88, 0.92, 0.02, 0xB5791F);
    l.into_logo()
}

fn document(size: usize) -> Logo {
    let mut l = Layer::new(size);
    l.rect(0.20, 0.06, 0.60, 0.88, 0x8A939B);
    l.rect(0.23, 0.09, 0.54, 0.82, 0xF4F6F8);
    l.rect(0.62, 0.06, 0.18, 0.18, 0xC9D0D6);
    for k in 0..4 {
        l.rect(0.30, 0.34 + 0.13 * k as f32, 0.40, 0.04, 0x9AA5AE);
    }
    l.into_logo()
}

/// Icon factory with a cache (decoding a PNG is not free).
pub struct Icons {
    map: HashMap<String, Logo>,
}

impl Icons {
    pub fn new() -> Icons {
        Icons {
            map: HashMap::new(),
        }
    }

    /// Icon of an application: its PNG, or a tile with the first letter.
    pub fn app(&mut self, icon: &str, name: &str, size: usize) -> Logo {
        let key = format!("a\0{}\0{}\0{}", icon, name, size);
        if let Some(l) = self.map.get(&key) {
            return l.clone();
        }
        let l = if is_terminal(icon, name) {
            terminal_tile(size)
        } else {
            find_png(icon)
                .and_then(|p| load_png(&p, size))
                .unwrap_or_else(|| tile(name, size))
        };
        self.map.insert(key, l.clone());
        l
    }

    /// Icon compiled into the binary (the store); `key` identifies it in the cache.
    /// Falls back to a tile with the first letter when `png` is empty or broken.
    pub fn embedded(&mut self, key: &str, png: &[u8], name: &str, size: usize) -> Logo {
        let key = format!("e\0{}\0{}", key, size);
        if let Some(l) = self.map.get(&key) {
            return l.clone();
        }
        let l = logo::from_png(png, size).unwrap_or_else(|| tile(name, size));
        self.map.insert(key, l.clone());
        l
    }

    pub fn folder(&mut self, size: usize) -> Logo {
        let key = format!("d\0{}", size);
        if let Some(l) = self.map.get(&key) {
            return l.clone();
        }
        let l = folder(size);
        self.map.insert(key, l.clone());
        l
    }

    pub fn file(&mut self, size: usize) -> Logo {
        let key = format!("f\0{}", size);
        if let Some(l) = self.map.get(&key) {
            return l.clone();
        }
        let l = document(size);
        self.map.insert(key, l.clone());
        l
    }
}
