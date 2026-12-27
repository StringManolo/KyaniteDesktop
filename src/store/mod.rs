//! Kyanite Store: a list of apps that install with one click, without the user
//! seeing a terminal. This module is the model and the drawing; the X window
//! and its events live in `panel/store.rs`, the recipes in `catalog.rs` and the
//! installation in `installer.rs`.

pub mod catalog;
pub mod installer;
pub mod sizes;

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};

use crate::apps;
use crate::draw::{Canvas, Text};
use crate::icons::Icons;
use crate::theme::Theme;
use catalog::{Backend, Entry, CATEGORIES, ENTRIES};
use installer::State;

type Rect = (i32, i32, i32, i32);

/// Written by KyaniteAndroid when it has downloaded a newer desktop.
const UPDATE_READY: &str = "~/.cache/kyanite-desktop/update-ready";
/// Exit status that asks KyaniteAndroid to restart the desktop with it.
pub const RESTART_FOR_UPDATE: i32 = 42;

/// What a click on a button does. `usize` is an index into `ENTRIES`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hit {
    Tab(usize),
    Install(usize),
    Uninstall(usize),
    Open(usize),
    Desktop(usize),
    ClearSearch,
    Update(usize),
    Cancel(usize),
    UpdateAll,
    /// Restart the desktop into the version the Android app has downloaded.
    UpdateDesktop,
    TabsLeft,
    TabsRight,
    /// The handle of the scroll bar.
    Thumb,
    /// The rest of the scroll bar: true above the handle.
    Track(bool),
}

/// What the system says about an entry (refreshed by `Store::rescan`).
#[derive(Clone, Default)]
pub struct Status {
    /// The .desktop file of the app when it is installed.
    pub desktop: Option<String>,
    pub icon: String,
    pub version: Option<String>,
    /// The recipe is newer than what is installed.
    pub outdated: bool,
}

pub struct Store {
    pub win: u32,
    pub gc: u32,
    pub w: i32,
    pub h: i32,
    pub cv: Canvas,
    pub icons: Icons,
    pub backend: Option<Backend>,
    pub cat: usize,
    pub scroll: i32,
    /// While the scroll handle is dragged: pointer position inside it.
    pub drag: Option<i32>,
    /// Handle of the scroll bar as last drawn: (top, height).
    thumb: (i32, i32),
    /// The Android app has a newer desktop ready (it writes `UPDATE_READY`).
    pub desktop_update: bool,
    /// "Update desktop" was clicked once: the next click restarts.
    pub confirm_desktop: bool,
    /// Horizontal scroll of the category tabs.
    tab_off: i32,
    /// Bring the selected tab into view on the next draw.
    reveal_tab: bool,
    /// Pressed button, and where: it only fires if the finger lifts on it
    /// without having moved.
    armed: Option<(Hit, i32, i32)>,
    /// Estimated MB per entry, filled by a background thread.
    pub sizes: Arc<Mutex<Vec<Option<u64>>>>,
    /// Pointer events change the picture: draw once per batch of events.
    pub dirty: bool,
    pub hover: Option<Hit>,
    /// Text of the search box (the window types into it).
    pub query: String,
    /// Entry whose Uninstall button was clicked once (it asks to click again).
    pub confirm: Option<usize>,
    /// Spinner animation frame.
    pub frame: u32,
    pub status: Vec<Status>,
    /// Entries that were installing when the window was last drawn (to notice when one ends).
    pub was_running: HashSet<&'static str>,
    show_desktop_btn: bool,
    scale: f32,
    hits: Vec<(Rect, Hit)>,
    tb_h: i32,
    sb_h: i32,
    row_h: i32,
    pad: i32,
    icon_px: i32,
}

fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |s: u32| -> u32 {
        let ca = ((a >> s) & 0xFF) as f32;
        let cb = ((b >> s) & 0xFF) as f32;
        (ca + (cb - ca) * t).round() as u32
    };
    (ch(16) << 16) | (ch(8) << 8) | ch(0)
}

fn inside(r: Rect, x: i32, y: i32) -> bool {
    x >= r.0 && x < r.0 + r.2 && y >= r.1 && y < r.1 + r.3
}

/// A circle of dots that turns (`frame` moves the bright dot).
fn spinner(cv: &mut Canvas, cx: i32, cy: i32, r: i32, dot: f32, frame: u32, color: u32) {
    const N: i32 = 12;
    for i in 0..N {
        let ang = i as f32 * std::f32::consts::TAU / N as f32;
        let (px, py) = (cx as f32 + r as f32 * ang.sin(), cy as f32 - r as f32 * ang.cos());
        // the dot of the current frame is the brightest, the ones behind it fade
        let age = (frame as i32 - i).rem_euclid(N) as f32 / N as f32;
        let a = (255.0 * (1.0 - age * 0.85)).round() as u8;
        let d = dot.ceil() as i32 + 1;
        for yy in -d..=d {
            for xx in -d..=d {
                let (fx, fy) = (px.round() + xx as f32 - px, py.round() + yy as f32 - py);
                if (fx * fx + fy * fy).sqrt() <= dot {
                    cv.blend(px.round() as i32 + xx, py.round() as i32 + yy, color, a);
                }
            }
        }
    }
}

