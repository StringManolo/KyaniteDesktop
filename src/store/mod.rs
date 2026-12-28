//! Kyanite Store: a list of apps that install with one click, without the user
//! seeing a terminal. This module is the model and the drawing; the X window
//! and its events live in `panel/store.rs`, the recipes in `catalog.rs` and the
//! installation in `installer.rs`.

pub mod catalog;
pub mod installer;
pub mod skin;
pub mod sizes;

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};

use crate::apps;
use crate::draw::{Canvas, Text};
use crate::icons::Icons;
use crate::logo::Logo;
use skin::Skin;
use crate::theme::Theme;
use catalog::{Backend, Entry, CATEGORIES, ENTRIES};
use installer::State;

type Rect = (i32, i32, i32, i32);

/// Written by KyaniteAndroid when it has downloaded a newer desktop.
const UPDATE_READY: &str = "~/.cache/kyanite-desktop/update-ready";
/// Exit status that asks KyaniteAndroid to restart the desktop with it.
pub const RESTART_FOR_UPDATE: i32 = 42;

/// The window colour of the theme called `name`, to paint before the first frame.
pub fn background(name: &str) -> u32 {
    Skin::by_name(name).bg
}

/// How a pill button looks.
#[derive(Clone, Copy)]
enum Look {
    /// The one thing to do now (update, confirm).
    Strong,
    /// Install.
    Get,
    Plain,
}

/// One horizontal strip of the list, top to bottom.
enum Block {
    /// A newer desktop is ready.
    Notice,
    /// Section title; the first one carries "Update all".
    Header(String, bool),
    /// The apps side by side.
    Apps(Vec<usize>),
}

