//! The bar windows of the panel. A theme is made of one or more "surfaces":
//! override-redirect (or dock) windows that paint over a copy of the wallpaper
//! behind them and are shaped to what they drew, so there is no need for a
//! compositor. What each one looks like is in themes.rs.

use std::error::Error;

use x11rb::connection::Connection;
use x11rb::properties::{WmSizeHints, WmSizeHintsSpecification};
use x11rb::protocol::shape::{self, ConnectionExt as _};
use x11rb::protocol::xproto::*;
use x11rb::wrapper::ConnectionExt as _;

use super::themes::{self, Painter, View};
use super::{Panel, Pin, Task, ALL_DESKTOPS};
use crate::draw::Canvas;
use crate::layout::{self, size};
use crate::xfmt;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum HitKind {
    Menu,
    /// Launch a pinned application.
    Pinned(usize),
    /// A pinned application that is also its window button (merged bars).
    App(usize),
    ShowDesktop,
    Window(u32),
    Desktop(u32),
    /// The next desktop (the pager of narrow screens).
    NextDesktop,
    /// Open or close the fan (Washi).
    Fan,
}

#[derive(Clone, Copy)]
pub(super) struct Hit {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub kind: HitKind,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Key {
    /// The only bar of a theme.
    Single,
    Top,
    Bottom,
    Column,
    Tiles,
    Clock,
    Enso,
    Fan,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Spec {
    pub key: Key,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    /// Screen edge reserved through `_NET_WM_STRUT`, and how much of it.
    strut: Option<(Side, i32)>,
    /// Stays below the windows, like a desktop widget.
    low: bool,
}

pub(super) struct Surf {
    pub spec: Spec,
    pub win: u32,
    gc: u32,
    pub cv: Canvas,
    /// Wallpaper behind the window (empty: not read yet).
    bg: Vec<u32>,
    pub hits: Vec<Hit>,
    pub hover: Option<HitKind>,
    shape: Vec<Rectangle>,
}

impl Surf {
    pub fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        // the last one drawn is on top
        self.hits
            .iter()
            .rev()
            .find(|h| x >= h.x && x < h.x + h.w && y >= h.y && y < h.y + h.h)
            .copied()
    }
}

#[derive(Clone, PartialEq, Eq, Default)]
pub(super) struct Now {
    pub hm: String,
    pub wday: &'static str,
    pub mon: &'static str,
    pub mday: i32,
}

impl Now {
    pub fn read() -> Now {
        const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
        const MONS: [&str; 12] = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        let tm = unsafe {
            let t = libc::time(std::ptr::null_mut());
            let mut tm: libc::tm = std::mem::zeroed();
            libc::localtime_r(&t, &mut tm);
            tm
        };
        Now {
            hm: format!("{:02}:{:02}", tm.tm_hour, tm.tm_min),
            wday: DAYS[(tm.tm_wday as usize) % 7],
            mon: MONS[(tm.tm_mon as usize) % 12],
            mday: tm.tm_mday,
        }
    }

    /// "Mon 28"
    pub fn short(&self) -> String {
        format!("{} {}", self.wday, self.mday)
    }
}

/// Does the window `t` come from the pinned launcher `p`? By name: the class of
/// the window against the .desktop file name and the program it runs.
pub(super) fn belongs(p: &Pin, t: &Task) -> bool {
    let stem = |s: &str| {
        let s = s.rsplit('/').next().unwrap_or("").to_lowercase();
        s.trim_end_matches(".desktop").to_string()
    };
    let mut keys = vec![stem(&p.path)];
    if let Some(a) = p.argv.first() {
        let a = stem(a);
        // a wrapper says nothing about the windows it opens
        if !["sh", "bash", "env", "kyanite-desktop"].contains(&a.as_str()) {
            keys.push(a);
        }
    }
    t.class.iter().any(|c| {
        let c = c.to_lowercase();
        !c.is_empty()
            && keys.iter().any(|k| {
                *k == c || k.starts_with(&format!("{}-", c)) || c.starts_with(&format!("{}-", k))
            })
    })
}

/// The windows of pin `i` (a window goes to the first pin that fits).
pub(super) fn owned_windows<'a>(pins: &[Pin], tasks: &'a [Task], i: usize) -> Vec<&'a Task> {
    tasks
        .iter()
        .filter(|t| pins.iter().position(|p| belongs(p, t)) == Some(i))
        .collect()
}