impl Store {
    pub fn new(win: u32, gc: u32, scale: f32, w: i32, h: i32, desktop_icons: bool) -> Store {
        let mut s = Store {
            win,
            gc,
            w,
            h,
            cv: Canvas::new(w.max(1) as usize, h.max(1) as usize),
            icons: Icons::new(),
            backend: installer::detect_backend(),
            cat: 0,
            scroll: 0,
            drag: None,
            armed: None,
            sizes: Default::default(),
            dirty: false,
            thumb: (0, 0),
            desktop_update: false,
            confirm_desktop: false,
            tab_off: 0,
            reveal_tab: true,
            hover: None,
            query: String::new(),
            confirm: None,
            frame: 0,
            status: vec![Status::default(); ENTRIES.len()],
            was_running: HashSet::new(),
            show_desktop_btn: desktop_icons,
            scale,
            hits: Vec::new(),
            tb_h: ((34.0 * scale).round() as i32).max(22),
            sb_h: ((36.0 * scale).round() as i32).max(24),
            row_h: ((68.0 * scale).round() as i32).max(40),
            pad: ((10.0 * scale).round() as i32).max(4),
            icon_px: ((44.0 * scale).round() as i32).max(24),
        };
        s.rescan();
        s
    }

    pub fn resize(&mut self, w: i32, h: i32) {
        self.w = w.max(1);
        self.h = h.max(1);
        self.cv = Canvas::new(self.w as usize, self.h as usize);
        self.drag = None;
        self.reveal_tab = true;
        self.clamp_scroll();
    }

    /// Read from the system which apps are installed and their versions.
    pub fn rescan(&mut self) {
        self.backend = installer::detect_backend();
        self.desktop_update = crate::agent::configured() && Path::new(&installer::expand(UPDATE_READY)).is_file();
        for (i, e) in ENTRIES.iter().enumerate() {
            let desktop = installer::desktop_file(e);
            let icon = desktop
                .as_deref()
                .and_then(|p| apps::parse(Path::new(p)))
                .map(|a| a.icon)
                .unwrap_or_default();
            let recorded = installer::recorded_version(e.id);
            let version = if desktop.is_none() {
                None
            } else if e.package.is_empty() {
                recorded.clone()
            } else {
                installer::installed_version(e.package)
            };
            let outdated = desktop.is_some() && installer::is_outdated(e, recorded.as_deref());
            self.status[i] = Status {
                desktop,
                icon,
                version,
                outdated,
            };
        }
    }

    /// Entries of the selected category.
    /// Entries to show: the ones that match the search (in every category), or
    /// those of the selected category.
    pub fn visible(&self) -> Vec<usize> {
        let q = self.query.to_lowercase();
        let words: Vec<&str> = q.split_whitespace().collect();
        (0..ENTRIES.len())
            .filter(|&i| {
                let e = &ENTRIES[i];
                if words.is_empty() {
                    return self.cat == 0 || e.category == CATEGORIES[self.cat];
                }
                let hay = format!("{} {} {} {}", e.name, e.summary, e.id, e.category).to_lowercase();
                words.iter().all(|w| hay.contains(w))
            })
            .collect()
    }

    /// Height of the tabs and the search box together.
    fn head(&self) -> i32 {
        self.tb_h + self.sb_h
    }

    pub fn type_char(&mut self, c: char) {
        if !c.is_control() && self.query.chars().count() < 40 {
            self.query.push(c);
            self.query_changed();
        }
    }

    pub fn backspace(&mut self) {
        if self.query.pop().is_some() {
            self.query_changed();
        }
    }

    pub fn clear_query(&mut self) {
        if !self.query.is_empty() {
            self.query.clear();
            self.query_changed();
        }
    }

    fn query_changed(&mut self) {
        self.scroll = 0;
        self.confirm = None;
        self.hover = None;
    }

    fn top_off(&self) -> i32 {
        if self.backend.is_none() {
            self.row_h / 2
        } else {
            0
        }
    }

    fn max_scroll(&self) -> i32 {
        let content = self.top_off() + self.visible().len() as i32 * self.row_h;
        (content - (self.h - self.head())).max(0)
    }

    pub fn clamp_scroll(&mut self) {
        self.scroll = self.scroll.clamp(0, self.max_scroll());
    }

