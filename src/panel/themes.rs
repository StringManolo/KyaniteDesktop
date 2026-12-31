//! How the bars of each theme look: nine layouts over the same things (menu,
//! pinned launchers, open windows, desktops, show desktop, clock, user).
//!
//! Every function draws on the canvas of one surface (see bars.rs), in surface
//! coordinates, over the wallpaper, and records what can be clicked. Sizes are
//! in "design pixels" (`Painter::px`).

mod modern;

use std::collections::HashMap;

use super::bars::{owned_windows, unpinned_windows, Hit, HitKind, Key, Now};
use super::{Pin, Task};
use crate::draw::{Canvas, Text};
use crate::icons::Icons;
use crate::layout::size;
use crate::logo::Logo;

/// What the bars show.
pub(super) struct View<'a> {
    pub pins: &'a [Pin],
    pub tasks: &'a [Task],
    pub active: u32,
    pub n_desk: u32,
    pub cur_desk: u32,
    pub showing: bool,
    pub now: Now,
    pub user: &'a str,
}

/// Fonts, icons and logos in the sizes the layouts ask for.
#[derive(Default)]
pub(super) struct Cache {
    fonts: HashMap<u32, Text>,
    pub icons: Option<Icons>,
    logos: HashMap<(usize, u32), Logo>,
    windows: HashMap<(u32, usize), Logo>,
}

impl Cache {
    fn font(&mut self, px: u32) -> &mut Text {
        self.fonts
            .entry(px)
            .or_insert_with(|| Text::new(super::FONT, px as f32).expect("embedded font"))
    }

    /// Forget the icons of windows that are gone (or changed).
    pub fn forget_window(&mut self, id: u32) {
        self.windows.retain(|k, _| k.0 != id);
    }
}

pub(super) struct Painter<'a> {
    pub cv: &'a mut Canvas,
    pub hits: &'a mut Vec<Hit>,
    pub cache: &'a mut Cache,
    pub u: f32,
    pub hover: Option<HitKind>,
}

#[derive(Clone, Copy)]
enum Align {
    Left,
    Center,
    Right,
}

/// Text style: size (design pixels), colour, letter spacing, bold.
#[derive(Clone, Copy)]
struct Ts {
    size: f32,
    color: u32,
    gap: f32,
    bold: bool,
}

fn ts(size: f32, color: u32) -> Ts {
    Ts { size, color, gap: 0.0, bold: false }
}

impl Ts {
    fn gap(mut self, g: f32) -> Ts {
        self.gap = g;
        self
    }
    fn bold(mut self) -> Ts {
        self.bold = true;
        self
    }
}

impl<'a> Painter<'a> {
    fn px(&self, v: f32) -> i32 {
        (v * self.u).round() as i32
    }

    fn hit(&mut self, x: i32, y: i32, w: i32, h: i32, kind: HitKind) {
        self.hits.push(Hit { x, y, w, h, kind });
    }

    fn hovered(&self, kind: HitKind) -> bool {
        self.hover == Some(kind)
    }

    fn font(&mut self, size: f32) -> &mut Text {
        let px = self.px(size).max(7) as u32;
        self.cache.font(px)
    }

    fn width(&mut self, s: &str, t: Ts) -> i32 {
        let gap = self.px(t.gap);
        let f = self.font(t.size);
        if gap == 0 {
            f.measure(s)
        } else {
            let n = s.chars().count() as i32;
            s.chars().map(|c| f.measure(c.encode_utf8(&mut [0; 4]))).sum::<i32>() + gap * (n - 1).max(0)
        }
    }

    fn fit(&mut self, s: &str, t: Ts, max: i32) -> String {
        self.font(t.size).fit(s, max.max(0))
    }

    /// Text centred vertically on `cy`; `x` is its left, middle or right.
    fn text(&mut self, x: i32, cy: i32, s: &str, t: Ts, align: Align) {
        let w = self.width(s, t);
        let mut x = match align {
            Align::Left => x,
            Align::Center => x - w / 2,
            Align::Right => x - w,
        };
        let gap = self.px(t.gap);
        let px = self.px(t.size).max(7) as u32;
        let f = self.cache.font(px);
        let base = f.baseline(cy - px as i32, 2 * px as i32);
        if gap == 0 {
            f.draw(self.cv, x, base, s, t.color);
            if t.bold {
                f.draw(self.cv, x + 1, base, s, t.color);
            }
        } else {
            for c in s.chars() {
                let mut b = [0; 4];
                let c = c.encode_utf8(&mut b);
                f.draw(self.cv, x, base, c, t.color);
                if t.bold {
                    f.draw(self.cv, x + 1, base, c, t.color);
                }
                x += f.measure(c) + gap;
            }
        }
    }

    fn logo(&mut self, cx: i32, cy: i32, size: f32, paint: Option<u32>) {
        let h = self.px(size).max(8) as usize;
        let key = (h, paint.unwrap_or(0xFF00_0000));
        if !self.cache.logos.contains_key(&key) {
            if let Some(l) = crate::logo::load(h) {
                let l = match paint {
                    Some(c) => l.painted(c),
                    None => l,
                };
                self.cache.logos.insert(key, l);
            }
        }
        match self.cache.logos.get(&key) {
            Some(l) => l.blit(self.cv, cx - l.w as i32 / 2, cy - l.h as i32 / 2),
            None => self.cv.circle(cx as f32, cy as f32, h as f32 / 3.0, 0.0, 0x54B9FB, 255),
        }
    }

    fn pin_logo(&mut self, p: &Pin, size: usize) -> Logo {
        self.cache.icons.get_or_insert_with(Icons::new).app(&p.icon, &p.name, size)
    }

    fn pin_icon(&mut self, cx: i32, cy: i32, size: f32, p: &Pin) {
        let n = self.px(size).max(8) as usize;
        let l = self.pin_logo(p, n);
        l.blit(self.cv, cx - l.w as i32 / 2, cy - l.h as i32 / 2);
    }

    /// The icon of a window: its own, the one of the launcher it belongs to,
    /// or the theme icon of its class.
    fn task_icon(&mut self, cx: i32, cy: i32, size: f32, t: &Task, v: &View) {
        let n = self.px(size).max(8) as usize;
        let l = match self.cache.windows.get(&(t.id, n)) {
            Some(l) => l.clone(),
            None => {
                let own = t
                    .icon
                    .as_ref()
                    .and_then(|(w, h, d)| crate::logo::from_argb(*w, *h, d, n));
                let l = match own {
                    Some(l) => l,
                    None => match v.pins.iter().find(|p| super::bars::belongs(p, t)) {
                        Some(p) => self.pin_logo(p, n),
                        None => {
                            let name = t.class.last().map(|s| s.as_str()).unwrap_or("");
                            self.cache.icons.get_or_insert_with(Icons::new).app(name, &t.title, n)
                        }
                    },
                };
                self.cache.windows.insert((t.id, n), l.clone());
                l
            }
        };
        l.blit(self.cv, cx - l.w as i32 / 2, cy - l.h as i32 / 2);
    }

    /// The "show desktop" sign: a small screen.
    fn screen_glyph(&mut self, cx: i32, cy: i32, size: f32, c: u32) {
        let s = self.u * size / 18.0;
        let (x, y) = (cx as f32 - 9.0 * s, cy as f32 - 8.0 * s);
        let w = (1.6 * s).max(1.0);
        let p = |a: f32, b: f32| (x + a * s, y + b * s);
        for (a, b) in [
            (p(1.0, 1.0), p(17.0, 1.0)),
            (p(17.0, 1.0), p(17.0, 12.0)),
            (p(17.0, 12.0), p(1.0, 12.0)),
            (p(1.0, 12.0), p(1.0, 1.0)),
            (p(5.0, 15.0), p(13.0, 15.0)),
        ] {
            self.cv.line(a.0, a.1, b.0, b.1, w, c);
        }
    }

    /// Paper, tiles, plates: a rounded box with a soft shadow.
    #[allow(clippy::too_many_arguments)]
    fn card(&mut self, x: i32, y: i32, w: i32, h: i32, r: f32, fill: u32, edge: Option<u32>) {
        let r = self.px(r);
        self.cv.shadow(x, y + self.px(3.0), w, h, r, self.px(6.0), 100);
        match edge {
            Some(e) => {
                self.cv.round(x, y, w, h, r, e);
                self.cv.round(x + 1, y + 1, w - 2, h - 2, (r - 1).max(0), fill);
            }
            None => self.cv.round(x, y, w, h, r, fill),
        }
    }

    /// A translucent rounded box with a one pixel edge.
    fn glass(&mut self, x: i32, y: i32, w: i32, h: i32, r: f32, fill: u32, alpha: u8, edge: u32) {
        let r = self.px(r).min(w / 2).min(h / 2);
        let inside = |dx: i32, dy: i32, w: i32, h: i32, r: i32| -> f32 {
            let cx = dx.min(w - 1 - dx);
            let cy = dy.min(h - 1 - dy);
            if cx < 0 || cy < 0 {
                0.0
            } else if cx < r && cy < r {
                let (fx, fy) = (r as f32 - cx as f32 - 0.5, r as f32 - cy as f32 - 0.5);
                (r as f32 + 0.5 - (fx * fx + fy * fy).sqrt()).clamp(0.0, 1.0)
            } else {
                1.0
            }
        };
        for dy in 0..h {
            for dx in 0..w {
                let outer = inside(dx, dy, w, h, r);
                if outer == 0.0 {
                    continue;
                }
                let inner = inside(dx - 1, dy - 1, w - 2, h - 2, (r - 1).max(0));
                self.cv.blend(x + dx, y + dy, fill, (inner * alpha as f32) as u8);
                self.cv.blend(x + dx, y + dy, edge, ((outer - inner).max(0.0) * 255.0) as u8);
            }
        }
    }

