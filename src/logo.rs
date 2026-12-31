//! The Kyanite logo on the left of the top bar (assets/logo.png, compiled in).

use crate::draw::Canvas;

static LANCE_PNG: &[u8] = include_bytes!("../assets/lance.png");
static LOGO_PNG: &[u8] = include_bytes!("../assets/logo.png");

#[derive(Clone)]
pub struct Logo {
    pub w: usize,
    pub h: usize,
    rgb: Vec<u32>, // premultiplied 0x00RRGGBB
    alpha: Vec<u8>,
}

impl Logo {
    /// `rgb` must be premultiplied by `alpha`.
    pub fn new(w: usize, h: usize, rgb: Vec<u32>, alpha: Vec<u8>) -> Logo {
        Logo { w, h, rgb, alpha }
    }

    /// The same shape filled with one colour.
    pub fn painted(mut self, c: u32) -> Logo {
        for (px, &a) in self.rgb.iter_mut().zip(&self.alpha) {
            let ch = |sh: u32| ((c >> sh) & 0xFF) * a as u32 / 255;
            *px = (ch(16) << 16) | (ch(8) << 8) | ch(0);
        }
        self
    }

    pub fn blit(&self, cv: &mut Canvas, x: i32, y: i32) {
        cv.blit_premul(x, y, self.w, self.h, &self.rgb, &self.alpha);
    }
}

/// The lance with its flag that splits the knights' top bar.
pub fn lance(height: usize) -> Option<Logo> {
    from_png(LANCE_PNG, height)
}

/// The embedded Kyanite logo, `height` pixels tall.
pub fn load(height: usize) -> Option<Logo> {
    from_png(LOGO_PNG, height)
}

/// Decode a PNG and scale it to `height` pixels (aspect ratio kept, area
/// average on premultiplied colours, so the edges stay clean). Also used for
/// the application icons.
pub fn from_png(bytes: &[u8], height: usize) -> Option<Logo> {
    let mut dec = png::Decoder::new(bytes);
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut rd = dec.read_info().ok()?;
    let mut buf = vec![0u8; rd.output_buffer_size()];
    let info = rd.next_frame(&mut buf).ok()?;
    let (sw, sh) = (info.width as usize, info.height as usize);
    if sw == 0 || sh == 0 || height == 0 {
        return None;
    }
    let ch = match info.color_type {
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        _ => return None,
    };
    let stride = info.line_size;
    // straight RGBA of one source pixel
    let get = |x: usize, y: usize| -> (u32, u32, u32, u32) {
        let p = &buf[y * stride + x * ch..y * stride + x * ch + ch];
        match ch {
            1 => (p[0] as u32, p[0] as u32, p[0] as u32, 255),
            2 => (p[0] as u32, p[0] as u32, p[0] as u32, p[1] as u32),
            3 => (p[0] as u32, p[1] as u32, p[2] as u32, 255),
            _ => (p[0] as u32, p[1] as u32, p[2] as u32, p[3] as u32),
        }
    };

    Some(scaled(sw, sh, height, get))
}

/// Straight ARGB pixels (as in `_NET_WM_ICON`) scaled to `height`.
pub fn from_argb(w: usize, h: usize, argb: &[u32], height: usize) -> Option<Logo> {
    if w == 0 || h == 0 || height == 0 || argb.len() < w * h {
        return None;
    }
    Some(scaled(w, h, height, |x, y| {
        let p = argb[y * w + x];
        ((p >> 16) & 0xFF, (p >> 8) & 0xFF, p & 0xFF, p >> 24)
    }))
}

fn scaled(sw: usize, sh: usize, height: usize, get: impl Fn(usize, usize) -> (u32, u32, u32, u32)) -> Logo {
    let th = height;
    let tw = ((sw * th + sh / 2) / sh).max(1);
    let mut rgb = Vec::with_capacity(tw * th);
    let mut alpha = Vec::with_capacity(tw * th);
    for dy in 0..th {
        let y0 = dy * sh / th;
        let y1 = (((dy + 1) * sh) / th).max(y0 + 1).min(sh);
        for dx in 0..tw {
            let x0 = dx * sw / tw;
            let x1 = (((dx + 1) * sw) / tw).max(x0 + 1).min(sw);
            let (mut r, mut g, mut b, mut a, mut n) = (0u64, 0u64, 0u64, 0u64, 0u64);
            for yy in y0..y1 {
                for xx in x0..x1 {
                    let (pr, pg, pb, pa) = get(xx, yy);
                    r += (pr * pa / 255) as u64;
                    g += (pg * pa / 255) as u64;
                    b += (pb * pa / 255) as u64;
                    a += pa as u64;
                    n += 1;
                }
            }
            let n = n.max(1);
            rgb.push((((r / n) as u32) << 16) | (((g / n) as u32) << 8) | ((b / n) as u32));
            alpha.push((a / n) as u8);
        }
    }
    Logo {
        w: tw,
        h: th,
        rgb,
        alpha,
    }
}