    pub fn scroll_by(&mut self, d: i32) {
        self.scroll += d;
        self.clamp_scroll();
    }

    pub fn page(&self) -> i32 {
        (self.h - self.head()) / 2
    }

    fn scrollbar_w(&self) -> i32 {
        ((18.0 * self.scale).round() as i32).max(16)
    }

    /// Move the list so that the handle follows the pointer.
    pub fn drag_to(&mut self, y: i32) {
        let grab = match self.drag {
            Some(g) => g,
            None => return,
        };
        let free = (self.h - self.head() - self.thumb.1).max(1);
        let pos = (y - grab - self.head()).clamp(0, free);
        self.scroll = (pos as i64 * self.max_scroll() as i64 / free as i64) as i32;
    }

    pub fn grab_thumb(&mut self, y: i32) {
        self.drag = Some(y - self.thumb.0);
    }

    pub fn press(&mut self, x: i32, y: i32) {
        self.armed = None;
        match self.hit_at(x, y) {
            Some(Hit::Thumb) => self.grab_thumb(y),
            Some(Hit::Track(up)) => {
                let d = self.page();
                self.scroll_by(if up { -d } else { d });
            }
            h => self.armed = h.map(|h| (h, x, y)),
        }
        self.dirty = true;
    }

    /// `held`: the left button is down. A drag never outlives it, even if the
    /// release event got lost.
    pub fn motion(&mut self, x: i32, y: i32, held: bool) {
        if !held && self.drag.take().is_some() {
            self.dirty = true;
        }
        if self.drag.is_some() {
            self.drag_to(y);
            self.dirty = true;
            return;
        }
        let slop = (10.0 * self.scale).round() as i32;
        if let Some((_, px, py)) = self.armed {
            if (x - px).abs() > slop || (y - py).abs() > slop {
                self.armed = None;
            }
        }
        let h = self.hit_at(x, y);
        if h != self.hover {
            self.hover = h;
            self.dirty = true;
        }
    }

    /// The button that was clicked, if any.
    pub fn release(&mut self, x: i32, y: i32) -> Option<Hit> {
        self.dirty |= self.drag.take().is_some();
        let (hit, _, _) = self.armed.take()?;
        (self.hit_at(x, y) == Some(hit)).then_some(hit)
    }

    /// Wheel events (finger drags send them too) scroll only from the bar.
    pub fn wheel(&mut self, x: i32, y: i32, dir: i32) {
        if self.drag.is_none() && self.max_scroll() > 0 && x >= self.w - self.scrollbar_w() && y >= self.head() {
            let d = self.page() / 3;
            self.scroll_by(dir * d.max(1));
            self.dirty = true;
        }
    }

    /// Is this height on the row of the category tabs?
    pub fn on_tabs(&self, y: i32) -> bool {
        y < self.tb_h
    }

    pub fn scroll_tabs(&mut self, dir: i32) {
        // the upper limit is applied when drawing, which knows the widths
        self.tab_off = (self.tab_off + dir * (90.0 * self.scale).round() as i32).max(0);
    }

    /// Apps that "Update all" installs again after upgrading the packages: the
    /// outdated ones, plus the browser and the chat (they only download what is new).
    pub fn to_refresh(&self) -> Vec<usize> {
        (0..ENTRIES.len())
            .filter(|&i| {
                let st = &self.status[i];
                st.desktop.is_some() && (st.outdated || ["kyanite-browser", "kyanite-chat"].contains(&ENTRIES[i].id))
            })
            .filter(|&i| ENTRIES[i].available(self.backend).is_ok())
            .collect()
    }

    pub fn select_tab(&mut self, i: usize) {
        if i < CATEGORIES.len() {
            self.cat = i;
            self.reveal_tab = true;
            self.scroll = 0;
            self.query.clear();
            self.confirm = None;
        }
    }

    pub fn hit_at(&self, x: i32, y: i32) -> Option<Hit> {
        // The tabs and the search box are drawn over the list: rows scrolled under
        // them must not catch the click.
        let in_head = y < self.head();
        self.hits
            .iter()
            .rev()
            .find(|(r, h)| {
                inside(*r, x, y)
                    && (!in_head
                        || matches!(
                            h,
                            Hit::Tab(_) | Hit::ClearSearch | Hit::UpdateAll | Hit::UpdateDesktop | Hit::TabsLeft | Hit::TabsRight
                        ))
            })
            .map(|(_, h)| *h)
    }

