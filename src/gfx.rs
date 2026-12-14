//! Image decoding (PNG, JPEG), resampling and wallpaper rendering.
//! Pure Rust, no ImageMagick.

use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use crate::config::Mode;

/// Opaque image, pixels are 0x00RRGGBB.
#[derive(Clone)]
pub struct Img {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u32>,
}

impl Img {
    pub fn filled(w: usize, h: usize, c: u32) -> Img {
        Img {
            w,
            h,
            px: vec![c; w * h],
        }
    }
}

// ------------------------------------------------------------
// Decoding
// ------------------------------------------------------------

fn over_black(r: u8, g: u8, b: u8, a: u8) -> u32 {
    let a = a as u32;
    let f = |c: u8| -> u32 { (c as u32 * a + 127) / 255 };
    (f(r) << 16) | (f(g) << 8) | f(b)
}

fn decode_png(path: &Path) -> Result<Img, String> {
    let f = File::open(path).map_err(|e| e.to_string())?;
    let mut dec = png::Decoder::new(BufReader::new(f));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut rd = dec.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; rd.output_buffer_size()];
    let info = rd.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let (w, h) = (info.width as usize, info.height as usize);
    let ch = match info.color_type {
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        _ => return Err("unsupported PNG colour type".to_string()),
    };
    let stride = info.line_size;
    let mut px = Vec::with_capacity(w * h);
    for y in 0..h {
        let row = &buf[y * stride..y * stride + w * ch];
        for x in 0..w {
            let p = &row[x * ch..x * ch + ch];
            let (r, g, b, a) = match ch {
                1 => (p[0], p[0], p[0], 255),
                2 => (p[0], p[0], p[0], p[1]),
                3 => (p[0], p[1], p[2], 255),
                _ => (p[0], p[1], p[2], p[3]),
            };
            px.push(over_black(r, g, b, a));
        }
    }
    Ok(Img { w, h, px })
}

fn decode_jpeg(path: &Path) -> Result<Img, String> {
    let f = File::open(path).map_err(|e| e.to_string())?;
    let mut d = jpeg_decoder::Decoder::new(BufReader::new(f));
    let data = d.decode().map_err(|e| e.to_string())?;
    let info = d.info().ok_or("JPEG without header info")?;
    let (w, h) = (info.width as usize, info.height as usize);
    let ch = match info.pixel_format {
        jpeg_decoder::PixelFormat::L8 => 1,
        jpeg_decoder::PixelFormat::RGB24 => 3,
        _ => return Err("unsupported JPEG pixel format".to_string()),
    };
    if data.len() < w * h * ch {
        return Err("truncated JPEG data".to_string());
    }
    let mut px = Vec::with_capacity(w * h);
    for i in 0..w * h {
        let p = &data[i * ch..i * ch + ch];
        let (r, g, b) = if ch == 1 { (p[0], p[0], p[0]) } else { (p[0], p[1], p[2]) };
        px.push(((r as u32) << 16) | ((g as u32) << 8) | b as u32);
    }
    Ok(Img { w, h, px })
}

pub fn decode(path: &Path) -> Result<Img, String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    let img = match ext.as_str() {
        "png" => decode_png(path)?,
        "jpg" | "jpeg" => decode_jpeg(path)?,
        _ => return Err(format!("unsupported image type: {}", path.display())),
    };
    if img.w == 0 || img.h == 0 {
        return Err("empty image".to_string());
    }
    Ok(img)
}

// ------------------------------------------------------------
// Resampling
// ------------------------------------------------------------

fn avg4(a: u32, b: u32, c: u32, d: u32) -> u32 {
    let ch = |s: u32| -> u32 {
        (((a >> s) & 0xFF) + ((b >> s) & 0xFF) + ((c >> s) & 0xFF) + ((d >> s) & 0xFF) + 2) / 4
    };
    (ch(16) << 16) | (ch(8) << 8) | ch(0)
}

fn halve(src: &Img) -> Img {
    let nw = (src.w / 2).max(1);
    let nh = (src.h / 2).max(1);
    let mut px = Vec::with_capacity(nw * nh);
    for y in 0..nh {
        let y0 = (y * 2).min(src.h - 1);
        let y1 = (y * 2 + 1).min(src.h - 1);
        for x in 0..nw {
            let x0 = (x * 2).min(src.w - 1);
            let x1 = (x * 2 + 1).min(src.w - 1);
            px.push(avg4(
                src.px[y0 * src.w + x0],
                src.px[y0 * src.w + x1],
                src.px[y1 * src.w + x0],
                src.px[y1 * src.w + x1],
            ));
        }
    }
    Img { w: nw, h: nh, px }
}

fn axis_map(n_src: usize, n_dst: usize) -> Vec<(usize, usize, u32)> {
    (0..n_dst)
        .map(|i| {
            let f = ((i as f32 + 0.5) * n_src as f32 / n_dst as f32 - 0.5).max(0.0);
            let i0 = (f.floor() as usize).min(n_src - 1);
            let i1 = (i0 + 1).min(n_src - 1);
            let t = (((f - i0 as f32) * 256.0) as u32).min(256);
            (i0, i1, t)
        })
        .collect()
}

