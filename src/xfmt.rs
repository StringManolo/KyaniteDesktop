//! Pixel format detection and image upload helpers shared by the panel and
//! the wallpaper manager.

use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::xproto::*;
use x11rb::rust_connection::RustConnection;

#[derive(Clone, Copy)]
pub struct Fmt {
    pub depth: u8,
    pub lsb: bool,
}

/// We only support the (overwhelmingly common) 32 bits-per-pixel 8-bit RGB
/// visuals: pixels are 0x00RRGGBB.
pub fn detect(setup: &Setup, screen: &Screen) -> Result<Fmt, String> {
    let fmt = setup
        .pixmap_formats
        .iter()
        .find(|f| f.depth == screen.root_depth)
        .ok_or("no pixmap format for the root depth")?;
    if fmt.bits_per_pixel != 32 {
        return Err(format!(
            "unsupported pixmap format: {} bits per pixel (need 32)",
            fmt.bits_per_pixel
        ));
    }
    let vis = screen
        .allowed_depths
        .iter()
        .flat_map(|d| d.visuals.iter())
        .find(|v| v.visual_id == screen.root_visual)
        .ok_or("root visual not found")?;
    if vis.red_mask != 0x00FF_0000 || vis.green_mask != 0x0000_FF00 || vis.blue_mask != 0x0000_00FF
    {
        return Err("unsupported root visual (need 8-bit RGB masks)".to_string());
    }
    Ok(Fmt {
        depth: screen.root_depth,
        lsb: setup.image_byte_order == ImageOrder::LSB_FIRST,
    })
}

/// Upload a 0x00RRGGBB buffer to a drawable (window or pixmap), in row
/// chunks that fit in a single X request.
pub fn upload(
    conn: &RustConnection,
    drawable: u32,
    gc: u32,
    w: usize,
    h: usize,
    buf: &[u32],
    fmt: Fmt,
) {
    upload_at(conn, drawable, gc, 0, 0, w, h, buf, fmt);
}

/// Like `upload`, but the image lands at (x, y) of the drawable.
pub fn upload_at(
    conn: &RustConnection,
    drawable: u32,
    gc: u32,
    x: i16,
    y0: i16,
    w: usize,
    h: usize,
    buf: &[u32],
    fmt: Fmt,
) {
    if w == 0 || h == 0 || buf.len() < w * h {
        return;
    }
    let max = conn.maximum_request_bytes().min(1 << 20).saturating_sub(64);
    let rows_per = (max / (w * 4)).max(1);
    let mut y = 0;
    while y < h {
        let n = rows_per.min(h - y);
        let mut data = Vec::with_capacity(n * w * 4);
        for px in &buf[y * w..(y + n) * w] {
            if fmt.lsb {
                data.extend_from_slice(&px.to_le_bytes());
            } else {
                data.extend_from_slice(&px.to_be_bytes());
            }
        }
        let _ = conn.put_image(
            ImageFormat::Z_PIXMAP,
            drawable,
            gc,
            w as u16,
            n as u16,
            x,
            y0.saturating_add(y as i16),
            0,
            fmt.depth,
            &data,
        );
        y += n;
    }
    let _ = conn.flush();
}