    fn disc(&mut self, cx: i32, cy: i32, r: f32, c: u32, alpha: u8) {
        let r = r * self.u;
        self.cv.circle(cx as f32, cy as f32, r, 0.0, c, alpha);
    }

    fn ring(&mut self, cx: i32, cy: i32, r: f32, width: f32, c: u32) {
        let (r, w) = (r * self.u, (width * self.u).max(1.0));
        self.cv.circle(cx as f32, cy as f32, r, w, c, 255);
    }
}

/// Which surface of the theme `id` is being painted.
pub(super) fn paint(id: &str, key: Key, p: &mut Painter, v: &View) {
    if let Some(l) = crate::looks::by_id(id) {
        return modern::paint(l, key, p, v);
    }
    match id {
        "kyanite" => kyanite(p, v),
        "panel" => panel(p, v),
        "samurai" => {
            if key == Key::Top {
                samurai_top(p, v)
            } else {
                samurai_bottom(p, v)
            }
        }
        "washi" => match key {
            Key::Clock => washi_clock(p, v),
            Key::Fan => washi_fan(p, v),
            _ => washi_enso(p, 0, 0),
        },
        "cies" => {
            if key == Key::Column {
                cies_column(p, v)
            } else {
                cies_tiles(p, v)
            }
        }
        "bandeira" => bandeira(p, v),
        "meigas" => {
            if key == Key::Top {
                meigas_top(p, v)
            } else {
                meigas_bottom(p, v)
            }
        }
        "sargadelos" => sargadelos(p, v),
        _ => dojo(p, v),
    }
}

/// The entries of a merged bar: every pin, then the windows no pin owns.
enum Entry<'a> {
    Pin(usize, &'a Pin, Vec<&'a Task>),
    Win(&'a Task),
}

fn entries<'a>(v: &View<'a>) -> Vec<Entry<'a>> {
    let mut out: Vec<Entry<'a>> = v
        .pins
        .iter()
        .enumerate()
        .map(|(i, p)| Entry::Pin(i, p, owned_windows(v.pins, v.tasks, i)))
        .collect();
    out.extend(unpinned_windows(v.pins, v.tasks).into_iter().map(Entry::Win));
    out
}

impl Entry<'_> {
    fn kind(&self) -> HitKind {
        match self {
            Entry::Pin(i, ..) => HitKind::App(*i),
            Entry::Win(t) => HitKind::Window(t.id),
        }
    }
    fn running(&self) -> bool {
        !matches!(self, Entry::Pin(_, _, w) if w.is_empty())
    }
    fn active(&self, active: u32) -> bool {
        match self {
            Entry::Pin(_, _, w) => w.iter().any(|t| t.id == active && !t.hidden),
            Entry::Win(t) => t.id == active && !t.hidden,
        }
    }
    fn label(&self) -> &str {
        match self {
            Entry::Pin(_, p, _) => &p.name,
            Entry::Win(t) => &t.title,
        }
    }
    fn icon(&self, p: &mut Painter, v: &View, cx: i32, cy: i32, size: f32) {
        match self {
            Entry::Pin(_, pin, _) => p.pin_icon(cx, cy, size, pin),
            Entry::Win(t) => p.task_icon(cx, cy, size, t, v),
        }
    }
}

/// Upright phones: less than this many design pixels across.
const NARROW: f32 = 640.0;

impl Painter<'_> {
    fn narrow(&self) -> bool {
        (self.cv.w as f32) < NARROW * self.u
    }

    /// The pager in one button, "2/4": a tap goes to the next desktop.
    #[allow(clippy::too_many_arguments)]
    fn next_desk(&mut self, cx: i32, cy: i32, w: i32, h: i32, v: &View, color: u32) {
        let s = format!("{}/{}", v.cur_desk + 1, desks(v));
        self.text(cx, cy, &s, ts(12.0, color).bold(), Align::Center);
        self.hit(cx - w / 2, cy - h / 2, w, h, HitKind::NextDesktop);
    }
}

fn desks(v: &View) -> u32 {
    v.n_desk.clamp(1, 8)
}

// ------------------------------------------------------------
// Dojo: a wooden rack on the left
// ------------------------------------------------------------

fn dojo(p: &mut Painter, v: &View) {
    let (w, h) = (p.cv.w as i32, p.cv.h as i32);
    let paper = 0xEFE3C4;
    // wood: planks of three browns
    for y in 0..h {
        let k = (y as f32 / p.u.max(0.5)) as i32 % 21;
        let c = match k {
            0..=8 => 0x3A2413,
            9..=10 => 0x321F10,
            _ => 0x442B17,
        };
        p.cv.rect(0, y, w, 1, c);
    }
    p.cv.rect(w - p.px(2.0).max(1), 0, p.px(2.0).max(1), h, 0x1B0F06);
    let cx = w / 2;

    let my = p.px(30.0);
    p.disc(cx, my, 22.0, 0xB08D55, 255);
    p.disc(cx, my, 20.0, if p.hovered(HitKind::Menu) { 0x3A2C1B } else { 0x17120C }, 255);
    p.logo(cx, my, 30.0, None);
    p.hit(0, my - p.px(24.0), w, p.px(48.0), HitKind::Menu);

    // from the bottom: show desktop, pager, clock
    let desk_y = h - p.px(14.0);
    if p.hovered(HitKind::ShowDesktop) || v.showing {
        p.cv.round(p.px(11.0), desk_y - p.px(11.0), p.px(44.0), p.px(22.0), p.px(4.0), 0x6B4D2C);
    }
    p.screen_glyph(cx, desk_y, 18.0, 0xF4E9D4);
    p.hit(0, desk_y - p.px(12.0), w, p.px(26.0), HitKind::ShowDesktop);

    let n = desks(v) as i32;
    let cell = (w - p.px(12.0) - (n - 1) * p.px(3.0)) / n;
    let cell = cell.min(p.px(20.0)).max(6);
    let mut x = cx - (n * cell + (n - 1) * p.px(3.0)) / 2;
    let py = desk_y - p.px(27.0);
    for i in 0..n as u32 {
        let on = i == v.cur_desk;
        if on {
            p.cv.rect(x, py - cell / 2, cell, cell, paper);
        } else {
            p.cv.border(x, py - cell / 2, cell, cell, 0xCDB58C);
        }
        let c = if on { 0x24160B } else { 0xF4E9D4 };
        p.text(x + cell / 2, py, &(i + 1).to_string(), ts(11.0, c), Align::Center);
        p.hit(x, py - p.px(12.0), cell + p.px(3.0), p.px(24.0), HitKind::Desktop(i));
        x += cell + p.px(3.0);
    }

    let cy = py - p.px(58.0);
    p.cv.rect(p.px(6.0), cy, w - p.px(12.0), 1, 0x8A6A42);
    p.text(cx, cy + p.px(13.0), &v.now.hm, ts(16.0, 0xF4E9D4).bold(), Align::Center);
    p.text(cx, cy + p.px(28.0), &v.now.short(), ts(10.0, 0xF4E9D4), Align::Center);
    let user = p.fit(v.user, ts(10.0, 0), w - p.px(8.0));
    p.text(cx, cy + p.px(40.0), &user, ts(10.0, 0xCDB58C), Align::Center);

    // the rack
    let top = p.px(58.0);
    let list = entries(v);
    let room = cy - p.px(4.0) - top;
    if list.is_empty() || room < 20 {
        return;
    }
    // one column; two of small keys when there are too many for that
    let n = list.len() as i32;
    let cols = if room / n < p.px(27.0) { 2 } else { 1 };
    let rows = (n + cols - 1) / cols;
    let slot = (room / rows).min(p.px(46.0)).max(p.px(20.0));
    let (kx, kw) = if cols == 1 { (p.px(11.0), p.px(44.0)) } else { (p.px(7.0), p.px(25.0)) };
    for (k, e) in list.iter().enumerate() {
        let (col, row) = (k as i32 % cols, k as i32 / cols);
        let y = top + row * slot;
        if y + slot > top + room {
            break;
        }
        let bx = kx + col * (kw + p.px(2.0));
        let kind = e.kind();
        let act = e.active(v.active);
        let bh = slot - p.px(if cols == 1 { 4.0 } else { 2.0 });
        let fill = if act {
            paper
        } else if p.hovered(kind) {
            0x4A3520
        } else {
            0x241A10
        };
        p.cv.round(bx, y, kw, bh, p.px(4.0), 0x6B4D2C);
        p.cv.round(bx + 1, y + 1, kw - 2, bh - 2, p.px(3.0), fill);
        let sz = 28.0f32.min(bh.min(kw) as f32 / p.u - 5.0);
        e.icon(p, v, bx + kw / 2, y + bh / 2, sz);
        if e.running() {
            let mh = if act { bh * 2 / 3 } else { bh / 4 };
            let mx = if cols == 1 { p.px(2.0) } else if col == 0 { p.px(2.0) } else { w - p.px(7.0) };
            p.cv.round(mx, y + (bh - mh) / 2, p.px(4.0), mh, p.px(2.0), paper);
        }
        if cols == 1 {
            p.hit(0, y, w, bh, kind);
        } else {
            p.hit(bx, y, kw, bh, kind);
        }
    }
}

