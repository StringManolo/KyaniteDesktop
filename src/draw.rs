//! Tiny software renderer: a 0x00RRGGBB pixel buffer with rectangles,
//! vertical gradients and anti-aliased text (fontdue).

use std::collections::HashMap;

fn lerp(a: u32, b: u32, t: f32) -> u32 {
    let ch = |s: u32| -> u32 {
        let ca = ((a >> s) & 0xFF) as f32;
        let cb = ((b >> s) & 0xFF) as f32;
        (ca + (cb - ca) * t).round() as u32
    };
    (ch(16) << 16) | (ch(8) << 8) | ch(0)
}

pub struct Canvas {
    pub w: usize,
    pub h: usize,
    pub buf: Vec<u32>,
    /// Coverage of what was drawn (only when asked for): the window of a bar is
    /// shaped to it.
    pub mask: Option<Vec<u8>>,
}

impl Canvas {
    pub fn new(w: usize, h: usize) -> Canvas {
        Canvas {
            w,
            h,
            buf: vec![0; w * h],
            mask: None,
        }
    }

    pub fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: u32) {
        let y0 = y.max(0);
        let y1 = (y + h).min(self.h as i32);
        let x0 = x.max(0);
        let x1 = (x + w).min(self.w as i32);
        for yy in y0..y1 {
            let row = yy as usize * self.w;
            for xx in x0..x1 {
                self.buf[row + xx as usize] = c;
                if let Some(m) = self.mask.as_mut() {
                    m[row + xx as usize] = 255;
                }
            }
        }
    }

    pub fn vgrad(&mut self, x: i32, y: i32, w: i32, h: i32, a: u32, b: u32) {
        for i in 0..h {
            let t = if h > 1 { i as f32 / (h - 1) as f32 } else { 0.0 };
            self.rect(x, y + i, w, 1, lerp(a, b, t));
        }
    }

    pub fn border(&mut self, x: i32, y: i32, w: i32, h: i32, c: u32) {
        self.rect(x, y, w, 1, c);
        self.rect(x, y + h - 1, w, 1, c);
        self.rect(x, y, 1, h, c);
        self.rect(x + w - 1, y, 1, h, c);
    }

    /// Filled rectangle with rounded, smoothed corners.
    pub fn round(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, c: u32) {
        let r = r.min(w / 2).min(h / 2).max(0);
        self.rect(x, y + r, w, h - 2 * r, c);
        self.rect(x + r, y, w - 2 * r, r, c);
        self.rect(x + r, y + h - r, w - 2 * r, r, c);
        for dy in 0..r {
            for dx in 0..r {
                let (fx, fy) = (r as f32 - dx as f32 - 0.5, r as f32 - dy as f32 - 0.5);
                let a = (r as f32 + 0.5 - (fx * fx + fy * fy).sqrt()).clamp(0.0, 1.0);
                if a == 0.0 {
                    continue;
                }
                let a = (a * 255.0) as u8;
                for (px, py) in [(x + dx, y + dy), (x + w - 1 - dx, y + dy), (x + dx, y + h - 1 - dy), (x + w - 1 - dx, y + h - 1 - dy)] {
                    self.blend(px, py, c, a);
                }
            }
        }
    }

    /// A smooth straight stroke `width` pixels thick, with round ends.
    pub fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, width: f32, c: u32) {
        let r = width / 2.0;
        let (dx, dy) = (x1 - x0, y1 - y0);
        let len2 = (dx * dx + dy * dy).max(1e-6);
        for py in (y0.min(y1) - r - 1.0) as i32..=(y0.max(y1) + r + 1.0) as i32 {
            for px in (x0.min(x1) - r - 1.0) as i32..=(x0.max(x1) + r + 1.0) as i32 {
                let (fx, fy) = (px as f32 + 0.5 - x0, py as f32 + 0.5 - y0);
                let t = ((fx * dx + fy * dy) / len2).clamp(0.0, 1.0);
                let d = ((fx - t * dx).powi(2) + (fy - t * dy).powi(2)).sqrt();
                let a = (r + 0.5 - d).clamp(0.0, 1.0);
                self.blend(px, py, c, (a * 255.0) as u8);
            }
        }
    }

    /// Like `round`, with the colour chosen for each point (relative to x, y).
    pub fn round_with(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, color: impl Fn(i32, i32) -> u32) {
        let r = r.min(w / 2).min(h / 2).max(0);
        for dy in 0..h.max(0) {
            let cy = dy.min(h - 1 - dy);
            for dx in 0..w.max(0) {
                let cx = dx.min(w - 1 - dx);
                let a = if cx < r && cy < r {
                    let (fx, fy) = (r as f32 - cx as f32 - 0.5, r as f32 - cy as f32 - 0.5);
                    (r as f32 + 0.5 - (fx * fx + fy * fy).sqrt()).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                self.blend(x + dx, y + dy, color(dx, dy), (a * 255.0) as u8);
            }
        }
    }

    /// Draw an image whose colours are premultiplied by its alpha.
    pub fn blit_premul(&mut self, x: i32, y: i32, w: usize, h: usize, rgb: &[u32], alpha: &[u8]) {
        for yy in 0..h {
            for xx in 0..w {
                let i = yy * w + xx;
                let a = alpha[i] as u32;
                if a == 0 {
                    continue;
                }
                let (dx, dy) = (x + xx as i32, y + yy as i32);
                if dx < 0 || dy < 0 || dx >= self.w as i32 || dy >= self.h as i32 {
                    continue;
                }
                let di = dy as usize * self.w + dx as usize;
                let d = self.buf[di];
                let s = rgb[i];
                let ch = |sh: u32| -> u32 {
                    let sc = (s >> sh) & 0xFF;
                    let dc = (d >> sh) & 0xFF;
                    (sc + (dc * (255 - a) + 127) / 255).min(255)
                };
                self.buf[di] = (ch(16) << 16) | (ch(8) << 8) | ch(0);
                self.cover(di, a);
            }
        }
    }

    pub fn blend(&mut self, x: i32, y: i32, c: u32, a: u8) {
        if a == 0 || x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
            return;
        }
        let i = y as usize * self.w + x as usize;
        let d = self.buf[i];
        let a32 = a as u32;
        let mix = |s: u32| -> u32 {
            let dc = (d >> s) & 0xFF;
            let sc = (c >> s) & 0xFF;
            (dc * (255 - a32) + sc * a32 + 127) / 255
        };
        self.buf[i] = (mix(16) << 16) | (mix(8) << 8) | mix(0);
        self.cover(i, a32);
    }

    fn cover(&mut self, i: usize, a: u32) {
        if let Some(m) = self.mask.as_mut() {
            let old = m[i] as u32;
            m[i] = (a + (old * (255 - a) + 127) / 255).min(255) as u8;
        }
    }

    /// Fill a polygon (even-odd rule), smoothed, with opacity `alpha`.
    pub fn poly(&mut self, pts: &[(f32, f32)], c: u32, alpha: u8) {
        if pts.len() < 3 {
            return;
        }
        let min = |f: fn(&(f32, f32)) -> f32| pts.iter().map(f).fold(f32::MAX, f32::min);
        let max = |f: fn(&(f32, f32)) -> f32| pts.iter().map(f).fold(f32::MIN, f32::max);
        let x0 = (min(|p| p.0).floor() as i32).max(0);
        let x1 = (max(|p| p.0).ceil() as i32).min(self.w as i32);
        let y0 = (min(|p| p.1).floor() as i32).max(0);
        let y1 = (max(|p| p.1).ceil() as i32).min(self.h as i32);
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let mut row = vec![0u16; (x1 - x0) as usize];
        let mut xs: Vec<f32> = Vec::new();
        for y in y0..y1 {
            row.iter_mut().for_each(|v| *v = 0);
            for s in 0..4 {
                let fy = y as f32 + (s as f32 + 0.5) / 4.0;
                xs.clear();
                for i in 0..pts.len() {
                    let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
                    if (a.1 <= fy) != (b.1 <= fy) {
                        xs.push(a.0 + (fy - a.1) / (b.1 - a.1) * (b.0 - a.0));
                    }
                }
                xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                for span in xs.chunks_exact(2) {
                    let (l, r) = (span[0].max(x0 as f32), span[1].min(x1 as f32));
                    if r <= l {
                        continue;
                    }
                    for x in l.floor() as i32..r.ceil() as i32 {
                        let part = (r.min(x as f32 + 1.0) - l.max(x as f32)).clamp(0.0, 1.0);
                        row[(x - x0) as usize] += (part * 64.0) as u16;
                    }
                }
            }
            for (i, &v) in row.iter().enumerate() {
                if v > 0 {
                    let a = (v.min(256) as u32 * alpha as u32) / 256;
                    self.blend(x0 + i as i32, y, c, a as u8);
                }
            }
        }
    }

    /// The soft shadow of a rounded box: black, fading out over `spread` pixels.
    pub fn shadow(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, spread: i32, alpha: u8) {
        let s = spread.max(1);
        let r = r.min(w / 2).min(h / 2).max(0) as f32;
        let (hw, hh) = (w as f32 / 2.0, h as f32 / 2.0);
        let (cx, cy) = (x as f32 + hw, y as f32 + hh);
        for py in y - s..y + h + s {
            for px in x - s..x + w + s {
                // distance to the edge of the rounded box
                let dx = (px as f32 + 0.5 - cx).abs() - (hw - r);
                let dy = (py as f32 + 0.5 - cy).abs() - (hh - r);
                let d = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - r;
                let a = (1.0 - d.max(0.0) / s as f32).clamp(0.0, 1.0);
                self.blend(px, py, 0, (a * a * alpha as f32) as u8);
            }
        }
    }

    /// A smooth disc, or a ring `width` pixels thick when `width` > 0.
    pub fn circle(&mut self, cx: f32, cy: f32, r: f32, width: f32, c: u32, alpha: u8) {
        for y in (cy - r - 1.0) as i32..=(cy + r + 1.0) as i32 {
            for x in (cx - r - 1.0) as i32..=(cx + r + 1.0) as i32 {
                let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
                let mut a = (r + 0.5 - d).clamp(0.0, 1.0);
                if width > 0.0 {
                    a = a.min((d - (r - width) + 0.5).clamp(0.0, 1.0));
                }
                self.blend(x, y, c, (a * alpha as f32) as u8);
            }
        }
    }

    /// A vertical fade: opacity goes from `a_top` to `a_bottom`.
    pub fn fade(&mut self, x: i32, y: i32, w: i32, h: i32, c: u32, a_top: u8, a_bottom: u8) {
        for i in 0..h.max(0) {
            let t = if h > 1 { i as f32 / (h - 1) as f32 } else { 0.0 };
            let a = (a_top as f32 + (a_bottom as f32 - a_top as f32) * t).round() as u8;
            for xx in x..x + w {
                self.blend(xx, y + i, c, a);
            }
        }
    }

    /// A horizontal hairline fading from opacity `a_left` to `a_right`.
    pub fn hfade(&mut self, x: i32, y: i32, w: i32, h: i32, c: u32, a_left: u8, a_right: u8) {
        for i in 0..w.max(0) {
            let t = if w > 1 { i as f32 / (w - 1) as f32 } else { 0.0 };
            let a = (a_left as f32 + (a_right as f32 - a_left as f32) * t).round() as u8;
            for yy in y..y + h {
                self.blend(x + i, yy, c, a);
            }
        }
    }
}