pub(super) fn unpinned_windows<'a>(pins: &[Pin], tasks: &'a [Task]) -> Vec<&'a Task> {
    tasks
        .iter()
        .filter(|t| !pins.iter().any(|p| belongs(p, t)))
        .collect()
}

/// The surfaces of theme `id` on a screen of `sw` x `sh`.
fn specs(id: &str, sw: i32, sh: i32, scale: f32, top: bool, bottom: bool, fan: bool) -> Vec<Spec> {
    let u = layout::unit(scale);
    let px = |v: f32| (v * u).round() as i32;
    let m = layout::margins(id, top, bottom, scale);
    let any = top || bottom;
    let mut out = Vec::new();
    let mut add = |on: bool, key, x, y, w: i32, h: i32, strut, low| {
        if on {
            out.push(Spec { key, x, y, w: w.clamp(1, sw), h: h.clamp(1, sh), strut, low });
        }
    };
    let band_top = |h: i32| (0, 0, sw, h);
    let band_bottom = |h: i32| (0, (sh - h).max(0), sw, h);
    match id {
        _ if crate::looks::by_id(id).is_some() => {
            let both = m.top > 0 && m.bottom > 0;
            if m.top > 0 {
                add(true, Key::Top, 0, 0, sw, m.top, Some((Side::Top, m.top)), false);
            }
            if m.bottom > 0 {
                add(true, Key::Bottom, 0, (sh - m.bottom).max(0), sw, m.bottom, Some((Side::Bottom, m.bottom)), false);
            }
            let h = sh - m.top - if both || m.bottom > 0 { m.bottom } else { 0 };
            if m.left > 0 {
                add(true, Key::Column, 0, m.top, m.left, h, Some((Side::Left, m.left)), false);
            }
            if m.right > 0 {
                add(true, Key::Tiles, sw - m.right, m.top, m.right, h, Some((Side::Right, m.right)), false);
            }
        }
        "kyanite" | "sargadelos" => {
            let (x, y, w, h) = band_bottom(m.bottom);
            add(any, Key::Single, x, y, w, h, Some((Side::Bottom, h)), false);
        }
        "panel" => add(any, Key::Single, sw - m.right, 0, m.right, sh, Some((Side::Right, m.right)), false),
        "samurai" | "meigas" => {
            let (x, y, w, h) = band_top(m.top);
            add(top, Key::Top, x, y, w, h, Some((Side::Top, h)), false);
            let (x, y, w, h) = band_bottom(m.bottom);
            add(bottom, Key::Bottom, x, y, w, h, Some((Side::Bottom, h)), false);
        }
        "washi" => {
            add(top, Key::Clock, 0, 0, px(330.0), px(96.0), None, true);
            if fan {
                let (w, h) = (px(400.0).min(sw), px(340.0).min(sh));
                add(any, Key::Fan, sw - w, sh - h, w, h, None, false);
            } else {
                add(any, Key::Enso, sw - px(92.0), sh - px(90.0), px(76.0), px(76.0), None, false);
            }
        }
        "cies" => {
            let w = px(size::CIES_W);
            add(top, Key::Column, sw - w, 0, w, sh - m.bottom, Some((Side::Right, m.right)), false);
            // a little taller than the margin: the active window tile is raised
            let h = m.bottom + px(6.0);
            let (x, y, bw, h) = band_bottom(h);
            add(bottom, Key::Tiles, x, y, bw, h, Some((Side::Bottom, m.bottom)), false);
        }
        "bandeira" => {
            // the few extra rows are the shadow of the band
            let (x, y, w, h) = band_top(m.top + px(4.0));
            add(any, Key::Single, x, y, w, h, Some((Side::Top, m.top)), false);
        }
        _ => add(any, Key::Single, 0, 0, m.left, sh, Some((Side::Left, m.left)), false),
    }
    out
}