// ------------------------------------------------------------
// Kyanite: no bar, icons on a mist-blue fade
// ------------------------------------------------------------

fn kyanite(p: &mut Painter, v: &View) {
    let (w, h) = (p.cv.w as i32, p.cv.h as i32);
    let navy = 0x051024;
    p.cv.fade(0, 0, w, h / 2, navy, 0, 150);
    p.cv.fade(0, h / 2, w, h - h / 2, navy, 150, 225);

    if p.narrow() {
        // icons on top, the rest in a row below them
        let y = h - p.px(14.0);
        p.logo(p.px(20.0), y, 22.0, None);
        p.hit(0, y - p.px(14.0), p.px(44.0), p.px(28.0), HitKind::Menu);
        let right = w - p.px(12.0);
        let clock = ts(18.0, 0xEAF4FF).gap(3.0);
        p.text(right, y, &v.now.hm, clock, Align::Right);
        let x = right - p.width(&v.now.hm, clock) - p.px(30.0);
        p.screen_glyph(x, y, 15.0, if v.showing { 0x54B9FB } else { 0x8FB4E0 });
        p.hit(x - p.px(18.0), y - p.px(14.0), p.px(36.0), p.px(28.0), HitKind::ShowDesktop);
        p.next_desk(x - p.px(44.0), y, p.px(44.0), p.px(28.0), v, 0x54B9FB);
        kyanite_apps(p, v, p.px(6.0), w - p.px(6.0), h - p.px(58.0), p.px(28.0), false);
        return;
    }

    let base = h - p.px(30.0);
    p.logo(p.px(42.0), base, 34.0, None);
    p.hit(p.px(20.0), base - p.px(24.0), p.px(46.0), p.px(48.0), HitKind::Menu);

    // right: clock and date, then pager and show desktop before it
    let right = w - p.px(20.0);
    let clock = ts(26.0, 0xEAF4FF).gap(5.0);
    p.text(right, h - p.px(33.0), &v.now.hm, clock, Align::Right);
    let date = format!("{}. {}. {}.", v.now.wday, v.now.mday, v.user);
    p.text(right, h - p.px(13.0), &date, ts(10.0, 0x54B9FB).gap(1.0), Align::Right);
    let cw = p.width(&v.now.hm, clock).max(p.width(&date, ts(10.0, 0).gap(1.0)));

    let n = desks(v) as i32;
    let mut x = right - cw - p.px(20.0) - p.px(24.0);
    let cy = h - p.px(24.0);
    p.screen_glyph(x + p.px(12.0), cy, 16.0, if v.showing { 0x54B9FB } else { 0x8FB4E0 });
    p.hit(x, cy - p.px(18.0), p.px(26.0), p.px(36.0), HitKind::ShowDesktop);
    x -= n * p.px(24.0) + p.px(6.0);
    let pager_x = x;
    for i in 0..n as u32 {
        let c = if i == v.cur_desk { 0x54B9FB } else { 0x5B7190 };
        p.cv.rect(x + p.px(2.0), cy - 1, p.px(18.0), p.px(3.0).max(2), c);
        p.hit(x, cy - p.px(18.0), p.px(24.0), p.px(36.0), HitKind::Desktop(i));
        x += p.px(24.0);
    }
    kyanite_apps(p, v, p.px(76.0), pager_x - p.px(8.0), h - p.px(54.0), p.px(54.0), true);
}

/// The icons of the Kyanite bar between `lo` and `hi`, in the row of height
/// `rh` starting at `top`.
fn kyanite_apps(p: &mut Painter, v: &View, lo: i32, hi: i32, top: i32, rh: i32, lines: bool) {
    let w = p.cv.w as i32;
    let list = entries(v);
    if list.is_empty() {
        return;
    }
    let slot = ((hi - lo) / list.len() as i32).min(p.px(52.0)).max(p.px(20.0));
    let total = (slot * list.len() as i32).min(hi - lo);
    // centred on the screen when there is room
    let mut x = ((w - total) / 2).min(hi - total).max(lo);
    let cy = top + rh / 2 - p.px(2.0);
    if lines {
        let ly = cy + p.px(5.0);
        let line = p.px(110.0).min(x - lo - p.px(10.0));
        if line > p.px(20.0) {
            p.cv.hfade(x - p.px(10.0) - line, ly, line, 1, 0xA0C8F0, 0, 200);
        }
        let line = p.px(110.0).min(hi - x - total - p.px(10.0));
        if line > p.px(20.0) {
            p.cv.hfade(x + total + p.px(10.0), ly, line, 1, 0xA0C8F0, 200, 0);
        }
    }
    for e in &list {
        if x + slot > hi + 1 {
            break;
        }
        let kind = e.kind();
        if p.hovered(kind) {
            p.glass(x, top, slot, rh - p.px(6.0), 10.0, 0x54B9FB, 40, 0x35577F);
        }
        let sz = (rh as f32 / p.u - 10.0).min(32.0).min(slot as f32 / p.u - 6.0);
        e.icon(p, v, x + slot / 2, cy, sz);
        if e.running() {
            let act = e.active(v.active);
            let lw = p.px(if act { 30.0 } else { 8.0 }).min(slot);
            let c = if act { 0x54B9FB } else { 0x8FB4E0 };
            p.cv.rect(x + (slot - lw) / 2, top + rh - p.px(5.0), lw, p.px(2.0).max(2), c);
        }
        p.hit(x, top, slot, rh, kind);
        x += slot;
    }
}

// ------------------------------------------------------------
// Panel: an instrument column on the right
// ------------------------------------------------------------

fn panel(p: &mut Painter, v: &View) {
    let (w, h) = (p.cv.w as i32, p.cv.h as i32);
    for x in 0..w {
        let t = x as f32 / w.max(1) as f32;
        let c = |a: f32, b: f32| (a + (b - a) * t) as u32;
        p.cv.rect(x, 0, 1, h, (c(52.0, 43.0) << 16) | (c(51.0, 42.0) << 8) | c(46.0, 38.0));
    }
    p.cv.rect(0, 0, p.px(2.0).max(1), h, 0x171612);
    let sep = |p: &mut Painter, y: i32| {
        p.cv.rect(0, y, w, 1, 0x171612);
        p.cv.rect(0, y + 1, w, 1, 0x47463F);
    };
    let pad = p.px(10.0);
    let inner = w - 2 * pad;

    // clock
    let (bx, by) = (pad, p.px(7.0));
    p.cv.round(bx, by, inner, p.px(42.0), p.px(4.0), 0x0D1410);
    p.text(w / 2, by + p.px(21.0), &v.now.hm, ts(30.0, 0x7CF2B0).gap(3.0), Align::Center);
    let small = ts(10.0, 0xB4B1A9);
    let date = format!("{} {} {}", v.now.wday, v.now.mday, v.now.mon).to_uppercase();
    let dy = by + p.px(52.0);
    p.text(bx, dy, &date, small, Align::Left);
    let user = p.fit(v.user, small, p.px(60.0));
    p.text(bx + inner, dy, &user, small, Align::Right);
    let mut y = dy + p.px(10.0);
    sep(p, y);

    // launchers: the menu and the pins, three per row
    let head = ts(9.0, 0x8C8A82).gap(2.0);
    p.text(pad, y + p.px(11.0), "LAUNCH", head, Align::Left);
    y += p.px(21.0);
    let gap = p.px(4.0);
    let (tw, th) = ((inner - 2 * gap) / 3, p.px(34.0));
    let count = (v.pins.len() + 1).min(9);
    for i in 0..count {
        let x = pad + (i as i32 % 3) * (tw + gap);
        let ty = y + (i as i32 / 3) * (th + gap);
        let kind = if i == 0 { HitKind::Menu } else { HitKind::Pinned(i - 1) };
        let fill = if p.hovered(kind) {
            0x55544C
        } else if i == 0 {
            0x1D1C18
        } else {
            0x3B3A34
        };
        p.cv.round(x, ty, tw, th, p.px(4.0), fill);
        if i == 0 {
            p.logo(x + tw / 2, ty + th / 2, 24.0, None);
        } else {
            p.pin_icon(x + tw / 2, ty + th / 2, 22.0, &v.pins[i - 1]);
        }
        p.hit(x, ty, tw, th, kind);
    }
    y += ((count as i32 + 2) / 3) * (th + gap) + p.px(2.0);
    sep(p, y);

    // pager and show desktop at the bottom
    let foot = h - p.px(48.0);
    sep(p, foot);
    let n = desks(v) as i32;
    let show_w = p.px(34.0);
    let cell = (inner - show_w - n * gap) / n;
    let mut x = pad;
    for i in 0..n as u32 {
        let on = i == v.cur_desk;
        p.cv.rect(x, foot + p.px(6.0), cell, p.px(36.0), if on { 0x2E4664 } else { 0x1D1C18 });
        p.cv.border(x, foot + p.px(6.0), cell, p.px(36.0), if on { 0x64B0FE } else { 0x57564E });
        p.text(x + cell / 2, foot + p.px(24.0), &(i + 1).to_string(), ts(12.0, 0xFFFFFF), Align::Center);
        p.hit(x, foot, cell + gap, p.px(48.0), HitKind::Desktop(i));
        x += cell + gap;
    }
    let sx = w - pad - show_w;
    let fill = if v.showing { 0x55544C } else { 0x3B3A34 };
    p.cv.round(sx, foot + p.px(6.0), show_w, p.px(36.0), p.px(4.0), fill);
    p.screen_glyph(sx + show_w / 2, foot + p.px(24.0), 18.0, 0xFFFFFF);
    p.hit(sx, foot, show_w, p.px(48.0), HitKind::ShowDesktop);

    // the windows fill what is left
    p.text(pad, y + p.px(11.0), "WINDOWS", head, Align::Left);
    y += p.px(21.0);
    let n = v.tasks.len() as i32;
    let room = foot - y - p.px(2.0);
    if n == 0 || room < p.px(16.0) {
        return;
    }
    let row = (room / n).min(p.px(27.0)).max(p.px(14.0));
    for t in v.tasks {
        if y + row > foot {
            break;
        }
        let kind = HitKind::Window(t.id);
        let act = t.id == v.active && !t.hidden;
        if act || p.hovered(kind) {
            p.cv.round(pad, y, inner, row - 1, p.px(4.0), if act { 0x1D1C18 } else { 0x3B3A34 });
        }
        let cy = y + row / 2;
        if act {
            p.disc(pad + p.px(11.0), cy, 6.5, 0x64B0FE, 70);
        }
        p.disc(pad + p.px(11.0), cy, 3.5, if act { 0x64B0FE } else { 0x66645C }, 255);
        let size = 12.0f32.min(row as f32 / p.u - 3.0).max(10.0);
        let st = ts(size, if t.hidden { 0x8C8A82 } else { 0xFFFFFF });
        let label = p.fit(&t.title, st, inner - p.px(28.0));
        p.text(pad + p.px(22.0), cy, &label, st, Align::Left);
        p.hit(0, y, w, row, kind);
        y += row;
    }
}