pub struct Text {
    font: fontdue::Font,
    px: f32,
    cache: HashMap<char, (fontdue::Metrics, Vec<u8>)>,
    ascent: i32,
    descent: i32, // negative
}

impl Text {
    pub fn new(bytes: &[u8], px: f32) -> Result<Text, String> {
        let font = fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default())
            .map_err(|e| e.to_string())?;
        let (ascent, descent) = match font.horizontal_line_metrics(px) {
            Some(l) => (l.ascent.round() as i32, l.descent.round() as i32),
            None => ((px * 0.9) as i32, -((px * 0.25) as i32)),
        };
        Ok(Text {
            font,
            px,
            cache: HashMap::new(),
            ascent,
            descent,
        })
    }

    /// Baseline y so that text is vertically centred in a box [y, y+h).
    pub fn baseline(&self, y: i32, h: i32) -> i32 {
        y + (h - (self.ascent - self.descent)) / 2 + self.ascent
    }

    fn norm(&self, c: char) -> char {
        if c.is_control() {
            ' '
        } else if self.font.lookup_glyph_index(c) == 0 {
            '?'
        } else {
            c
        }
    }

    fn ensure(&mut self, c: char) {
        if !self.cache.contains_key(&c) {
            let g = self.font.rasterize(c, self.px);
            self.cache.insert(c, g);
        }
    }

    fn advance(&mut self, c: char) -> f32 {
        let c = self.norm(c);
        self.ensure(c);
        self.cache[&c].0.advance_width
    }

    pub fn measure(&mut self, s: &str) -> i32 {
        let mut w = 0.0f32;
        for c in s.chars() {
            w += self.advance(c);
        }
        w.round() as i32
    }

    /// Truncate with an ellipsis so the text fits in `max_w` pixels.
    pub fn fit(&mut self, s: &str, max_w: i32) -> String {
        if self.measure(s) <= max_w {
            return s.to_string();
        }
        let ell_w = self.measure("…");
        let mut out = String::new();
        let mut w = 0.0f32;
        for c in s.chars() {
            let a = self.advance(c);
            if (w + a).round() as i32 + ell_w > max_w {
                break;
            }
            out.push(c);
            w += a;
        }
        out.push('…');
        out
    }

    pub fn draw(&mut self, cv: &mut Canvas, x: i32, baseline: i32, s: &str, color: u32) {
        let mut pen = x as f32;
        for c in s.chars() {
            let c = self.norm(c);
            self.ensure(c);
            let (m, bmp) = &self.cache[&c];
            let gx = pen.round() as i32 + m.xmin;
            let gy = baseline - m.height as i32 - m.ymin;
            for row in 0..m.height {
                for col in 0..m.width {
                    let a = bmp[row * m.width + col];
                    if a > 0 {
                        cv.blend(gx + col as i32, gy + row as i32, color, a);
                    }
                }
            }
            pen += m.advance_width;
        }
    }
}