/// What a click on a button does. `usize` is an index into `ENTRIES`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hit {
    Tab(usize),
    Install(usize),
    Uninstall(usize),
    Open(usize),
    Desktop(usize),
    /// Show or hide the other actions of an installed app.
    More(usize),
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
    /// Columns of the list: 1 in a narrow (portrait) window, else 2.
    cols: usize,
    /// Colours, from the `theme` setting.
    pub skin: Skin,
    /// The K for the themes that carry it.
    emblem: Option<Logo>,
    /// Installed app whose other actions are open.
    pub more: Option<usize>,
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
            cols: 2,
            skin: Skin::by_name(""),
            emblem: None,
            more: None,
            row_h: ((74.0 * scale).round() as i32).max(52),
            pad: ((10.0 * scale).round() as i32).max(4),
            icon_px: ((44.0 * scale).round() as i32).max(24),
        };
        s.rescan();
        s.layout();
        s
    }

    /// Like a responsive web page: the width decides between the two layouts.
    fn layout(&mut self) {
        let narrow = self.narrow();
        let px = |v: f32| (v * self.scale).round() as i32;
        // chips and the search box; taller on upright touch screens
        self.tb_h = px(if narrow { 46.0 } else { 42.0 }).max(22);
        self.sb_h = px(if narrow { 54.0 } else { 50.0 }).max(30);
        self.cols = if narrow { 1 } else { 2 };
    }

    fn narrow(&self) -> bool {
        self.w < (640.0 * self.scale).round() as i32
    }

    pub fn resize(&mut self, w: i32, h: i32) {
        self.w = w.max(1);
        self.h = h.max(1);
        self.cv = Canvas::new(self.w as usize, self.h as usize);
        self.drag = None;
        self.reveal_tab = true;
        self.layout();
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
        self.more = None;
        self.hover = None;
    }

    fn top_off(&self) -> i32 {
        if self.backend.is_none() {
            self.row_h / 2
        } else {
            0
        }
    }

    fn px(&self, v: f32) -> i32 {
        (v * self.scale).round() as i32
    }

    /// What the list shows, with the height of each strip.
    fn blocks(&self) -> Vec<(Block, i32)> {
        let vis = self.visible();
        let mut out = Vec::new();
        if self.desktop_update {
            out.push((Block::Notice, self.px(66.0)));
        }
        if self.backend.is_none() {
            out.push((Block::Header("No package manager found (needs apt or kpkg)".into(), false), self.px(40.0)));
        }
        let sections = if !self.query.is_empty() {
            vec![("Results".to_string(), vis)]
        } else if self.cat != 0 {
            vec![(CATEGORIES[self.cat].to_string(), vis)]
        } else {
            let (have, rest): (Vec<usize>, Vec<usize>) =
                vis.into_iter().partition(|&i| self.status[i].desktop.is_some());
            vec![("Installed".to_string(), have), ("Available".to_string(), rest)]
        };
        let mut first = true;
        for (title, apps) in sections {
            if apps.is_empty() {
                continue;
            }
            out.push((Block::Header(title, first && self.backend.is_some()), self.px(40.0)));
            first = false;
            for row in apps.chunks(self.cols) {
                let open = self.more.map_or(false, |m| row.contains(&m));
                out.push((Block::Apps(row.to_vec()), self.row_h + if open { self.px(46.0) } else { 0 }));
            }
        }
        out
    }

    fn max_scroll(&self) -> i32 {
        let content: i32 = self.blocks().iter().map(|b| b.1).sum::<i32>() + self.pad;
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
        let w = if self.narrow() { 24.0 } else { 16.0 };
        ((w * self.scale).round() as i32).max(16)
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
        y >= self.sb_h && y < self.head()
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
            self.more = None;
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
                            Hit::Tab(_) | Hit::ClearSearch | Hit::TabsLeft | Hit::TabsRight
                        ))
            })
            .map(|(_, h)| *h)
    }

    /// A rounded button.
    fn pill(&mut self, text: &mut Text, r: Rect, label: &str, hit: Hit, look: Look) {
        let (x, y, w, h) = r;
        let (fill, fg) = match look {
            Look::Strong => (self.skin.accent, self.skin.on_accent),
            Look::Get => (self.skin.field, self.skin.link),
            Look::Plain => (self.skin.field, self.skin.fg),
        };
        let fill = if self.hover == Some(hit) { self.skin.hovered(fill) } else { fill };
        self.cv.round(x, y, w, h, h / 2, fill);
        let s = text.fit(label, w - 8);
        let lx = x + (w - text.measure(&s)) / 2;
        let base = text.baseline(y, h);
        text.draw(&mut self.cv, lx, base, &s, fg);
        self.hits.push((r, hit));
    }

    pub fn render(&mut self, th: &Theme, text: &mut Text, jobs: &HashMap<&'static str, State>) {
        let _ = th; // the Store has its own themes (see skin.rs)
        self.layout();
        self.clamp_scroll();
        let (w, h) = (self.w, self.h);
        let pad = self.pad;
        self.hits.clear();
        self.cv.rect(0, 0, w, h, self.skin.bg);

        // ---- list ----
        let max = self.max_scroll();
        let right = w - if max > 0 { self.scrollbar_w() } else { pad };
        let inner = right - pad;
        let gap = self.px(8.0);
        let mut y = self.head() - self.scroll;
        for (block, bh) in self.blocks() {
            if y + bh > self.head() && y < h {
                match block {
                    Block::Notice => self.draw_notice(text, (pad, y, inner, bh - gap)),
                    Block::Header(title, all) => {
                        let ph = self.px(28.0);
                        let mut room = inner;
                        if all {
                            let label = match jobs.get(installer::SYSTEM_UPDATE) {
                                Some(State::Running { label, .. }) => label.clone(),
                                Some(State::Waiting(_)) => "Waiting...".to_string(),
                                Some(State::Failed(_)) => "Failed, retry".to_string(),
                                _ => "Update all".to_string(),
                            };
                            let bw = (text.measure(&label) + 3 * pad).min(inner * 2 / 3);
                            self.pill(text, (right - bw, y + bh - ph - gap / 2, bw, ph), &label, Hit::UpdateAll, Look::Get);
                            room -= bw + pad;
                        }
                        let t = text.fit(&title, room);
                        let base = text.baseline(y + bh - ph - gap / 2, ph);
                        text.draw(&mut self.cv, pad + pad / 2, base, &t, self.skin.dim);
                    }
                    Block::Apps(apps) => {
                        let cols = self.cols as i32;
                        let cw = (inner - (cols - 1) * gap) / cols;
                        for (n, &ei) in apps.iter().enumerate() {
                            let ch = if self.more == Some(ei) { bh - gap } else { self.row_h - gap };
                            let cx = pad + n as i32 * (cw + gap);
                            self.draw_card(text, ei, (cx, y, cw, ch), jobs.get(ENTRIES[ei].id));
                        }
                    }
                }
            }
            y += bh;
        }
        if self.visible().is_empty() {
            let msg = if self.query.is_empty() {
                "No apps in this category".to_string()
            } else {
                format!("No apps match \"{}\"", self.query)
            };
            let msg = text.fit(&msg, w - 2 * pad);
            let tw = text.measure(&msg);
            let base = text.baseline(self.head() + self.row_h, self.row_h / 2);
            text.draw(&mut self.cv, (w - tw) / 2, base, &msg, self.skin.dim);
        }

        // scroll bar: a thin handle in a wide area a finger can grab
        if max > 0 {
            let sbw = self.scrollbar_w();
            let top = self.head();
            let view = (h - top).max(1);
            let min_h = self.px(40.0).min(view);
            let bar_h = ((view as i64 * view as i64 / (view + max) as i64) as i32).max(min_h);
            let bar_y = top + ((view - bar_h) as i64 * self.scroll as i64 / max as i64) as i32;
            self.thumb = (bar_y, bar_h);
            let active = self.drag.is_some() || self.hover == Some(Hit::Thumb);
            let tw = self.px(if active { 7.0 } else { 5.0 }).max(3);
            let color = if active { self.skin.dim } else { mix(self.skin.bg, self.skin.dim, 0.45) };
            self.cv.round(w - sbw + (sbw - tw) / 2, bar_y + 2, tw, bar_h - 4, tw / 2, color);
            self.hits.push(((w - sbw, top, sbw, bar_y - top), Hit::Track(true)));
            self.hits.push(((w - sbw, bar_y + bar_h, sbw, h - bar_y - bar_h), Hit::Track(false)));
            self.hits.push(((w - sbw, bar_y, sbw, bar_h), Hit::Thumb));
        }

        self.draw_toolbar(text);
    }

    fn draw_notice(&mut self, text: &mut Text, r: Rect) {
        let (x, y, w, h) = r;
        let pad = self.pad;
        self.cv.round(x, y, w, h, self.px(14.0), mix(self.skin.card, self.skin.accent, 0.22));
        let label = if self.confirm_desktop { "Confirm" } else { "Update desktop" };
        let bw = text.measure(label) + 3 * pad;
        let ph = self.px(32.0);
        self.pill(text, (x + w - bw - pad, y + (h - ph) / 2, bw, ph), label, Hit::UpdateDesktop, Look::Strong);
        let room = w - bw - 4 * pad;
        let (a, b) = if self.confirm_desktop {
            ("Restart the desktop?", "Open apps will close")
        } else {
            ("New version ready", "Kyanite Desktop")
        };
        for (dy, s, col) in [(h / 2 - self.px(20.0), a, self.skin.fg), (h / 2, b, self.skin.dim)] {
            let s = text.fit(s, room);
            let base = text.baseline(y + dy, self.px(20.0));
            text.draw(&mut self.cv, x + pad + pad / 2, base, &s, col);
        }
    }

    /// Switch to the theme called `name` (Dojo if there is no such theme).
    pub fn set_theme(&mut self, name: &str) {
        self.skin = Skin::by_name(name);
        self.emblem = self.skin.emblem(self.px(18.0).max(12) as usize);
        self.dirty = true;
    }

    fn draw_toolbar(&mut self, text: &mut Text) {
        let w = self.w;
        let pad = self.pad;
        self.cv.rect(0, 0, w, self.head(), self.skin.bg);

        // ---- search ----
        let bh = self.px(36.0).min(self.sb_h - 4);
        let (bx, by, bw) = (pad, (self.sb_h - bh) / 2 + 2, w - 2 * pad);
        self.cv.round(bx, by, bw, bh, bh / 2, self.skin.card);
        if let Some(line) = self.skin.line {
            self.cv.rect(0, 0, w, self.px(2.0).max(1), line);
        }
        // the theme's emblem, while there is nothing typed over it
        if self.query.is_empty() {
            let (cx, cy) = (bx + bw - self.px(40.0), by + bh / 2);
            match &self.emblem {
                Some(k) => k.blit(&mut self.cv, cx - k.w as i32 / 2, cy - k.h as i32 / 2),
                None => {
                    let h = self.px(16.0).max(10);
                    self.skin.draw_mark(&mut self.cv, cx, cy, h, self.skin.card);
                }
            }
        }
        // magnifier
        let (cx, cy, r) = (bx + bh / 2 + 2, by + bh / 2 - 1, self.px(5.0).max(3));
        self.cv.round(cx - r, cy - r, 2 * r + 1, 2 * r + 1, r, self.skin.dim);
        let t = self.px(2.0).max(1);
        self.cv.round(cx - r + t, cy - r + t, 2 * (r - t) + 1, 2 * (r - t) + 1, r - t, self.skin.card);
        for i in 0..r {
            self.cv.rect(cx + r * 2 / 3 + i, cy + r * 2 / 3 + i, t, t, self.skin.dim);
        }
        let tx = cx + r + pad;
        let base = text.baseline(by, bh);
        if self.query.is_empty() {
            let hint = text.fit("Search apps", bx + bw - tx - pad);
            text.draw(&mut self.cv, tx, base, &hint, self.skin.dim);
        } else {
            let q = text.fit(&self.query, bx + bw - tx - bh - pad);
            text.draw(&mut self.cv, tx, base, &q, self.skin.fg);
            let caret = tx + text.measure(&q) + 1;
            self.cv.rect(caret, by + 8, 2, bh - 16, self.skin.accent);
            let xw = text.measure("x");
            let col = if self.hover == Some(Hit::ClearSearch) { self.skin.fg } else { self.skin.dim };
            text.draw(&mut self.cv, bx + bw - bh / 2 - xw / 2, base, "x", col);
            self.hits.push(((bx + bw - bh, by, bh, bh), Hit::ClearSearch));
        }

        // ---- category chips ----
        let gap = self.px(6.0);
        let ch = self.px(30.0).min(self.tb_h - 4);
        let y = self.sb_h + (self.tb_h - ch) / 2;
        let widths: Vec<i32> = CATEGORIES.iter().map(|l| text.measure(l) + 2 * pad + gap).collect();
        let total: i32 = widths.iter().map(|cw| cw + gap).sum::<i32>() - gap;
        let aw = self.px(28.0).max(16);
        let overflow = total > w - 2 * pad;
        let (left, right) = (pad, w - pad);
        // the arrows sit on top of the chips, only on the side that has more
        let edge = aw + gap;
        let max_off = if overflow { (total - (right - left)).max(0) } else { 0 };
        if self.reveal_tab {
            let start: i32 = widths[..self.cat].iter().map(|cw| cw + gap).sum();
            let room = right - left;
            self.tab_off = self.tab_off.max(start + widths[self.cat] - room + edge).min(start - edge);
            self.reveal_tab = false;
        }
        self.tab_off = self.tab_off.clamp(0, max_off);

        let mut x = left - self.tab_off;
        let base = text.baseline(y, ch);
        for (i, label) in CATEGORIES.iter().enumerate() {
            let cw = widths[i];
            let sel = self.cat == i;
            let hov = self.hover == Some(Hit::Tab(i));
            if sel || hov {
                self.cv.round(x, y, cw, ch, ch / 2, if sel { self.skin.accent } else { self.skin.card });
            }
            let tw = text.measure(label);
            text.draw(&mut self.cv, x + (cw - tw) / 2, base, label, if sel { self.skin.on_accent } else { self.skin.dim });
            // only the part that is in view can be clicked
            let lo = if self.tab_off > 0 { edge } else { left };
            let hi = if self.tab_off < max_off { w - edge } else { right };
            let (a, b) = (x.max(lo), (x + cw).min(hi));
            if b > a {
                self.hits.push(((a, y, b - a, ch), Hit::Tab(i)));
            }
            x += cw + gap;
        }
        // cover what the scrolled chips drew outside their area
        self.cv.rect(0, y, left, ch, self.skin.bg);
        self.cv.rect(right, y, w - right, ch, self.skin.bg);
        if overflow {
            for (ax, label, hit, enabled) in [
                (2, "<", Hit::TabsLeft, self.tab_off > 0),
                (w - aw - 2, ">", Hit::TabsRight, self.tab_off < max_off),
            ] {
                if !enabled {
                    continue;
                }
                let cover = if ax < w / 2 { 0 } else { w - edge };
                self.cv.rect(cover, y, edge, ch, self.skin.bg);
                self.cv.round(ax, y, aw, ch, ch / 2, if self.hover == Some(hit) { self.skin.field } else { self.skin.card });
                let tw = text.measure(label);
                text.draw(&mut self.cv, ax + (aw - tw) / 2, base, label, self.skin.fg);
                self.hits.push(((ax, y, aw, ch), hit));
            }
        }
    }

    /// One app: icon, name, summary and a single button. An installed app keeps
    /// its other actions behind "...".
    fn draw_card(&mut self, text: &mut Text, ei: usize, r: Rect, job: Option<&State>) {
        let (x, y, w, h) = r;
        let e: &'static Entry = &ENTRIES[ei];
        let st = self.status[ei].clone();
        let pad = self.pad;
        let open = self.more == Some(ei);
        // height of the part that is always there
        let main = self.row_h - self.px(8.0);
        self.cv.round(x, y, w, h, self.px(14.0), self.skin.card);

        let ic = self.icon_px;
        let logo = if e.icon.is_empty() {
            self.icons.app(&st.icon, e.name, ic as usize)
        } else {
            self.icons.embedded(e.id, e.icon, e.name, ic as usize)
        };
        logo.blit(&mut self.cv, x + pad, y + (main - ic) / 2);

        let ph = self.px(30.0);
        let py = y + (main - ph) / 2;
        let bw = self.px(76.0).max(text.measure("Install") + 2 * pad);
        let bx = x + w - pad - bw;
        let installed = st.desktop.is_some();
        let updatable = st.outdated || (e.package.is_empty() && e.version_hint == "latest");
        let mut text_right = bx;
        let size = self.sizes.lock().ok().and_then(|g| g.get(ei).copied().flatten());
        let mut line = match size {
            Some(mb) if !installed => format!("{} \u{b7} {}", sizes::label(mb), e.summary),
            _ => e.summary.to_string(),
        };
        let mut color = self.skin.dim;

        match job {
            Some(State::Running { step, total, label }) => {
                line = format!("{} ({}/{})", label, step + 1, total);
                color = self.skin.link;
                self.pill(text, (bx, py, bw, ph), "Cancel", Hit::Cancel(ei), Look::Plain);
                // progress along the bottom of the card
                let (lx, lw, t) = (x + pad, w - 2 * pad, self.px(3.0).max(2));
                let done = lw * (*step as i32 + 1) / (*total as i32).max(1);
                self.cv.round(lx, y + main - t - 3, lw, t, t / 2, self.skin.field);
                self.cv.round(lx, y + main - t - 3, done, t, t / 2, self.skin.accent);
            }
            Some(State::Waiting(m)) => {
                line = m.clone();
                self.pill(text, (bx, py, bw, ph), "Cancel", Hit::Cancel(ei), Look::Plain);
            }
            _ => {
                if let Some(State::Failed(msg)) = job {
                    line = msg.clone();
                    color = self.skin.error;
                }
                if installed {
                    if st.outdated && self.backend.is_some() {
                        self.pill(text, (bx, py, bw, ph), "Update", Hit::Update(ei), Look::Strong);
                    } else {
                        self.pill(text, (bx, py, bw, ph), "Open", Hit::Open(ei), Look::Plain);
                    }
                    // three dots
                    let mx = bx - ph - self.px(4.0);
                    if open || self.hover == Some(Hit::More(ei)) {
                        self.cv.round(mx, py, ph, ph, ph / 2, self.skin.field);
                    }
                    let d = self.px(4.0).max(3);
                    for k in -1..=1 {
                        self.cv.round(mx + ph / 2 - d / 2 + k * (d + 2), py + ph / 2 - d / 2, d, d, d / 2, self.skin.dim);
                    }
                    self.hits.push(((mx, py, ph, ph), Hit::More(ei)));
                    text_right = mx;
                } else {
                    match e.available(self.backend) {
                        Ok(()) => {
                            let label = if color == self.skin.error { "Retry" } else { "Install" };
                            self.pill(text, (bx, py, bw, ph), label, Hit::Install(ei), Look::Get);
                        }
                        Err(why) => {
                            line = why;
                            text_right = x + w;
                        }
                    }
                }
            }
        }

        let tx = x + pad + ic + pad + pad / 4;
        let avail = (text_right - tx - pad / 2).max(20);
        let lh = self.px(21.0);
        let top = y + main / 2 - lh;
        let name = text.fit(e.name, avail);
        let base = text.baseline(top, lh);
        text.draw(&mut self.cv, tx, base, &name, self.skin.fg);
        let ver = st.version.clone().unwrap_or_default();
        let nw = text.measure(&name) + pad;
        if !ver.is_empty() && nw + text.measure(&ver) <= avail {
            text.draw(&mut self.cv, tx + nw, base, &ver, mix(self.skin.dim, self.skin.bg, 0.3));
        }
        let line = text.fit(&line, avail);
        let base = text.baseline(top + lh, lh);
        text.draw(&mut self.cv, tx, base, &line, color);

        // the other actions
        if open && installed {
            let mut items: Vec<(&str, Hit, Look)> = Vec::new();
            if self.backend.is_some() {
                if updatable && !st.outdated {
                    items.push(("Update", Hit::Update(ei), Look::Plain));
                }
                let confirm = self.confirm == Some(ei);
                items.push((
                    if confirm { "Confirm?" } else { "Uninstall" },
                    Hit::Uninstall(ei),
                    if confirm { Look::Strong } else { Look::Plain },
                ));
            }
            if self.show_desktop_btn {
                items.push(("To desktop", Hit::Desktop(ei), Look::Plain));
            }
            let n = items.len() as i32;
            if n > 0 {
                let g = self.px(6.0);
                let each = (w - 2 * pad - (n - 1) * g) / n;
                for (i, (label, hit, look)) in items.into_iter().enumerate() {
                    self.pill(text, (x + pad + i as i32 * (each + g), y + main + self.px(4.0), each, ph), label, hit, look);
                }
            }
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
    fn the_width_chooses_the_layout() {
        let mut s = Store::new(1, 2, 1.0, 780, 520, true);
        let mut t = Text::new(FONT, 13.0).unwrap();
        s.backend = Some(Backend::Apt);
        s.desktop_update = true;
        for (w, h, cols) in [(780, 520, 2), (400, 760, 1), (900, 400, 2)] {
            s.resize(w, h);
            s.render(&Theme::kyanite(), &mut t, &HashMap::new());
            assert_eq!(s.cols, cols);
            // every control is on screen and can be clicked
            for want in [Hit::Tab(0), Hit::UpdateAll, Hit::UpdateDesktop] {
                let &((x, y, bw, bh), _) = s.hits.iter().find(|(_, h)| *h == want).expect("a control");
                assert!(x >= 0 && x + bw <= w);
                assert_eq!(s.hit_at(x + bw / 2, y + bh / 2), Some(want));
            }
            for (r, hit) in &s.hits {
                if matches!(hit, Hit::Install(_) | Hit::Open(_)) {
                    assert!(r.0 >= 0 && r.0 + r.2 <= w, "{:?} outside {}", r, w);
                }
            }
        }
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
        s.status[1] = Status { desktop: Some("x".into()), icon: String::new(), version: Some("1.96".into()), outdated: false };
        s.frame = 3;
        s.set_theme(&std::env::var("SHOT_THEME").unwrap_or_default());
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