// ------------------------------------------------------------
// Samurai: the edge of a blade, no bar
// ------------------------------------------------------------

const EDGE_BLUE: u32 = 0x4E95FF;

fn blade_mark(p: &mut Painter, x: f32, y: f32, w: f32, h: f32, skew: f32, c: u32) {
    let s = p.u;
    let pts = [
        (x + skew * s, y),
        (x + (skew + w) * s, y),
        (x + w * s, y + h * s),
        (x, y + h * s),
    ];
    p.cv.poly(&pts, c, 255);
}

fn samurai_top(p: &mut Painter, v: &View) {
    let (w, h) = (p.cv.w as i32, p.cv.h as i32);
    p.cv.fade(0, 0, w, h, 0x000000, 235, 0);
    let ly = p.px(46.0).min(h - 2);
    let len = p.px(560.0).min(w);
    p.cv.hfade(0, ly, len * 3 / 5, p.px(2.0).max(1), 0xFFFFFF, 255, 200);
    p.cv.hfade(len * 3 / 5, ly, len - len * 3 / 5, p.px(2.0).max(1), 0xBFC6D2, 200, 0);
    blade_mark(p, p.px(72.0) as f32, p.px(40.0) as f32, 6.0, 12.0, 4.0, EDGE_BLUE);

    let cy = p.px(23.0);
    let mut x = p.px(10.0);
    let bw = p.px(54.0);
    p.logo(x + bw / 2, cy, 30.0, None);
    p.hit(x, 0, bw, p.px(44.0), HitKind::Menu);
    x += bw + p.px(18.0);

    let narrow = p.narrow();
    let clock = if narrow { ts(20.0, 0xF3F3F3).gap(2.0) } else { ts(30.0, 0xF3F3F3).gap(4.0) };
    let right = w - p.px(if narrow { 8.0 } else { 16.0 });
    p.text(right, p.px(18.0), &v.now.hm, clock, Align::Right);
    let date = if narrow {
        v.now.short()
    } else {
        format!("{} — {} {} {}", v.user, v.now.wday, v.now.mday, v.now.mon)
    };
    // below the blade line when the surface has room for it
    p.text(right, p.px(37.0), &date, ts(11.0, 0xE4E4E4), Align::Right);
    let limit = right - p.width(&v.now.hm, clock).max(p.width(&date, ts(11.0, 0))) - p.px(12.0);

    if narrow {
        x -= p.px(16.0);
    }
    let bw = ((limit - x) / v.pins.len().max(1) as i32).min(p.px(46.0)).max(p.px(28.0));
    for (i, pin) in v.pins.iter().enumerate() {
        if x + bw > limit {
            break;
        }
        let kind = HitKind::Pinned(i);
        if p.hovered(kind) {
            blade_mark(p, x as f32 + 2.0, p.px(6.0) as f32, 34.0, 34.0, 8.0, 0x22304A);
        }
        let sz = 26.0f32.min(bw as f32 / p.u - 4.0);
        p.pin_icon(x + bw / 2, cy, sz, pin);
        p.hit(x, 0, bw, p.px(44.0), kind);
        x += bw;
    }
}

fn samurai_bottom(p: &mut Painter, v: &View) {
    let (w, h) = (p.cv.w as i32, p.cv.h as i32);
    p.cv.fade(0, 0, w, h, 0x000000, 0, 240);
    let len = p.px(600.0).min(w);
    let t = p.px(2.0).max(1);
    p.cv.hfade(w - len, 1, len * 2 / 5, t, 0xBFC6D2, 0, 200);
    p.cv.hfade(w - len + len * 2 / 5, 1, len - len * 2 / 5, t, 0xFFFFFF, 200, 255);

    let cy = h - p.px(21.0);
    let y0 = cy - p.px(21.0);
    let mut x = p.px(10.0);
    let bw = p.px(44.0);
    p.screen_glyph(x + bw / 2, cy, 18.0, if v.showing { EDGE_BLUE } else { 0xFFFFFF });
    p.hit(x, y0, bw, h - y0, HitKind::ShowDesktop);
    x += bw + p.px(4.0);

    // pager on the right
    let n = desks(v) as i32;
    let d = p.px(30.0);
    let pager_x;
    if p.narrow() {
        pager_x = w - p.px(48.0);
        p.disc(w - p.px(27.0), cy, 17.0, EDGE_BLUE, 255);
        p.next_desk(w - p.px(27.0), cy, p.px(42.0), p.px(42.0), v, 0xFFFFFF);
    } else {
        let mut px = w - p.px(10.0) - n * d - (n - 1) * p.px(4.0);
        pager_x = px;
        for i in 0..n as u32 {
            let c = px + d / 2;
            if i == v.cur_desk {
                p.disc(c, cy, 15.0, EDGE_BLUE, 255);
            } else {
                p.ring(c, cy, 15.0, 2.0, 0x777777);
            }
            p.text(c, cy, &(i + 1).to_string(), ts(13.0, 0xFFFFFF), Align::Center);
            p.hit(px, y0, d + p.px(4.0), h - y0, HitKind::Desktop(i));
            px += d + p.px(4.0);
        }
    }

    let n = v.tasks.len() as i32;
    let room = pager_x - p.px(8.0) - x;
    if n == 0 || room < p.px(24.0) {
        return;
    }
    // too many for names: icons, the active one crossed by the blade mark
    if room / n < p.px(104.0) {
        let slot = (room / n).min(p.px(44.0)).max(p.px(20.0));
        for t in v.tasks {
            if x + slot > pager_x {
                break;
            }
            let kind = HitKind::Window(t.id);
            if t.id == v.active && !t.hidden {
                p.cv.rect(x + p.px(4.0), h - p.px(5.0), slot - p.px(8.0), p.px(3.0).max(2), EDGE_BLUE);
            }
            let sz = 24.0f32.min(slot as f32 / p.u - 4.0);
            p.task_icon(x + slot / 2, cy, sz, t, v);
            p.hit(x, y0, slot, h - y0, kind);
            x += slot;
        }
        return;
    }
    let max = (room / n).max(p.px(60.0));
    for t in v.tasks {
        let kind = HitKind::Window(t.id);
        let act = t.id == v.active && !t.hidden;
        let st = if act {
            ts(15.0, 0xFFFFFF).gap(1.0)
        } else {
            ts(13.0, if p.hovered(kind) { 0xFFFFFF } else { 0xA9A9A9 }).gap(1.0)
        };
        let mark = if act { p.px(20.0) } else { 0 };
        let cap = max.min(p.px(190.0)) - p.px(28.0) - mark;
        let mut label = t.title.clone();
        while p.width(&label, st) > cap && label.chars().count() > 2 {
            label.pop();
            label.pop();
            label.push('…');
        }
        let bw = p.width(&label, st) + p.px(28.0) + mark;
        if x + bw > pager_x - p.px(8.0) {
            break;
        }
        if act {
            blade_mark(p, (x + p.px(14.0)) as f32, (cy - p.px(12.0)) as f32, 4.0, 24.0, 10.0, EDGE_BLUE);
        }
        p.text(x + p.px(14.0) + mark, cy, &label, st, Align::Left);
        p.hit(x, y0, bw, h - y0, kind);
        x += bw;
    }
}