impl Panel {
    pub(super) fn theme_id(&self) -> &'static str {
        crate::store::skin::Skin::by_name(&self.cfg.theme).id
    }

    /// The part of the screen the bars leave free: (x, y, width, height).
    pub(super) fn work_area(&self) -> (i32, i32, i32, i32) {
        let m = layout::margins(&self.cfg.theme, self.cfg.top, self.cfg.bottom, self.scale);
        (
            m.left,
            m.top,
            (self.sw as i32 - m.left - m.right).max(1),
            (self.sh as i32 - m.top - m.bottom).max(1),
        )
    }

    pub(super) fn surf_of(&self, win: u32) -> Option<usize> {
        self.surfs.iter().position(|s| s.win == win)
    }

    /// Create, move and destroy the windows so they match the theme, the screen
    /// size and the fan.
    pub(super) fn bars_sync(&mut self) {
        let want = specs(
            self.theme_id(),
            self.sw as i32,
            self.sh as i32,
            self.scale,
            self.cfg.top,
            self.cfg.bottom,
            self.fan,
        );
        let mut old = std::mem::take(&mut self.surfs);
        for spec in want {
            match old.iter().position(|s| s.spec == spec) {
                Some(i) => self.surfs.push(old.remove(i)),
                None => match self.surf_create(spec) {
                    Ok(s) => self.surfs.push(s),
                    Err(e) => klog!("[Panel] cannot create a bar: {}", e),
                },
            }
        }
        for s in old {
            let _ = self.conn.destroy_window(s.win);
            let _ = self.conn.free_gc(s.gc);
        }
        self.dirty_bars = true;
        self.raise_ui();
    }

    fn surf_create(&mut self, spec: Spec) -> Result<Surf, Box<dyn Error>> {
        let conn = &self.conn;
        let atoms = &self.atoms;
        let win = conn.generate_id()?;
        let mut aux = CreateWindowAux::new()
            .background_pixmap(x11rb::NONE)
            .event_mask(
                EventMask::EXPOSURE
                    | EventMask::BUTTON_PRESS
                    | EventMask::POINTER_MOTION
                    | EventMask::LEAVE_WINDOW,
            );
        // Unmanaged bars: the window manager does not frame them (see config::panel_unmanaged).
        if self.unmanaged {
            aux = aux.override_redirect(1u32);
        }
        conn.create_window(
            0,
            win,
            self.root,
            spec.x as i16,
            spec.y as i16,
            spec.w as u16,
            spec.h as u16,
            0,
            WindowClass::INPUT_OUTPUT,
            0,
            &aux,
        )?;
        let name = format!("Kyanite-Panel-{:?}", spec.key);
        conn.change_property8(PropMode::REPLACE, win, AtomEnum::WM_NAME, AtomEnum::STRING, name.as_bytes())?;
        conn.change_property8(PropMode::REPLACE, win, atoms._NET_WM_NAME, atoms.UTF8_STRING, name.as_bytes())?;
        let class = format!("{}\0Kyanite-panel\0", name);
        conn.change_property8(PropMode::REPLACE, win, AtomEnum::WM_CLASS, AtomEnum::STRING, class.as_bytes())?;
        conn.change_property32(
            PropMode::REPLACE,
            win,
            atoms._NET_WM_WINDOW_TYPE,
            AtomEnum::ATOM,
            &[atoms._NET_WM_WINDOW_TYPE_DOCK],
        )?;
        let layer = if spec.low { atoms._NET_WM_STATE_BELOW } else { atoms._NET_WM_STATE_ABOVE };
        conn.change_property32(
            PropMode::REPLACE,
            win,
            atoms._NET_WM_STATE,
            AtomEnum::ATOM,
            &[
                layer,
                atoms._NET_WM_STATE_STICKY,
                atoms._NET_WM_STATE_SKIP_TASKBAR,
                atoms._NET_WM_STATE_SKIP_PAGER,
            ],
        )?;
        conn.change_property32(PropMode::REPLACE, win, atoms._NET_WM_DESKTOP, AtomEnum::CARDINAL, &[ALL_DESKTOPS])?;
        // a managed bar must be left where it asked to be
        let hints = WmSizeHints {
            position: Some((WmSizeHintsSpecification::UserSpecified, spec.x, spec.y)),
            size: Some((WmSizeHintsSpecification::UserSpecified, spec.w, spec.h)),
            ..Default::default()
        };
        hints.set_normal_hints(&**conn, win)?;
        if let Some((side, size)) = spec.strut {
            self.set_struts(win, side, size.max(0) as u32, &spec)?;
        }
        let gc = conn.generate_id()?;
        conn.create_gc(gc, win, &CreateGCAux::new())?;
        conn.map_window(win)?;
        let mut cv = Canvas::new(spec.w as usize, spec.h as usize);
        cv.mask = Some(vec![0; cv.buf.len()]);
        Ok(Surf {
            spec,
            win,
            gc,
            cv,
            bg: Vec::new(),
            hits: Vec::new(),
            hover: None,
            shape: Vec::new(),
        })
    }

    fn set_struts(&self, win: u32, side: Side, size: u32, s: &Spec) -> Result<(), Box<dyn Error>> {
        let x1 = (s.x + s.w - 1).max(0) as u32;
        let y1 = (s.y + s.h - 1).max(0) as u32;
        let (x0, y0) = (s.x.max(0) as u32, s.y.max(0) as u32);
        let mut p = [0u32; 12];
        let (i, from, to) = match side {
            Side::Left => (0, y0, y1),
            Side::Right => (1, y0, y1),
            Side::Top => (2, x0, x1),
            Side::Bottom => (3, x0, x1),
        };
        p[i] = size;
        p[4 + 2 * i] = from;
        p[5 + 2 * i] = to;
        self.conn.change_property32(PropMode::REPLACE, win, self.atoms._NET_WM_STRUT, AtomEnum::CARDINAL, &p[..4])?;
        self.conn.change_property32(PropMode::REPLACE, win, self.atoms._NET_WM_STRUT_PARTIAL, AtomEnum::CARDINAL, &p)?;
        Ok(())
    }

    /// Stacking of the bar windows.
    pub(super) fn bars_restack(&self) {
        for s in &self.surfs {
            let mode = if s.spec.low { StackMode::BELOW } else { StackMode::ABOVE };
            let _ = self
                .conn
                .configure_window(s.win, &ConfigureWindowAux::new().stack_mode(mode));
        }
    }

    /// The wallpaper changed: every bar reads its background again.
    pub(super) fn bars_wallpaper_changed(&mut self) {
        for s in &mut self.surfs {
            s.bg.clear();
        }
        self.dirty_bars = true;
    }

    /// Close the Washi fan (does nothing otherwise).
    pub(super) fn fan_close(&mut self) {
        if self.fan {
            self.fan = false;
            self.bars_sync();
        }
    }

    pub(super) fn bars_redraw(&mut self) {
        for i in 0..self.surfs.len() {
            self.surf_redraw(i);
        }
    }

    pub(super) fn surf_redraw(&mut self, i: usize) {
        let spec = self.surfs[i].spec;
        if self.surfs[i].bg.is_empty() {
            let bg = self.read_backdrop(&spec);
            self.surfs[i].bg = bg;
        }
        let id = self.theme_id();
        let view = View {
            pins: &self.pins,
            tasks: &self.tasks,
            active: self.active,
            n_desk: self.n_desk,
            cur_desk: self.cur_desk,
            showing: self.showing,
            now: self.now.clone(),
            user: &self.user,
        };
        let s = &mut self.surfs[i];
        s.cv.buf.copy_from_slice(&s.bg);
        if let Some(m) = s.cv.mask.as_mut() {
            m.iter_mut().for_each(|v| *v = 0);
        }
        s.hits.clear();
        let mut p = Painter {
            cv: &mut s.cv,
            hits: &mut s.hits,
            cache: &mut self.cache,
            u: layout::unit(self.scale),
            hover: s.hover,
        };
        themes::paint(id, spec.key, &mut p, &view);
        self.surf_shape(i);
        self.surf_present(i);
    }

    pub(super) fn surf_present(&self, i: usize) {
        let s = &self.surfs[i];
        xfmt::upload(&self.conn, s.win, s.gc, s.cv.w, s.cv.h, &s.cv.buf, self.fmt);
    }

    /// Cut the window to what was painted, so clicks elsewhere go through.
    fn surf_shape(&mut self, i: usize) {
        if !self.has_shape {
            return;
        }
        let s = &mut self.surfs[i];
        let rects = match s.cv.mask.as_ref() {
            Some(m) => shape_rects(m, s.cv.w, s.cv.h),
            None => return,
        };
        let same = |a: &Rectangle, b: &Rectangle| (a.x, a.y, a.width, a.height) == (b.x, b.y, b.width, b.height);
        if rects.len() == s.shape.len() && rects.iter().zip(&s.shape).all(|(a, b)| same(a, b)) {
            return;
        }
        let _ = self.conn.shape_rectangles(
            shape::SO::SET,
            shape::SK::BOUNDING,
            ClipOrdering::UNSORTED,
            s.win,
            0,
            0,
            &rects,
        );
        s.shape = rects;
    }

    /// The wallpaper pixels behind a surface (the root pixmap), or a plain
    /// dark fill when there is none.
    fn read_backdrop(&self, s: &Spec) -> Vec<u32> {
        let (w, h) = (s.w.max(1) as usize, s.h.max(1) as usize);
        let mut out = vec![crate::store::background(&self.cfg.theme); w * h];
        let pm = super::prop_u32s(&self.conn, self.root, self.atoms._XROOTPMAP_ID, AtomEnum::PIXMAP)
            .first()
            .copied()
            .unwrap_or(0);
        if pm == 0 {
            return out;
        }
        let g = match self.conn.get_geometry(pm).ok().and_then(|c| c.reply().ok()) {
            Some(g) => g,
            None => return out,
        };
        let x1 = (s.x + s.w).min(g.width as i32);
        let y1 = (s.y + s.h).min(g.height as i32);
        let (x0, y0) = (s.x.max(0), s.y.max(0));
        if x1 <= x0 || y1 <= y0 {
            return out;
        }
        let (cw, ch) = ((x1 - x0) as usize, (y1 - y0) as usize);
        let r = self
            .conn
            .get_image(ImageFormat::Z_PIXMAP, pm, x0 as i16, y0 as i16, cw as u16, ch as u16, !0u32)
            .ok()
            .and_then(|c| c.reply().ok());
        let r = match r {
            Some(r) if r.data.len() >= cw * ch * 4 => r,
            _ => return out,
        };
        for (i, c) in r.data.chunks_exact(4).take(cw * ch).enumerate() {
            let b = [c[0], c[1], c[2], c[3]];
            let v = if self.fmt.lsb { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) };
            let (x, y) = (i % cw + (x0 - s.x) as usize, i / cw + (y0 - s.y) as usize);
            out[y * w + x] = v & 0x00FF_FFFF;
        }
        out
    }
}