fn bilinear(src: &Img, nw: usize, nh: usize) -> Img {
    if src.w == nw && src.h == nh {
        return src.clone();
    }
    let xs = axis_map(src.w, nw);
    let ys = axis_map(src.h, nh);
    let mut px = Vec::with_capacity(nw * nh);
    for &(y0, y1, ty) in &ys {
        for &(x0, x1, tx) in &xs {
            let p00 = src.px[y0 * src.w + x0];
            let p01 = src.px[y0 * src.w + x1];
            let p10 = src.px[y1 * src.w + x0];
            let p11 = src.px[y1 * src.w + x1];
            let mix = |s: u32| -> u32 {
                let top = ((p00 >> s) & 0xFF) * (256 - tx) + ((p01 >> s) & 0xFF) * tx;
                let bot = ((p10 >> s) & 0xFF) * (256 - tx) + ((p11 >> s) & 0xFF) * tx;
                (top * (256 - ty) + bot * ty) >> 16
            };
            px.push((mix(16) << 16) | (mix(8) << 8) | mix(0));
        }
    }
    Img { w: nw, h: nh, px }
}

/// Area-average down to <2x of the target, then bilinear.
fn resize(src: &Img, nw: usize, nh: usize) -> Img {
    let nw = nw.max(1);
    let nh = nh.max(1);
    let mut cur: Option<Img> = None;
    loop {
        let s = cur.as_ref().unwrap_or(src);
        if s.w >= nw * 2 && s.h >= nh * 2 {
            let n = halve(s);
            cur = Some(n);
        } else {
            break;
        }
    }
    let s = cur.as_ref().unwrap_or(src);
    bilinear(s, nw, nh)
}

fn crop_center(src: &Img, w: usize, h: usize) -> Img {
    let x0 = (src.w.saturating_sub(w)) / 2;
    let y0 = (src.h.saturating_sub(h)) / 2;
    let w = w.min(src.w);
    let h = h.min(src.h);
    let mut px = Vec::with_capacity(w * h);
    for y in 0..h {
        let row = (y0 + y) * src.w + x0;
        px.extend_from_slice(&src.px[row..row + w]);
    }
    Img { w, h, px }
}

fn blit_center(dst: &mut Img, src: &Img) {
    let x0 = (dst.w as i64 - src.w as i64) / 2;
    let y0 = (dst.h as i64 - src.h as i64) / 2;
    for y in 0..src.h {
        let dy = y0 + y as i64;
        if dy < 0 || dy >= dst.h as i64 {
            continue;
        }
        for x in 0..src.w {
            let dx = x0 + x as i64;
            if dx < 0 || dx >= dst.w as i64 {
                continue;
            }
            dst.px[dy as usize * dst.w + dx as usize] = src.px[y * src.w + x];
        }
    }
}

fn cover(src: &Img, w: usize, h: usize) -> Img {
    let s = (w as f32 / src.w as f32).max(h as f32 / src.h as f32);
    let rw = ((src.w as f32 * s).ceil() as usize).max(w);
    let rh = ((src.h as f32 * s).ceil() as usize).max(h);
    let r = resize(src, rw, rh);
    crop_center(&r, w, h)
}

fn contain(src: &Img, w: usize, h: usize) -> Img {
    let s = (w as f32 / src.w as f32).min(h as f32 / src.h as f32);
    let rw = ((src.w as f32 * s).round() as usize).clamp(1, w);
    let rh = ((src.h as f32 * s).round() as usize).clamp(1, h);
    resize(src, rw, rh)
}

// ------------------------------------------------------------
// Blur (naive box blur; only used on a tiny image)
// ------------------------------------------------------------

fn blur_pass(src: &Img, horizontal: bool, r: usize) -> Img {
    let mut px = vec![0u32; src.w * src.h];
    for y in 0..src.h {
        for x in 0..src.w {
            let (lo, hi) = if horizontal {
                (x.saturating_sub(r), (x + r).min(src.w - 1))
            } else {
                (y.saturating_sub(r), (y + r).min(src.h - 1))
            };
            let (mut sr, mut sg, mut sb) = (0u32, 0u32, 0u32);
            for k in lo..=hi {
                let p = if horizontal {
                    src.px[y * src.w + k]
                } else {
                    src.px[k * src.w + x]
                };
                sr += (p >> 16) & 0xFF;
                sg += (p >> 8) & 0xFF;
                sb += p & 0xFF;
            }
            let n = (hi - lo + 1) as u32;
            px[y * src.w + x] = ((sr / n) << 16) | ((sg / n) << 8) | (sb / n);
        }
    }
    Img {
        w: src.w,
        h: src.h,
        px,
    }
}

fn box_blur(img: Img, r: usize, passes: usize) -> Img {
    let mut cur = img;
    for _ in 0..passes {
        cur = blur_pass(&cur, true, r);
        cur = blur_pass(&cur, false, r);
    }
    cur
}

// ------------------------------------------------------------
// Wallpaper rendering
// ------------------------------------------------------------

pub fn render(src: &Img, w: usize, h: usize, mode: Mode) -> Img {
    let w = w.max(1);
    let h = h.max(1);
    match mode {
        Mode::Fill => cover(src, w, h),
        Mode::Fit => {
            let mut out = Img::filled(w, h, 0x17232D);
            blit_center(&mut out, &contain(src, w, h));
            out
        }
        Mode::Blur => {
            // Blurred, enlarged background + the whole image on top.
            let sw = (w / 10).max(1);
            let sh = (h / 10).max(1);
            let small = box_blur(cover(src, sw, sh), 2, 3);
            let mut out = bilinear(&small, w, h);
            blit_center(&mut out, &contain(src, w, h));
            out
        }
    }
}

pub fn render_file(path: &Path, w: usize, h: usize, mode: Mode) -> Result<Img, String> {
    let src = decode(path)?;
    Ok(render(&src, w, h, mode))
}