// ------------------------------------------------------------
// Washi: no bar; a clock on paper and an ensō that opens a fan
// ------------------------------------------------------------

const PAPER: u32 = 0xFEFDF8;
const PAPER_EDGE: u32 = 0xD8D0BC;
const INK: u32 = 0x202328;

fn washi_clock(p: &mut Painter, v: &View) {
    let month = match v.now.mon {
        "Jan" => "January",
        "Feb" => "February",
        "Mar" => "March",
        "Apr" => "April",
        "Jun" => "June",
        "Jul" => "July",
        "Aug" => "August",
        "Sep" => "September",
        "Oct" => "October",
        "Nov" => "November",
        "Dec" => "December",
        m => m,
    };
    let day = match v.now.wday {
        "Mon" => "Monday",
        "Tue" => "Tuesday",
        "Wed" => "Wednesday",
        "Thu" => "Thursday",
        "Fri" => "Friday",
        "Sat" => "Saturday",
        _ => "Sunday",
    };
    let date = format!("{} {} {} · {}", day, v.now.mday, month, v.user);
    let big = ts(46.0, INK).gap(3.0);
    let small = ts(13.0, 0x5F5B52);
    let w = p.width(&v.now.hm, big).max(p.width(&date, small)) + p.px(32.0);
    let w = w.min(p.cv.w as i32 - p.px(16.0));
    let (x, y) = (p.px(8.0), p.px(6.0));
    p.card(x, y, w, p.px(80.0), 1.0, PAPER, Some(PAPER_EDGE));
    p.text(x + p.px(16.0), y + p.px(31.0), &v.now.hm, big, Align::Left);
    p.text(x + p.px(16.0), y + p.px(64.0), &date, small, Align::Left);
}

/// The brush circle, 76 design pixels, with its top left corner at (x, y).
fn washi_enso(p: &mut Painter, x: i32, y: i32) {
    let s = p.u * 76.0 / 66.0;
    let (cx, cy) = (x as f32 + 33.0 * s, y as f32 + 33.0 * s);
    p.cv.circle(cx, cy, 32.0 * s, 0.0, PAPER, 255);
    let curves: [[(f32, f32); 4]; 5] = [
        [(48.0, 12.0), (36.0, 2.0), (14.0, 8.0), (8.0, 26.0)],
        [(8.0, 26.0), (3.0, 44.0), (18.0, 60.0), (36.0, 59.0)],
        [(36.0, 59.0), (52.0, 58.0), (62.0, 45.0), (60.0, 31.0)],
        [(60.0, 31.0), (59.5, 27.5), (58.0, 24.0), (56.5, 21.5)],
        [(56.5, 21.5), (55.5, 20.0), (55.0, 19.0), (54.0, 18.0)],
    ];
    let mut last: Option<(f32, f32)> = None;
    for c in curves {
        for i in 0..=14 {
            let t = i as f32 / 14.0;
            let m = 1.0 - t;
            let k = [m * m * m, 3.0 * m * m * t, 3.0 * m * t * t, t * t * t];
            let px = x as f32 + s * (0..4).map(|j| k[j] * c[j].0).sum::<f32>();
            let py = y as f32 + s * (0..4).map(|j| k[j] * c[j].1).sum::<f32>();
            if let Some((ax, ay)) = last {
                p.cv.line(ax, ay, px, py, 5.0 * s, INK);
            }
            last = Some((px, py));
        }
    }
    let d = p.px(76.0);
    p.hit(x, y, d, d, HitKind::Fan);
}

fn washi_fan(p: &mut Painter, v: &View) {
    let (w, h) = (p.cv.w as i32, p.cv.h as i32);
    washi_enso(p, w - p.px(92.0), h - p.px(90.0));
    let (cx, cy) = (w - p.px(54.0), h - p.px(52.0));

    // the menu and the pins on arcs around the circle
    let count = v.pins.len() + 1;
    let mut i = 0;
    for (radius, room) in [(104.0f32, 5usize), (158.0, 7), (212.0, 9)] {
        let here = room.min(count - i);
        if here == 0 {
            break;
        }
        let step = (88.0 / (room - 1) as f32).min(29.0);
        for k in 0..here {
            let a = (2.0 + k as f32 * step).to_radians();
            let x = cx - (radius * p.u * a.cos()).round() as i32;
            let y = cy - (radius * p.u * a.sin()).round() as i32;
            let kind = if i == 0 { HitKind::Menu } else { HitKind::Pinned(i - 1) };
            let d = p.px(48.0);
            let fill = if p.hovered(kind) { 0xF0E9D6 } else { PAPER };
            p.card(x - d / 2, y - d / 2, d, d, 24.0, fill, Some(PAPER_EDGE));
            if i == 0 {
                p.logo(x, y, 28.0, None);
            } else {
                p.pin_icon(x, y, 26.0, &v.pins[i - 1]);
            }
            p.hit(x - d / 2, y - d / 2, d, d, kind);
            i += 1;
        }
    }

    // open windows on paper slips, up the left side
    let (sw, sh) = (p.px(140.0), p.px(38.0));
    let offs = [8.0f32, 18.0, 30.0, 42.0, 56.0, 72.0];
    let count = v.tasks.len().max(1) as i32;
    let top = p.px(46.0);
    let step = ((h - p.px(12.0) - top) / count).min(p.px(44.0)).max(p.px(22.0));
    let sh = sh.min(step - p.px(3.0));
    let mut y = h - p.px(12.0) - sh;
    for (k, t) in v.tasks.iter().enumerate() {
        if y < top {
            break;
        }
        let x = p.px(offs[k.min(offs.len() - 1)]);
        let kind = HitKind::Window(t.id);
        let act = t.id == v.active && !t.hidden;
        let fill = if p.hovered(kind) { 0xF0E9D6 } else { PAPER };
        p.card(x, y, sw, sh, 6.0, fill, Some(PAPER_EDGE));
        let mut tx = x + p.px(10.0);
        if act {
            p.cv.rect(tx, y + sh / 2 - p.px(6.0), p.px(13.0), p.px(13.0), 0xB4432F);
            tx += p.px(20.0);
        }
        let mut st = ts(13.0, if t.hidden { 0x8A857A } else { INK });
        st.bold = act;
        let label = p.fit(&t.title, st, x + sw - tx - p.px(8.0));
        p.text(tx, y + sh / 2, &label, st, Align::Left);
        p.hit(x, y, sw, sh, kind);
        y -= step;
    }

    // pager and show desktop above the arcs
    let d = p.px(34.0);
    let n = desks(v) as i32;
    let total = (n + 1) * (d + p.px(8.0));
    let mut x = w - p.px(12.0) - total + p.px(8.0);
    let py = p.px(24.0);
    for i in 0..n as u32 {
        let on = i == v.cur_desk;
        p.disc(x + d / 2, py, 17.0, INK, 255);
        if !on {
            p.disc(x + d / 2, py, 15.0, PAPER, 255);
        }
        let c = if on { 0xFFFFFF } else { INK };
        p.text(x + d / 2, py, &(i + 1).to_string(), ts(13.0, c), Align::Center);
        p.hit(x, py - d / 2, d, d, HitKind::Desktop(i));
        x += d + p.px(8.0);
    }
    p.disc(x + d / 2, py, 17.0, INK, 255);
    p.disc(x + d / 2, py, 15.0, if v.showing { PAPER_EDGE } else { PAPER }, 255);
    p.screen_glyph(x + d / 2, py, 17.0, INK);
    p.hit(x, py - d / 2, d, d, HitKind::ShowDesktop);
}

// ------------------------------------------------------------
// Cíes: square tiles in the corners
// ------------------------------------------------------------

const CREAM: u32 = 0xFEFAEF;
const SEA: u32 = 0x116E73;
const DEEP: u32 = 0x1A3C3E;

fn tile(p: &mut Painter, x: i32, y: i32, kind: Option<HitKind>, fill: u32) -> i32 {
    let s = p.px(56.0);
    let fill = match kind {
        Some(k) if p.hovered(k) && fill == CREAM => 0xE6F0EA,
        _ => fill,
    };
    p.card(x, y, s, s, 11.0, fill, None);
    if let Some(k) = kind {
        p.hit(x, y, s, s, k);
    }
    s
}

fn tile_label(p: &mut Painter, x: i32, y: i32, s: &str) {
    let st = ts(9.0, DEEP);
    let label = p.fit(s.trim_start_matches("Kyanite "), st, p.px(52.0));
    p.text(x + p.px(28.0), y + p.px(46.0), &label, st, Align::Center);
}