/// Rectangles covering the painted pixels, equal rows merged.
fn shape_rects(mask: &[u8], w: usize, h: usize) -> Vec<Rectangle> {
    let mut out: Vec<Rectangle> = Vec::new();
    let mut prev: Vec<(usize, usize)> = Vec::new();
    let mut start = 0;
    let mut flush = |runs: &[(usize, usize)], y0: usize, y1: usize| {
        for &(a, b) in runs {
            out.push(Rectangle {
                x: a as i16,
                y: y0 as i16,
                width: (b - a) as u16,
                height: (y1 - y0) as u16,
            });
        }
    };
    for y in 0..h {
        let row = &mask[y * w..(y + 1) * w];
        let mut runs = Vec::new();
        let mut x = 0;
        while x < w {
            if row[x] < 24 {
                x += 1;
                continue;
            }
            let a = x;
            while x < w && row[x] >= 24 {
                x += 1;
            }
            runs.push((a, x));
        }
        if runs != prev {
            flush(&prev, start, y);
            prev = runs;
            start = y;
        }
    }
    flush(&prev, start, h);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surfaces_fit_the_screen() {
        for id in ["dojo", "kyanite", "panel", "samurai", "washi", "sargadelos", "cies", "bandeira", "meigas", "securitydojo", "lagoa", "cristal", "fluido", "mareira", "pergameo",
            "toxo", "brote", "nacre", "faro", "ardora", "beirado", "constela", "caballeros", "mago"] {
            for (sw, sh) in [(880, 400), (400, 880), (1920, 1080), (200, 150)] {
                for fan in [false, true] {
                    let v = specs(id, sw, sh, 1.5, true, true, fan);
                    assert!(!v.is_empty(), "{}", id);
                    for s in v {
                        assert!(s.w >= 1 && s.h >= 1 && s.w <= sw && s.h <= sh, "{} {:?}", id, s);
                    }
                }
            }
        }
    }

    #[test]
    fn no_surfaces_when_both_bars_are_off() {
        assert!(specs("kyanite", 880, 400, 1.0, false, false, false).is_empty());
        assert_eq!(specs("samurai", 880, 400, 1.0, false, true, false).len(), 1);
    }

    #[test]
    fn shape_follows_the_paint() {
        // two equal rows merge, the third differs
        let m = [255, 255, 0, 255, 255, 0, 0, 0, 255];
        let r = shape_rects(&m, 3, 3);
        assert_eq!(r.len(), 2);
        assert_eq!((r[0].width, r[0].height), (2, 2));
        assert_eq!((r[1].x, r[1].y), (2, 2));
    }
}