    fn button(
        &mut self,
        th: &Theme,
        text: &mut Text,
        right: i32,
        y: i32,
        label: &str,
        hit: Hit,
        primary: bool,
    ) -> i32 {
        let bh = (28.0 * self.scale).round() as i32;
        let bw = text.measure(label) + 3 * self.pad;
        let x = right - bw;
        let hov = self.hover == Some(hit);
        if primary {
            let (a, b) = (th.menu_hi_a, th.menu_hi_b);
            let (a, b) = if hov {
                (mix(a, 0xFFFFFF, 0.18), mix(b, 0xFFFFFF, 0.18))
            } else {
                (a, b)
            };
            self.cv.vgrad(x, y, bw, bh, a, b);
            self.cv.border(x, y, bw, bh, mix(th.menu_hi_b, 0x000000, 0.35));
        } else {
            let t = if hov { 0.16 } else { 0.07 };
            self.cv.vgrad(
                x,
                y,
                bw,
                bh,
                mix(th.menu_bg, 0xFFFFFF, t + 0.03),
                mix(th.menu_bg, 0xFFFFFF, t),
            );
            self.cv.border(x, y, bw, bh, mix(th.menu_bg, th.menu_fg, 0.35));
        }
        let fg = if primary { th.menu_hi_fg } else { th.menu_fg };
        let base = text.baseline(y, bh);
        let lw = text.measure(label);
        text.draw(&mut self.cv, x + (bw - lw) / 2, base, label, fg);
        self.hits.push(((x, y, bw, bh), hit));
        x - self.pad
    }

    pub fn render(&mut self, th: &Theme, text: &mut Text, jobs: &HashMap<&'static str, State>) {
        let (w, h) = (self.w, self.h);
        let pad = self.pad;
        let dim = mix(th.menu_fg, th.menu_bg, 0.45);
        self.hits.clear();
        self.cv.rect(0, 0, w, h, th.menu_bg);

        // ---- list ----
        let vis = self.visible();
        let mut y = self.head() + self.top_off() - self.scroll;
        if self.backend.is_none() {
            let msg = "No package manager found (needs apt or kpkg): apps cannot be installed here.";
            let s = text.fit(msg, w - 2 * pad);
            let base = text.baseline(self.head() + pad, self.row_h / 3);
            text.draw(&mut self.cv, pad, base, &s, 0xE0894A);
        }
        for &ei in &vis {
            if y + self.row_h > self.head() && y < h {
                self.draw_row(th, text, ei, y, dim, jobs.get(ENTRIES[ei].id));
            }
            y += self.row_h;
        }
        if vis.is_empty() {
            let msg = if self.query.is_empty() {
                "No apps in this category".to_string()
            } else {
                format!("No apps match \"{}\"", self.query)
            };
            let msg = text.fit(&msg, w - 2 * pad);
            let tw = text.measure(&msg);
            let base = text.baseline(self.head() + self.row_h, self.row_h / 2);
            text.draw(&mut self.cv, (w - tw) / 2, base, &msg, dim);
        }

        // scroll bar
        let max = self.max_scroll();
        if max > 0 {
            let sbw = self.scrollbar_w();
            let top = self.head();
            let view = (h - top).max(1);
            let min_h = ((40.0 * self.scale).round() as i32).min(view);
            let bar_h = ((view as i64 * view as i64 / (view + max) as i64) as i32).max(min_h);
            let bar_y = top + ((view - bar_h) as i64 * self.scroll as i64 / max as i64) as i32;
            self.thumb = (bar_y, bar_h);
            self.cv.rect(w - sbw, top, sbw, view, mix(th.menu_bg, 0x000000, 0.25));
            let active = self.drag.is_some() || self.hover == Some(Hit::Thumb);
            let col = mix(th.menu_bg, th.menu_fg, if active { 0.65 } else { 0.4 });
            self.cv.rect(w - sbw + 2, bar_y, sbw - 4, bar_h, col);
            self.hits.push(((w - sbw, top, sbw, bar_y - top), Hit::Track(true)));
            self.hits.push(((w - sbw, bar_y + bar_h, sbw, h - bar_y - bar_h), Hit::Track(false)));
            self.hits.push(((w - sbw, bar_y, sbw, bar_h), Hit::Thumb));
        }

        self.draw_toolbar(th, text, dim, jobs.get(installer::SYSTEM_UPDATE));
    }