fn cies_column(p: &mut Painter, v: &View) {
    let (w, h) = (p.cv.w as i32, p.cv.h as i32);
    let (s, gap) = (p.px(56.0), p.px(8.0));
    let x0 = w - gap - 2 * s - gap;
    let at = |i: i32| (x0 + (i % 2) * (s + gap), gap + (i / 2) * (s + gap));

    let (x, y) = at(0);
    tile(p, x, y, Some(HitKind::Menu), CREAM);
    p.logo(x + s / 2, y + s / 2, 34.0, None);

    let (x, y) = at(1);
    tile(p, x, y, None, SEA);
    p.text(x + s / 2, y + p.px(17.0), &v.now.hm, ts(17.0, 0xFFFFFF).bold(), Align::Center);
    p.text(x + s / 2, y + p.px(33.0), &v.now.short(), ts(10.0, 0xFFFFFF), Align::Center);
    let user = p.fit(v.user, ts(10.0, 0), s - p.px(6.0));
    p.text(x + s / 2, y + p.px(45.0), &user, ts(10.0, 0xFFFFFF), Align::Center);

    for (i, pin) in v.pins.iter().enumerate() {
        let (x, y) = at(i as i32 + 2);
        if y + s > h {
            break;
        }
        tile(p, x, y, Some(HitKind::Pinned(i)), CREAM);
        p.pin_icon(x + s / 2, y + p.px(23.0), 30.0, pin);
        tile_label(p, x, y, &pin.name);
    }
}

fn cies_tiles(p: &mut Painter, v: &View) {
    let (w, h) = (p.cv.w as i32, p.cv.h as i32);
    let (s, gap) = (p.px(56.0), p.px(8.0));
    let y = h - gap - s + p.px(3.0);

    // bottom right: show desktop and the pager
    let dx = w - gap - s;
    tile(p, dx, y, Some(HitKind::ShowDesktop), if v.showing { 0xD6E6E3 } else { CREAM });
    p.screen_glyph(dx + s / 2, y + p.px(23.0), 18.0, SEA);
    tile_label(p, dx, y, "Desktop");

    let n = desks(v) as i32;
    let cell = if n > 2 { p.px(16.0) } else { p.px(22.0) };
    let narrow = p.narrow();
    let pw = if narrow { s } else { (n * cell + (n + 1) * p.px(4.0)).max(s) };
    let px = dx - gap - pw;
    p.card(px, y, pw, s, 11.0, CREAM, None);
    if narrow {
        p.next_desk(px + s / 2, y + s / 2, s, s, v, SEA);
    } else {
        let mut x = px + (pw - n * cell - (n - 1) * p.px(4.0)) / 2;
        for i in 0..n as u32 {
            let on = i == v.cur_desk;
            p.cv.round(x, y + p.px(8.0), cell, p.px(40.0), p.px(4.0), if on { SEA } else { 0xD6E6E3 });
            let c = if on { 0xFFFFFF } else { DEEP };
            p.text(x + cell / 2, y + s / 2, &(i + 1).to_string(), ts(11.0, c), Align::Center);
            p.hit(x, y, cell + p.px(4.0), s, HitKind::Desktop(i));
            x += cell + p.px(4.0);
        }
    }

    // bottom left: one tile per window, the active one raised
    let count = v.tasks.len() as i32;
    let room = px - 2 * gap;
    if count == 0 || room < p.px(24.0) {
        return;
    }
    let small = count * (s + gap) - gap > room;
    let g = if small { p.px(4.0) } else { gap };
    let side = if small { ((room + g) / count - g).min(s).max(p.px(22.0)) } else { s };
    let mut x = gap;
    for t in v.tasks {
        if x + side > px - g {
            break;
        }
        let kind = HitKind::Window(t.id);
        let act = t.id == v.active && !t.hidden;
        let ty = y + s - side - if act { p.px(4.0) } else { 0 };
        if act {
            let b = p.px(3.0);
            p.cv.round(x - b, ty - b, side + 2 * b, side + 2 * b, p.px(13.0).min(side / 3), SEA);
        }
        let fill = if t.hidden {
            0xE4E2D8
        } else if p.hovered(kind) {
            0xE6F0EA
        } else {
            CREAM
        };
        p.card(x, ty, side, side, if small { 6.0 } else { 11.0 }, fill, None);
        if side == s {
            p.task_icon(x + s / 2, ty + p.px(23.0), 30.0, t, v);
            tile_label(p, x, ty, &t.title);
        } else {
            let sz = (side as f32 / p.u - 8.0).min(30.0);
            p.task_icon(x + side / 2, ty + side / 2, sz, t, v);
        }
        p.hit(x, ty, side, side, kind);
        x += side + g;
    }
}

// ------------------------------------------------------------
// Bandeira: a white band crossed by the blue stripe of the flag
// ------------------------------------------------------------

const FLAG: u32 = 0x29A7E2;
const FLAG_INK: u32 = 0x0F3248;

fn bandeira(p: &mut Painter, v: &View) {
    let w = p.cv.w as i32;
    let bar = p.px(size::BANDEIRA_H);
    p.cv.rect(0, 0, w, bar, 0xFFFFFF);
    p.cv.fade(0, bar, w, p.cv.h as i32 - bar, FLAG_INK, 50, 0);
    let cy = bar / 2;
    if p.narrow() {
        bandeira_narrow(p, v, bar);
        return;
    }

    // right cluster, from the edge inwards
    let mut x = w - p.px(8.0) - p.px(30.0);
    p.screen_glyph(x + p.px(15.0), cy, 18.0, if v.showing { FLAG } else { 0x1E6792 });
    p.hit(x, 0, p.px(38.0), bar, HitKind::ShowDesktop);
    x -= p.px(9.0);
    let date = format!("{} · {}", v.user, v.now.short());
    p.text(x, cy - p.px(8.0), &v.now.hm, ts(15.0, FLAG_INK).bold(), Align::Right);
    p.text(x, cy + p.px(9.0), &date, ts(10.0, FLAG_INK), Align::Right);
    x -= p.width(&v.now.hm, ts(15.0, 0)).max(p.width(&date, ts(10.0, 0))) + p.px(10.0);
    let sep = |p: &mut Painter, x: i32| p.cv.rect(x, cy - p.px(11.0), 1, p.px(22.0), 0xB5D8EE);
    sep(p, x);
    x -= p.px(6.0);
    let d = p.px(22.0);
    for i in (0..desks(v)).rev() {
        x -= d + p.px(2.0);
        let on = i == v.cur_desk;
        if on {
            p.disc(x + d / 2, cy, 11.0, FLAG, 255);
        }
        let c = if on { 0xFFFFFF } else { FLAG_INK };
        p.text(x + d / 2, cy, &(i + 1).to_string(), ts(11.0, c), Align::Center);
        p.hit(x, 0, d + p.px(2.0), bar, HitKind::Desktop(i));
    }
    x -= p.px(8.0);
    sep(p, x);
    x -= p.px(6.0);
    let bw = p.px(30.0);
    // the pins: as many as leave room for the tabs
    let room = ((x - p.px(330.0)) / bw).max(2) as usize;
    let shown = v.pins.len().min(room);
    for i in (0..shown).rev() {
        x -= bw;
        let kind = HitKind::Pinned(i);
        if p.hovered(kind) {
            p.cv.round(x, p.px(7.0), bw, bar - p.px(14.0), p.px(6.0), 0xCAE4F3);
        }
        p.pin_icon(x + bw / 2, cy, 22.0, &v.pins[i]);
        p.hit(x, 0, bw, bar, kind);
    }

    // the stripe, just before the cluster
    let right = x - p.px(10.0);
    let (slant, thick) = (p.px(70.0) as f32, p.px(70.0) as f32);
    let left = right as f32 - slant - thick;
    p.cv.poly(
        &[
            (left, 0.0),
            (left + thick, 0.0),
            (left + thick + slant, bar as f32),
            (left + slant, bar as f32),
        ],
        FLAG,
        255,
    );

    // logo and window tabs
    p.logo(p.px(30.0), cy, 28.0, None);
    p.hit(0, 0, p.px(56.0), bar, HitKind::Menu);
    let mut x = p.px(62.0);
    let end = left as i32 - p.px(6.0);
    let n = v.tasks.len() as i32;
    if n == 0 || end - x < p.px(40.0) {
        return;
    }
    let mut tw = ((end - x) / n - p.px(2.0)).min(p.px(150.0));
    // too many for names: icons only
    let icons = tw < p.px(82.0);
    if icons {
        tw = ((end - x) / n - p.px(2.0)).min(p.px(36.0)).max(p.px(20.0));
    }
    for t in v.tasks {
        if x + tw > end {
            break;
        }
        let kind = HitKind::Window(t.id);
        let act = t.id == v.active && !t.hidden;
        if p.hovered(kind) {
            p.cv.rect(x, p.px(5.0), tw, bar - p.px(10.0), 0xE4F2FA);
        }
        let ix = if icons { x + tw / 2 } else { x + p.px(20.0) };
        p.task_icon(ix, cy, 20.0f32.min(tw as f32 / p.u - 2.0), t, v);
        if !icons {
            let mut st = ts(12.0, if t.hidden { 0x7C93A3 } else { FLAG_INK });
            st.bold = act;
            let label = p.fit(&t.title, st, tw - p.px(38.0));
            p.text(x + p.px(34.0), cy, &label, st, Align::Left);
        }
        if act {
            p.cv.rect(x, bar - p.px(9.0), tw, p.px(3.0).max(2), FLAG);
        }
        p.hit(x, 0, tw, bar, kind);
        x += tw + p.px(2.0);
    }
}

/// Upright: windows as icons, the stripe between them and the pins.
fn bandeira_narrow(p: &mut Painter, v: &View, bar: i32) {
    let w = p.cv.w as i32;
    let cy = bar / 2;
    p.logo(p.px(20.0), cy, 24.0, None);
    p.hit(0, 0, p.px(40.0), bar, HitKind::Menu);
    let mut x = w - p.px(30.0);
    p.screen_glyph(x + p.px(14.0), cy, 16.0, if v.showing { FLAG } else { 0x1E6792 });
    p.hit(x, 0, p.px(30.0), bar, HitKind::ShowDesktop);
    let clock = ts(14.0, FLAG_INK).bold();
    p.text(x - p.px(3.0), cy, &v.now.hm, clock, Align::Right);
    x -= p.width(&v.now.hm, clock) + p.px(22.0);
    p.next_desk(x, cy, p.px(32.0), bar, v, FLAG);
    let (lo, hi) = (p.px(40.0), x - p.px(17.0));
    let stripe = p.px(22.0);
    let count = (v.pins.len() + v.tasks.len()).max(1) as i32;
    let slot = ((hi - lo - stripe) / count).min(p.px(34.0)).max(p.px(16.0));
    let sz = 22.0f32.min(slot as f32 / p.u - 3.0);
    let mut x = lo;
    for t in v.tasks {
        if x + slot > hi {
            return;
        }
        p.task_icon(x + slot / 2, cy, sz, t, v);
        if t.id == v.active && !t.hidden {
            p.cv.rect(x + 2, bar - p.px(9.0), slot - 4, p.px(3.0).max(2), FLAG);
        }
        p.hit(x, 0, slot, bar, HitKind::Window(t.id));
        x += slot;
    }
    let s = stripe as f32;
    let l = x as f32;
    p.cv.poly(
        &[(l, 0.0), (l + s * 0.45, 0.0), (l + s, bar as f32), (l + s * 0.55, bar as f32)],
        FLAG,
        255,
    );
    x += stripe;
    for (i, pin) in v.pins.iter().enumerate() {
        if x + slot > hi + 1 {
            break;
        }
        p.pin_icon(x + slot / 2, cy, sz, pin);
        p.hit(x, 0, slot, bar, HitKind::Pinned(i));
        x += slot;
    }
}

// ------------------------------------------------------------
// Meigas: floating capsules, fireflies and a moon
// ------------------------------------------------------------

const NIGHT: u32 = 0x1D1628;
const DUSK: u32 = 0x4B3A66;
const MOON: u32 = 0xF3ECFC;
const MIST: u32 = 0xA597BB;

fn meigas_top(p: &mut Painter, v: &View) {
    let w = p.cv.w as i32;
    let cw = p.px(540.0).min(w - p.px(16.0));
    let cx0 = (w - cw) / 2;
    let (cy0, ch) = (p.px(8.0), p.px(44.0));
    p.glass(cx0, cy0, cw, ch, 24.0, NIGHT, 235, DUSK);
    let cy = cy0 + ch / 2;

    // the clock in the middle, with a glow
    let narrow = p.narrow();
    let kw = p.px(if narrow { 92.0 } else { 140.0 });
    let kx = (w - kw) / 2;
    for i in (1..=6).rev() {
        let g = p.px(i as f32 * 1.6);
        p.glass(kx - g, p.px(2.0) - g.min(p.px(2.0)), kw + 2 * g, p.px(56.0) + 2 * g.min(p.px(2.0)), 32.0, 0x72B7FC, 12, 0x2A2038);
    }
    p.glass(kx, p.px(2.0), kw, p.px(56.0), 30.0, 0x130C1C, 255, 0x72B7FC);
    let ky = p.px(30.0);
    let date = format!("{} {} {}", v.now.wday, v.now.mday, v.now.mon);
    if narrow {
        p.text(w / 2, ky - p.px(8.0), &v.now.hm, ts(19.0, MOON).bold(), Align::Center);
        p.text(w / 2, ky + p.px(11.0), &date, ts(11.0, MIST), Align::Center);
    } else {
        let mx = kx + p.px(32.0);
        p.disc(mx, ky, 9.0, MOON, 255);
        p.disc(mx + p.px(5.0), ky - p.px(3.0), 7.5, 0x130C1C, 255);
        p.text(mx + p.px(18.0), ky - p.px(8.0), &v.now.hm, ts(19.0, MOON).bold(), Align::Left);
        p.text(mx + p.px(18.0), ky + p.px(11.0), &date, ts(11.0, MIST), Align::Left);
    }

    // menu and pins: half on each side of the clock
    let room = (cw - kw) / 2 - p.px(if narrow { 8.0 } else { 16.0 });
    let left_pins = v.pins.len().div_ceil(2);
    let bw = (room / (left_pins as i32 + 1)).min(p.px(44.0)).max(p.px(26.0));
    let side = (room / bw).max(1) as usize;
    let left_pins = left_pins.min(side - 1);
    let sz = 26.0f32.min(bw as f32 / p.u - 4.0);
    let slot = |p: &mut Painter, x: i32, kind: HitKind| {
        if p.hovered(kind) {
            p.disc(x + bw / 2, cy, 17.0, 0x2A2038, 255);
        }
        p.hit(x, cy0, bw, ch, kind);
    };
    let mut x = cx0 + p.px(if narrow { 4.0 } else { 10.0 });
    slot(p, x, HitKind::Menu);
    p.logo(x + bw / 2, cy, sz.min(24.0), None);
    x += bw;
    for i in 0..left_pins {
        slot(p, x, HitKind::Pinned(i));
        p.pin_icon(x + bw / 2, cy, sz, &v.pins[i]);
        x += bw;
    }
    let mut x = cx0 + cw - p.px(if narrow { 4.0 } else { 10.0 });
    if !narrow {
        x -= bw;
        let user = p.fit(v.user, ts(12.0, 0), bw + p.px(10.0));
        p.text(x + bw / 2, cy, &user, ts(12.0, MIST), Align::Center);
    }
    let right = (v.pins.len() - left_pins).min(side);
    for i in (left_pins..left_pins + right).rev() {
        x -= bw;
        slot(p, x, HitKind::Pinned(i));
        p.pin_icon(x + bw / 2, cy, sz, &v.pins[i]);
    }
}

fn meigas_bottom(p: &mut Painter, v: &View) {
    let (w, h) = (p.cv.w as i32, p.cv.h as i32);
    let narrow = p.narrow();
    let n = if narrow { 1 } else { desks(v) as i32 };
    let (desk_w, moon_w, pad) = (p.px(if narrow { 34.0 } else { 42.0 }), p.px(38.0), p.px(if narrow { 6.0 } else { 10.0 }));
    let fixed = 2 * pad + desk_w + p.px(17.0) + n * moon_w;
    let count = v.tasks.len() as i32;
    let free = w - p.px(16.0) - fixed;
    let max_task = if count > 0 { (free / count).min(p.px(170.0)).max(p.px(20.0)) } else { 0 };
    // too many for names: icons
    let icons = count > 0 && max_task < p.px(74.0);
    let st = ts(13.0, MOON);
    let widths: Vec<i32> = v
        .tasks
        .iter()
        .map(|t| {
            if icons {
                max_task.min(p.px(42.0))
            } else {
                (p.width(&t.title, st) + p.px(46.0)).min(max_task)
            }
        })
        .collect();
    let mut total = fixed;
    let mut shown = 0;
    for bw in &widths {
        if total + bw > w - p.px(16.0) {
            break;
        }
        total += bw;
        shown += 1;
    }
    let (y0, ch) = (h - p.px(56.0), p.px(48.0));
    let mut x = (w - total) / 2;
    p.glass(x, y0, total, ch, 26.0, NIGHT, 235, DUSK);
    let cy = y0 + ch / 2;
    x += pad;

    p.screen_glyph(x + desk_w / 2, cy, 18.0, if v.showing { MOON } else { MIST });
    p.hit(x, y0, desk_w, ch, HitKind::ShowDesktop);
    x += desk_w;

    for (t, &bw) in v.tasks.iter().zip(&widths).take(shown) {
        let kind = HitKind::Window(t.id);
        let act = t.id == v.active && !t.hidden;
        if act || p.hovered(kind) {
            p.cv.round(x, cy - p.px(20.0), bw, p.px(40.0), p.px(20.0), 0x2A2038);
        }
        let (fx, fy) = if icons { (x + bw / 2, cy + p.px(15.0)) } else { (x + p.px(20.0), cy) };
        if act {
            p.disc(fx, fy, 10.0, 0xFFC864, 45);
            p.disc(fx, fy, 6.5, 0xFFC864, 90);
            p.disc(fx, fy, 3.5, 0xFFD98A, 255);
        } else {
            p.disc(fx, fy, if icons { 2.0 } else { 3.5 }, DUSK, 255);
        }
        if icons {
            let sz = 22.0f32.min(bw as f32 / p.u - 3.0);
            p.task_icon(x + bw / 2, cy - p.px(3.0), sz, t, v);
        } else {
            let label = p.fit(&t.title, st, bw - p.px(40.0));
            let ink = if t.hidden { ts(13.0, MIST) } else { st };
            p.text(x + p.px(32.0), cy, &label, ink, Align::Left);
        }
        p.hit(x, y0, bw, ch, kind);
        x += bw;
    }

    x += p.px(8.0);
    p.cv.rect(x, cy - p.px(13.0), 1, p.px(26.0), DUSK);
    x += p.px(9.0);
    if narrow {
        let c = x + moon_w / 2;
        p.disc(c, cy, 16.0, MOON, 255);
        p.next_desk(c, cy, moon_w, ch, v, 0x130C1C);
        return;
    }
    for i in 0..n as u32 {
        let c = x + moon_w / 2;
        let on = i == v.cur_desk;
        if on {
            p.disc(c, cy, 15.0, MOON, 255);
        } else {
            p.ring(c, cy, 14.0, 1.5, MIST);
        }
        let ink = if on { 0x130C1C } else { MIST };
        p.text(c, cy, &(i + 1).to_string(), ts(13.0, ink), Align::Center);
        p.hit(x, y0, moon_w, ch, HitKind::Desktop(i));
        x += moon_w;
    }
}