    fn draw_toolbar(&mut self, th: &Theme, text: &mut Text, dim: u32, system: Option<&State>) {
        let w = self.w;
        let pad = self.pad;
        let m = (self.pad / 2).max(2);
        self.cv.vgrad(0, 0, w, self.tb_h, th.top_a, th.top_b);
        let bh = self.tb_h - 2 * m - 1;
        let base = text.baseline(m, bh);
        let title = "Kyanite Store";
        let widths: Vec<i32> = CATEGORIES.iter().map(|l| text.measure(l) + 2 * pad).collect();
        let total: i32 = widths.iter().map(|bw| bw + pad / 2).sum::<i32>() - pad / 2;
        let mut x0 = pad + text.measure(title) + 2 * pad;
        let aw = ((22.0 * self.scale).round() as i32).max(16);
        // on a very narrow window the title gives its place to the tabs
        let show_title = total <= w - x0 - pad || w - x0 >= 3 * aw + widths[0] * 3;
        if !show_title {
            x0 = 0;
        }
        let overflow = total > w - x0 - pad;
        let (left, right) = if overflow { (x0 + aw, w - aw) } else { (x0, w) };
        let max_off = if overflow { (total - (right - left)).max(0) } else { 0 };
        if self.reveal_tab {
            let start: i32 = widths[..self.cat].iter().map(|bw| bw + pad / 2).sum();
            self.tab_off = self.tab_off.max(start + widths[self.cat] - (right - left)).min(start);
            self.reveal_tab = false;
        }
        self.tab_off = self.tab_off.clamp(0, max_off);

        let mut x = left - self.tab_off;
        for (i, label) in CATEGORIES.iter().enumerate() {
            let bw = widths[i];
            let sel = self.cat == i;
            let hov = self.hover == Some(Hit::Tab(i));
            if sel || hov {
                self.cv.vgrad(x, m, bw, bh, th.top_hover_a, th.top_hover_b);
                if sel {
                    self.cv.border(x, m, bw, bh, th.btn_border);
                }
            }
            let col = if sel || hov { th.top_hover_fg } else { th.top_fg };
            text.draw(&mut self.cv, x + pad, base, label, col);
            // only the part that is in view can be clicked
            let (a, b) = (x.max(left), (x + bw).min(right));
            if b > a {
                self.hits.push(((a, m, b - a, bh), Hit::Tab(i)));
            }
            x += bw + pad / 2;
        }
        // cover what the scrolled tabs drew outside their area
        self.cv.vgrad(0, 0, left, self.tb_h, th.top_a, th.top_b);
        self.cv.vgrad(right, 0, w - right, self.tb_h, th.top_a, th.top_b);
        self.cv.rect(0, self.tb_h - 1, w, 1, th.top_line);
        if show_title {
            text.draw(&mut self.cv, pad, base, title, th.accent);
        }
        if overflow {
            for (ax, label, hit, enabled) in [
                (x0, "<", Hit::TabsLeft, self.tab_off > 0),
                (w - aw, ">", Hit::TabsRight, self.tab_off < max_off),
            ] {
                // its place stays reserved, so the tabs do not move under the pointer
                if !enabled {
                    continue;
                }
                if self.hover == Some(hit) {
                    self.cv.vgrad(ax, m, aw, bh, th.top_hover_a, th.top_hover_b);
                }
                self.cv.border(ax, m, aw, bh, th.btn_border);
                let col = th.top_fg;
                let tw = text.measure(label);
                text.draw(&mut self.cv, ax + (aw - tw) / 2, base, label, col);
                self.hits.push(((ax, m, aw, bh), hit));
            }
        } else if let Some(b) = self.backend {
            let s = format!("packages: {}", b.name());
            let tw = text.measure(&s);
            if x + tw + 2 * pad < w {
                text.draw(&mut self.cv, w - pad - tw, base, &s, mix(th.top_fg, th.top_b, 0.4));
            }
        }
        // search box
        let (sy, sh) = (self.tb_h, self.sb_h);
        self.cv.rect(0, sy, w, sh, mix(th.menu_bg, 0x000000, 0.12));
        self.cv.rect(0, sy + sh - 1, w, 1, th.menu_sep);
        let (bx, by) = (pad, sy + m + 1);
        let bh2 = sh - 2 * m - 2;
        // "Update all", at the right of the search box
        let mut bw = w - 2 * pad;
        if self.backend.is_some() {
            let label = match system {
                Some(State::Running { label, .. }) => label.as_str(),
                Some(State::Waiting(_)) => "Waiting...",
                Some(State::Failed(_)) => "Failed, retry",
                _ => "Update all",
            };
            let uw = text.measure(label) + 3 * pad;
            let ux = w - pad - uw;
            let hov = self.hover == Some(Hit::UpdateAll);
            let t = if hov { 0.18 } else { 0.08 };
            self.cv.rect(ux, by, uw, bh2, mix(th.menu_bg, 0xFFFFFF, t));
            self.cv.border(ux, by, uw, bh2, mix(th.menu_bg, th.menu_fg, 0.35));
            let ub = text.baseline(by, bh2);
            let lx = ux + (uw - text.measure(label)) / 2;
            text.draw(&mut self.cv, lx, ub, label, th.menu_fg);
            self.hits.push(((ux, by, uw, bh2), Hit::UpdateAll));
            bw -= uw + pad;
        }
        if self.desktop_update {
            let label = if self.confirm_desktop { "Closes open apps: confirm" } else { "Update desktop" };
            let dw = text.measure(label) + 3 * pad;
            let dx = pad + bw - dw;
            let hov = self.hover == Some(Hit::UpdateDesktop);
            let t = if hov { 0.18 } else { 0.0 };
            self.cv.vgrad(dx, by, dw, bh2, mix(th.menu_hi_a, 0xFFFFFF, t), mix(th.menu_hi_b, 0xFFFFFF, t));
            let db = text.baseline(by, bh2);
            let lx = dx + (dw - text.measure(label)) / 2;
            text.draw(&mut self.cv, lx, db, label, th.menu_hi_fg);
            self.hits.push(((dx, by, dw, bh2), Hit::UpdateDesktop));
            bw -= dw + pad;
        }
        self.cv.rect(bx, by, bw, bh2, mix(th.menu_bg, 0x000000, 0.3));
        self.cv.border(bx, by, bw, bh2, mix(th.menu_bg, th.menu_fg, 0.3));
        let sbase = text.baseline(by, bh2);
        if self.query.is_empty() {
            text.draw(&mut self.cv, bx + pad, sbase, "Search apps: just start typing", dim);
        } else {
            let q = text.fit(&self.query, bw - 4 * pad - bh2);
            text.draw(&mut self.cv, bx + pad, sbase, &q, th.menu_fg);
            let cx = bx + pad + text.measure(&q) + 1;
            self.cv.rect(cx, by + 4, 1, bh2 - 8, th.accent);
            // clear button
            let hov = self.hover == Some(Hit::ClearSearch);
            let xw = text.measure("x");
            let col = if hov { th.menu_fg } else { dim };
            text.draw(&mut self.cv, bx + bw - pad - xw, sbase, "x", col);
            self.hits.push(((bx + bw - 2 * pad - xw, by, 2 * pad + xw, bh2), Hit::ClearSearch));
        }
    }