// ------------------------------------------------------------
// Sargadelos: the horizon, with the applications as beads on a thin line
// ------------------------------------------------------------

const COBALT: u32 = 0x1C3470;

/// One-colour line drawings on a 24x24 grid.
fn glyph(p: &mut Painter, name: &str, cx: i32, cy: i32, size: f32, c: u32) -> bool {
    let s = p.u * size / 24.0;
    let (ox, oy) = (cx as f32 - 12.0 * s, cy as f32 - 12.0 * s);
    let w = (1.7 * s).max(1.0);
    let n = name.to_lowercase();
    let lines: Vec<Vec<(f32, f32)>> = if n.contains("term") {
        vec![
            vec![(2.0, 4.0), (22.0, 4.0), (22.0, 20.0), (2.0, 20.0), (2.0, 4.0)],
            vec![(6.0, 9.0), (10.0, 12.0), (6.0, 15.0)],
            vec![(12.0, 15.0), (18.0, 15.0)],
        ]
    } else if n.contains("firefox") || n.contains("browser") || n.contains("chromium") {
        let ring = |rx: f32| -> Vec<(f32, f32)> {
            (0..=32)
                .map(|i| {
                    let a = i as f32 / 32.0 * std::f32::consts::TAU;
                    (12.0 + rx * a.cos(), 12.0 + 9.5 * a.sin())
                })
                .collect()
        };
        vec![ring(9.5), ring(4.5), vec![(2.5, 12.0), (21.5, 12.0)]]
    } else if n.contains("code") {
        vec![
            vec![(8.0, 6.0), (2.0, 12.0), (8.0, 18.0)],
            vec![(16.0, 6.0), (22.0, 12.0), (16.0, 18.0)],
            vec![(14.0, 4.0), (10.0, 20.0)],
        ]
    } else if n.contains("chat") {
        vec![
            vec![(3.0, 4.0), (21.0, 4.0), (22.0, 6.0), (22.0, 15.0), (20.0, 17.0), (11.0, 17.0), (5.0, 21.0), (5.0, 17.0), (3.0, 17.0), (2.0, 15.0), (2.0, 6.0), (3.0, 4.0)],
            vec![(7.0, 10.5), (17.0, 10.5)],
        ]
    } else if n.contains("store") {
        vec![
            vec![(4.0, 8.0), (20.0, 8.0), (19.0, 21.0), (5.0, 21.0), (4.0, 8.0)],
            vec![(8.0, 8.0), (8.0, 6.0), (9.0, 3.5), (12.0, 2.0), (15.0, 3.5), (16.0, 6.0), (16.0, 8.0)],
        ]
    } else {
        return false;
    };
    for l in lines {
        for seg in l.windows(2) {
            p.cv.line(
                ox + seg[0].0 * s,
                oy + seg[0].1 * s,
                ox + seg[1].0 * s,
                oy + seg[1].1 * s,
                w,
                c,
            );
        }
    }
    true
}

fn sargadelos(p: &mut Painter, v: &View) {
    let (w, h) = (p.cv.w as i32, p.cv.h as i32);
    let navy = 0x0A1A46;
    p.cv.fade(0, 0, w, h / 2, navy, 0, 140);
    p.cv.fade(0, h / 2, w, h - h / 2, navy, 140, 225);
    let narrow = p.narrow();
    let line = h - p.px(if narrow { 29.0 } else { 27.0 });
    let edge = p.px(if narrow { 10.0 } else { 30.0 });
    let (x0, x1) = (edge, w - edge);
    p.cv.fade(x0, line, x1 - x0, 1, 0xFFFFFF, 200, 200);

    let clock = if narrow { ts(17.0, 0xFFFFFF).gap(1.0) } else { ts(22.0, 0xFFFFFF).gap(2.0) };
    let by = line + p.px(if narrow { 15.0 } else { 14.0 });
    let logo_y = if narrow { by } else { line };
    let logo_x = p.px(if narrow { 24.0 } else { 48.0 });
    let r = if narrow { 13.0 } else { 18.0 };
    p.disc(logo_x, logo_y, r + 1.0, 0xFFFFFF, 255);
    p.disc(logo_x, logo_y, r, COBALT, 255);
    p.logo(logo_x, logo_y, r * 1.45, Some(0xFFFFFF));
    p.hit(logo_x - p.px(22.0), logo_y - p.px(r + 2.0), p.px(44.0), p.px(2.0 * r + 4.0), HitKind::Menu);

    // clock above the line (below it when narrow), pager and show desktop below
    let mut x;
    if narrow {
        p.text(x1, by, &v.now.hm, clock, Align::Right);
        x = x1 - p.width(&v.now.hm, clock) - p.px(36.0);
    } else {
        p.text(x1, line - p.px(19.0), &v.now.hm, clock, Align::Right);
        x = x1 - p.px(26.0);
    }
    let mut label_end = x;
    p.screen_glyph(x + p.px(13.0), by, 15.0, if v.showing { 0xFFFFFF } else { 0xC3CEEC });
    p.hit(x, line, p.px(28.0), h - line, HitKind::ShowDesktop);
    if narrow {
        p.next_desk(x - p.px(30.0), by, p.px(40.0), h - line, v, 0xFFFFFF);
    } else {
        for i in (0..desks(v)).rev() {
            x -= p.px(24.0);
            let roman = ["I", "II", "III", "IV", "V", "VI", "VII", "VIII"][i as usize];
            let st = ts(12.0, if i == v.cur_desk { 0xFFFFFF } else { 0x8FA3D0 });
            p.text(x + p.px(12.0), by, roman, st, Align::Center);
            p.hit(x, line, p.px(24.0), h - line, HitKind::Desktop(i));
        }
        label_end = x - p.px(8.0);
    }

    let list = entries(v);
    if list.is_empty() {
        return;
    }
    let lo = if narrow { x0 } else { p.px(90.0) };
    let hi = if narrow { x1 } else { x1 - p.width(&v.now.hm, clock) - p.px(20.0) };
    let slot = ((hi - lo) / list.len() as i32).min(p.px(84.0)).max(p.px(20.0));
    let total = (slot * list.len() as i32).min(hi - lo);
    let mut x = ((w - total) / 2).min(hi - total).max(lo);
    for e in &list {
        if x + slot > hi + 1 {
            break;
        }
        let kind = e.kind();
        let c = x + slot / 2;
        let act = e.active(v.active);
        let gy = line - p.px(22.0);
        if p.hovered(kind) {
            p.disc(c, gy, 18.0, 0xFFFFFF, 45);
        }
        let name = match e {
            Entry::Pin(_, pin, _) => format!("{} {}", pin.name, pin.path.rsplit('/').next().unwrap_or("")),
            Entry::Win(t) => t.class.join(" "),
        };
        let sz = 24.0f32.min(slot as f32 / p.u - 2.0);
        if !glyph(p, &name, c, gy, sz, 0xFFFFFF) {
            e.icon(p, v, c, gy, sz);
        }
        let r = if act { 6.5 } else { 4.5 };
        p.disc(c, line, r, 0xFFFFFF, 255);
        if !e.running() {
            p.disc(c, line, r - 1.2, COBALT, 255);
        }
        if act && !narrow {
            let st = ts(11.0, 0xFFFFFF).gap(2.0);
            let mut label: String = e.label().to_string();
            while p.width(&label, st) > p.px(110.0) && label.chars().count() > 2 {
                label.pop();
                label.pop();
                label.push('…');
            }
            let lw = p.width(&label, st);
            p.text(c.min(label_end - lw / 2), by + p.px(1.0), &label, st, Align::Center);
        }
        p.hit(x, 0, slot, h, kind);
        x += slot;
    }
}