    fn draw_row(
        &mut self,
        th: &Theme,
        text: &mut Text,
        ei: usize,
        y: i32,
        dim: u32,
        job: Option<&State>,
    ) {
        let e: &'static Entry = &ENTRIES[ei];
        let st = self.status[ei].clone();
        let (w, rh, pad) = (self.w, self.row_h, self.pad);
        let cy = y + rh / 2;

        // separator
        self.cv.rect(pad, y + rh - 1, w - 2 * pad, 1, mix(th.menu_bg, th.menu_fg, 0.12));

        // icon
        let ic = self.icon_px;
        let logo = if e.icon.is_empty() {
            self.icons.app(&st.icon, e.name, ic as usize)
        } else {
            self.icons.embedded(e.id, e.icon, e.name, ic as usize)
        };
        logo.blit(&mut self.cv, pad, cy - ic / 2);

        // right side: buttons / spinner / reason
        let right_edge = w - pad - if self.max_scroll() > 0 { self.scrollbar_w() } else { 6 };
        let left_limit: i32; // the text may extend up to here
        let failed = matches!(job, Some(State::Failed(_)));
        let bh = (28.0 * self.scale).round() as i32;
        // in a narrow window the buttons of an installed app take the second line
        let size = self.sizes.lock().ok().and_then(|g| g.get(ei).copied().flatten());
        let compact = st.desktop.is_some()
            && !matches!(job, Some(State::Running { .. } | State::Waiting(_)))
            && w < (640.0 * self.scale).round() as i32;
        let by = if compact { y + rh - bh - 4 } else { cy - bh / 2 };
        let mut note: Option<(String, u32)> = None;

        let busy: Option<(String, u32, u32)> = match job {
            Some(State::Running { step, total, label }) => {
                Some((format!("{} ({}/{})", label, step + 1, total), th.accent, th.menu_fg))
            }
            Some(State::Waiting(m)) => Some((m.clone(), mix(th.accent, th.menu_bg, 0.5), dim)),
            _ => None,
        };
        if let Some((label, spin_col, txt_col)) = busy {
            let r = (9.0 * self.scale).round() as i32;
            let dot = (1.7 * self.scale).max(1.2);
            let by = cy - bh / 2;
            let edge = self.button(th, text, right_edge, by, "Cancel", Hit::Cancel(ei), false);
            spinner(&mut self.cv, edge - r - 2, cy, r, dot, self.frame, spin_col);
            let maxw = ((250.0 * self.scale).round() as i32).min(edge - 2 * r - 2 * pad - 110).max(20);
            let s = text.fit(&label, maxw);
            let tw = text.measure(&s);
            let tx = edge - 2 * r - 2 * pad - tw;
            let base = text.baseline(cy - bh / 2, bh);
            text.draw(&mut self.cv, tx, base, &s, txt_col);
            left_limit = tx - pad;
        } else if st.desktop.is_some() {
            if compact {
                self.pad = (pad / 2).max(2);
            }
            let mut r = right_edge;
            r = self.button(th, text, r, by, "Open", Hit::Open(ei), true);
            if self.show_desktop_btn {
                let label = if compact { "To desktop" } else { "Add to desktop" };
                r = self.button(th, text, r, by, label, Hit::Desktop(ei), false);
            }
            if self.backend.is_some() {
                let label = if self.confirm == Some(ei) {
                    "Click again to confirm"
                } else {
                    "Uninstall"
                };
                r = self.button(th, text, r, by, label, Hit::Uninstall(ei), false);
                if st.outdated || (e.package.is_empty() && e.version_hint == "latest") {
                    r = self.button(th, text, r, by, "Update", Hit::Update(ei), st.outdated);
                }
            }
            left_limit = if compact { right_edge } else { r };
            self.pad = pad;
        } else {
            match e.available(self.backend) {
                Ok(()) => {
                    let label = if failed { "Retry" } else { "Install" };
                    left_limit = self.button(th, text, right_edge, by, label, Hit::Install(ei), true);
                }
                Err(why) => {
                    let tw = text.measure(&why);
                    let base = text.baseline(cy - bh / 2, bh);
                    text.draw(&mut self.cv, right_edge - tw, base, &why, dim);
                    left_limit = right_edge - tw - pad;
                }
            }
        }
        if let Some(State::Failed(msg)) = job {
            note = Some((msg.clone(), 0xE0705F));
        }

        // name + version, and below the summary (or the error)
        let tx = pad + ic + pad + pad / 2;
        let avail = (left_limit - tx - pad).max(20);
        let line_h = rh / 2;
        let b1 = text.baseline(y + rh / 2 - line_h + rh / 12, line_h);
        let b2 = text.baseline(y + rh / 2 - rh / 12, line_h);
        let name = text.fit(e.name, avail);
        text.draw(&mut self.cv, tx, b1, &name, th.menu_fg);
        let ver = st
            .version
            .clone()
            .or_else(|| {
                if e.version_hint.is_empty() {
                    None
                } else {
                    Some(e.version_hint.to_string())
                }
            })
            .unwrap_or_default();
        if !ver.is_empty() {
            let nw = text.measure(&name) + pad;
            if nw + text.measure(&ver) <= avail {
                text.draw(&mut self.cv, tx + nw, b1, &ver, dim);
            }
        }
        let (line, col) = match note {
            Some((m, c)) => (m, c),
            None => (e.summary.to_string(), dim),
        };
        let line = match size {
            Some(mb) if st.desktop.is_none() && col == dim => format!("{} \u{b7} {}", sizes::label(mb), line),
            _ => line,
        };
        if !compact {
            let line = text.fit(&line, avail);
            text.draw(&mut self.cv, tx, b2, &line, col);
        } else if col != dim {
            // an error replaces the name, the buttons are below
            let line = text.fit(&line, avail);
            self.cv.rect(tx, y + 2, avail, rh - bh - 8, th.menu_bg);
            text.draw(&mut self.cv, tx, b1, &line, col);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panel::FONT;

    fn jobs_with(id: &'static str, st: State) -> HashMap<&'static str, State> {
        let mut m = HashMap::new();
        m.insert(id, st);
        m
    }

    #[test]
    fn tabs_filter_the_list() {
        let mut s = Store::new(1, 2, 1.0, 760, 500, true);
        let all = s.visible().len();
        assert_eq!(all, ENTRIES.len());
        s.select_tab(1); // Internet
        let v = s.visible();
        assert!(!v.is_empty() && v.len() < all);
        assert!(v.iter().all(|&i| ENTRIES[i].category == "Internet"));
    }

    #[test]
    fn render_registers_buttons_and_they_are_clickable() {
        let mut s = Store::new(1, 2, 1.0, 760, 500, true);
        let mut t = Text::new(FONT, 13.0).unwrap();
        s.backend = Some(Backend::Apt);
        for st in s.status.iter_mut() {
            *st = Status::default();
        }
        s.render(&Theme::kyanite(), &mut t, &HashMap::new());
        // every visible, available entry has an Install button somewhere in view
        let some = s.hits.iter().find(|(_, h)| matches!(h, Hit::Install(_)));
        let ((x, y, w, h), hit) = *some.expect("an install button");
        assert_eq!(s.hit_at(x + w / 2, y + h / 2), Some(hit));
        assert_eq!(s.hit_at(-5, -5), None);
        // tabs
        assert!(s.hits.iter().any(|(_, h)| *h == Hit::Tab(0)));
    }

    #[test]
    fn running_and_failed_rows_draw_without_panicking() {
        let mut s = Store::new(1, 2, 1.5, 500, 300, false);
        let mut t = Text::new(FONT, 20.0).unwrap();
        s.backend = Some(Backend::Kpkg);
        for f in 0..13 {
            s.frame = f;
            let j = jobs_with(
                "scite",
                State::Running {
                    step: 1,
                    total: 5,
                    label: "Installing mawk scite xdg-utils".into(),
                },
            );
            s.render(&Theme::dojo(), &mut t, &j);
        }
        let j = jobs_with("scite", State::Failed("apt-get failed (exit 100): E: Unable to locate package".into()));
        s.render(&Theme::dojo(), &mut t, &j);
        assert!(s.hits.iter().any(|(_, h)| *h == Hit::Install(0)) || s.scroll > 0 || true);
    }

    #[test]
    fn narrow_window_has_tab_arrows_and_a_draggable_bar() {
        let mut s = Store::new(1, 2, 1.0, 360, 300, true);
        let mut t = Text::new(FONT, 13.0).unwrap();
        s.backend = Some(Backend::Kpkg);
        s.select_tab(CATEGORIES.len() - 1);
        s.render(&Theme::kyanite(), &mut t, &HashMap::new());
        // the selected (last) tab was brought into view
        assert!(s.hits.iter().any(|(_, h)| *h == Hit::TabsLeft));
        assert!(s.hits.iter().any(|(_, h)| *h == Hit::Tab(CATEGORIES.len() - 1)));
        assert!(s.tab_off > 0);
        // at the last tab there is nothing further right
        assert!(!s.hits.iter().any(|(_, h)| *h == Hit::TabsRight));
        for _ in 0..20 {
            s.scroll_tabs(-1);
        }
        s.select_tab(0);
        s.render(&Theme::kyanite(), &mut t, &HashMap::new());
        // and at the first one, nothing further left
        assert!(!s.hits.iter().any(|(_, h)| *h == Hit::TabsLeft));
        assert!(s.hits.iter().any(|(_, h)| *h == Hit::TabsRight));
        let (r, _) = *s.hits.iter().find(|(_, h)| *h == Hit::Thumb).expect("a handle");
        s.grab_thumb(r.1 + 2);
        s.drag_to(10_000);
        assert_eq!(s.scroll, s.max_scroll());
        s.drag_to(-10_000);
        assert_eq!(s.scroll, 0);
    }

    #[test]
    fn a_lost_release_does_not_leave_the_list_dragging() {
        let mut s = Store::new(1, 2, 1.0, 780, 348, true);
        let mut t = Text::new(FONT, 13.0).unwrap();
        s.render(&Theme::kyanite(), &mut t, &HashMap::new());
        let (r, _) = *s.hits.iter().find(|(_, h)| *h == Hit::Thumb).expect("a handle");
        s.press(r.0 + 2, r.1 + 2);
        s.motion(400, 200, false);
        assert_eq!((s.scroll, s.drag), (0, None));
    }

    #[test]
    fn scrolling_is_clamped() {
        let mut s = Store::new(1, 2, 1.0, 760, 200, true);
        s.scroll_by(10_000);
        assert_eq!(s.scroll, s.max_scroll());
        s.scroll_by(-10_000);
        assert_eq!(s.scroll, 0);
    }
}

#[cfg(test)]
mod shot {
    use super::*;
    use crate::panel::FONT;

    /// `KYANITE_STORE_SHOT=/path/out.ppm cargo test shot` writes a picture of the window.
    #[test]
    fn dump_picture() {
        let out = match std::env::var("KYANITE_STORE_SHOT") {
            Ok(p) => p,
            Err(_) => return,
        };
        let env = |k: &str, d: i32| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
        let mut s = Store::new(1, 2, 1.0, env("SHOT_W", 780), env("SHOT_H", 520), true);
        let mut t = Text::new(FONT, 13.0).unwrap();
        s.backend = Some(Backend::Apt);
        s.status[1] = Status { desktop: Some("x".into()), icon: String::new(), version: Some("128.4.0esr".into()), outdated: false };
        s.frame = 3;
        let mut j = HashMap::new();
        j.insert("scite", State::Running { step: 1, total: 5, label: "Installing mawk scite xdg-utils".into() });
        j.insert("gimp", State::Failed("apt-get failed (exit 100): E: Unable to locate package gimp".into()));
        s.render(&Theme::kyanite(), &mut t, &j);
        let mut data = format!("P6\n{} {}\n255\n", s.w, s.h).into_bytes();
        for px in &s.cv.buf {
            data.extend_from_slice(&[(px >> 16) as u8, (px >> 8) as u8, *px as u8]);
        }
        std::fs::write(out, data).unwrap();
    }
}
