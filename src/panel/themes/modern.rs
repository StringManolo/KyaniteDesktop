//! The second family of themes. Instead of one function per theme, each one is
//! a row of `LOOKS`: which top bar, bottom bar and side bar it has, and their
//! colours. Accent and menu colours come from the Store skin of the same name.

use super::super::bars::{HitKind, Key};
use super::{desks, entries, ts, Align, Painter, View};
use crate::looks::{Bottom, Look, Side, Top};
use crate::store::skin::Skin;

pub(super) fn paint(l: &Look, key: Key, p: &mut Painter, v: &View) {
    let s = Skin::by_name(l.id);
    match key {
        Key::Top => top(l, &s, p, v),
        Key::Bottom => bottom(l, &s, p, v),
        _ => side(l, &s, p, v),
    }
}

/// The menu button: the K, on a shield for the knights.
fn start(l: &Look, s: &Skin, p: &mut Painter, cx: i32, cy: i32, size: f32) {
    let h = p.px(size);
    if l.id == "caballeros" {
        p.cv.round(cx - h / 2, cy - h / 2, h, h, h / 4, 0x8C8C8E);
        p.cv.round(cx - h / 2 + 2, cy - h / 2 + 2, h - 4, h - 4, h / 4, 0x101012);
        p.logo(cx, cy, size * 0.62, Some(0xD6D6D6));
        p.cv.rect(cx - h / 4, cy + h / 2 - p.px(5.0), h / 2, p.px(2.0).max(1), s.accent);
    } else {
        let paint = if l.id == "mago" { Some(s.accent) } else { None };
        p.logo(cx, cy, size * 0.85, paint);
    }
    p.hit(cx - h / 2 - p.px(4.0), cy - h / 2 - p.px(4.0), h + p.px(8.0), h + p.px(8.0), HitKind::Menu);
}

/// Numbered desktops (or dots) starting at `x`; returns the width used.
fn pager(l: &Look, s: &Skin, p: &mut Painter, v: &View, x: i32, cy: i32, numbers: bool) -> i32 {
    let step = p.px(if numbers { 26.0 } else { 17.0 });
    for i in 0..desks(v) {
        let bx = x + i as i32 * step;
        let on = i == v.cur_desk;
        if numbers {
            if on {
                p.cv.round(bx + 1, cy - p.px(12.0), step - 2, p.px(24.0), p.px(3.0), s.accent);
            }
            let c = if on { s.on_accent } else { l.fg };
            p.text(bx + step / 2, cy, &(i + 1).to_string(), ts(12.0, c), Align::Center);
        } else {
            p.disc(bx + step / 2, cy, if on { 5.0 } else { 3.5 }, if on { s.accent } else { s.dim }, 255);
        }
        p.hit(bx, cy - p.px(14.0), step, p.px(28.0), HitKind::Desktop(i));
    }
    desks(v) as i32 * step
}

fn show_desktop(l: &Look, s: &Skin, p: &mut Painter, v: &View, cx: i32, cy: i32) {
    let c = if v.showing { s.accent } else { l.fg };
    p.screen_glyph(cx, cy, 15.0, c);
    p.hit(cx - p.px(14.0), cy - p.px(14.0), p.px(28.0), p.px(28.0), HitKind::ShowDesktop);
}

fn pill(l: &Look, s: &Skin, p: &mut Painter, x: i32, y: i32, w: i32, h: i32, r: f32) {
    p.glass(x, y, w, h, r, l.bar, l.alpha, s.field);
}

/// Pins and windows in a row of `slot` wide cells, with a mark under the running ones.
#[allow(clippy::too_many_arguments)]
fn row(l: &Look, s: &Skin, p: &mut Painter, v: &View, x: i32, y: i32, slot: i32, h: i32, icon: f32, names: bool) {
    let mut x = x;
    for e in &entries(v) {
        if x + slot > p.cv.w as i32 {
            break;
        }
        let kind = e.kind();
        let act = e.active(v.active);
        if act || p.hovered(kind) {
            p.cv.round(x + 1, y + 2, slot - 2, h - 4, p.px(8.0), s.field);
        }
        let cy = if names { y + h / 2 - p.px(7.0) } else { y + h / 2 };
        e.icon(p, v, x + slot / 2, cy, icon);
        if names {
            let t = ts(9.0, if act { s.accent } else { l.fg });
            let name = p.fit(e.label(), t, slot - p.px(6.0));
            p.text(x + slot / 2, y + h - p.px(9.0), &name, t, Align::Center);
        }
        if e.running() {
            let w = p.px(if act { 18.0 } else { 5.0 }).min(slot);
            p.cv.rect(x + (slot - w) / 2, y + h - p.px(3.0), w, p.px(2.0).max(2), s.accent);
        }
        p.hit(x, y, slot, h, kind);
        x += slot;
    }
}

/// The width of one cell when `n` of them share `room`.
fn slot(p: &Painter, n: usize, room: i32, max: f32) -> i32 {
    (room / n.max(1) as i32).min(p.px(max)).max(p.px(22.0))
}

fn top(l: &Look, s: &Skin, p: &mut Painter, v: &View) {
    let (w, h) = (p.cv.w as i32, p.cv.h as i32);
    let cy = if l.top == Top::Stars { p.px(20.0) } else { h / 2 };
    let date = format!("{} {} {}, {}", v.now.wday, v.now.mon, v.now.mday, v.now.hm);
    match l.top {
        Top::Panel | Top::Menu | Top::Activities => {
            for y in 0..h {
                for x in 0..w {
                    p.cv.blend(x, y, l.bar, l.alpha);
                }
            }
            p.cv.rect(0, h - 1, w, 1, 0x101010);
        }
        // dark text needs a pale band over a photograph
        Top::Status if l.id == "brote" => {
            for y in 0..h {
                for x in 0..w {
                    p.cv.blend(x, y, l.bar, 185);
                }
            }
        }
        _ => {}
    }
    // text that floats on the wallpaper gets a shadow
    let label = |p: &mut Painter, x: i32, s_: &str, size: f32, align: Align| {
        if matches!(l.top, Top::Status | Top::Stars) && l.id != "brote" {
            p.text(x + 1, cy + 1, s_, ts(size, 0x000000).bold(), align);
        }
        p.text(x, cy, s_, ts(size, l.fg).bold(), align);
    };

    // left side: menu, then what the style adds
    let mut x = p.px(8.0);
    if l.top == Top::Pills {
        pill(l, s, p, p.px(6.0), p.px(6.0), p.px(34.0), h - p.px(12.0), 16.0);
        x = p.px(10.0);
    }
    if l.top == Top::Activities {
        label(p, p.px(12.0), "Activities", 13.0, Align::Left);
        p.hit(0, 0, p.px(92.0), h, HitKind::Menu);
        x = p.px(100.0);
    } else {
        start(l, s, p, x + p.px(13.0), cy, 26.0);
        x += p.px(36.0);
    }
    if l.top == Top::Panel {
        if l.id == "caballeros" {
            if let Some(lance) = crate::logo::lance(h as usize - 2) {
                lance.blit(p.cv, x, 1);
                x += lance.w as i32 + p.px(8.0);
            }
        }
        for (i, pin) in v.pins.iter().enumerate().take(if p.narrow() { 3 } else { 6 }) {
            p.pin_icon(x + p.px(13.0), cy, 26.0, pin);
            p.hit(x, 0, p.px(30.0), h, HitKind::App(i));
            x += p.px(34.0);
        }
    }
    if l.top == Top::Menu && !p.narrow() {
        let title = v.tasks.iter().find(|t| t.id == v.active).map_or("Kyanite", |t| t.title.as_str());
        let t = ts(13.0, l.fg).bold();
        let title = p.fit(title, t, w / 3);
        p.text(x, cy, &title, t, Align::Left);
    }

    // right side: clock, then desktops when there is no window list below
    let mut right = w - p.px(12.0);
    let text = if p.narrow() {
        v.now.hm.clone()
    } else if l.top == Top::Panel {
        format!("{}   {}", v.user, date)
    } else {
        date
    };
    let tw = p.width(&text, ts(13.0, 0).bold());
    if l.top == Top::Pills {
        pill(l, s, p, right - tw - p.px(14.0), p.px(6.0), tw + p.px(22.0), h - p.px(12.0), 16.0);
        right -= p.px(3.0);
    }
    label(p, right, &text, 13.0, Align::Right);
    right -= tw + p.px(24.0);
    if l.bottom != Bottom::Tasks {
        show_desktop(l, s, p, v, right - p.px(10.0), cy);
        right -= p.px(28.0);
        let pw = desks(v) as i32 * p.px(17.0);
        if right - pw > x {
            if l.top == Top::Pills {
                pill(l, s, p, right - pw - p.px(6.0), p.px(10.0), pw + p.px(12.0), h - p.px(20.0), 14.0);
            }
            pager(l, s, p, v, right - pw, cy, false);
            right -= pw + p.px(12.0);
        }
    }

    // middle: open windows as pills, or the constellation of apps
    if l.top == Top::Pills {
        x += p.px(12.0);
        let n = v.tasks.len() as i32;
        if n > 0 {
            let cell = ((right - x) / n).min(p.px(130.0));
            for t in v.tasks {
                if cell < p.px(30.0) || x + cell > right {
                    break;
                }
                let on = t.id == v.active && !t.hidden;
                pill(l, s, p, x, p.px(8.0), cell - p.px(6.0), h - p.px(16.0), 14.0);
                p.disc(x + p.px(12.0), cy, 4.0, if on { s.accent } else { s.dim }, 255);
                let st = ts(11.0, l.fg);
                let name = p.fit(&t.title, st, cell - p.px(30.0));
                p.text(x + p.px(20.0), cy, &name, st, Align::Left);
                p.hit(x, 0, cell, h, HitKind::Window(t.id));
                x += cell;
            }
        }
    }
    if l.top == Top::Stars {
        // fixed places; the bright line joins the active app with its neighbour
        let list = entries(v);
        if list.is_empty() {
            return;
        }
        let cell = slot(p, list.len(), w - p.px(120.0), 78.0);
        let x0 = (w - cell * list.len() as i32) / 2;
        let at = |p: &Painter, i: usize| (x0 + i as i32 * cell + cell / 2, p.px([58.0, 34.0, 62.0, 40.0][i % 4]));
        for i in 1..list.len() {
            let (a, b) = (at(p, i - 1), at(p, i));
            let lit = list[i].active(v.active) || list[i - 1].active(v.active);
            let c = if lit { s.accent } else { s.dim };
            p.cv.line(a.0 as f32, a.1 as f32, b.0 as f32, b.1 as f32, if lit { 2.0 } else { 1.0 }, c);
        }
        for (i, e) in list.iter().enumerate() {
            let (cx, sy) = at(p, i);
            let act = e.active(v.active);
            if act {
                p.disc(cx, sy, 24.0, s.accent, 60);
            }
            p.disc(cx, sy, 18.0, if e.running() { s.accent } else { s.dim }, 255);
            p.disc(cx, sy, 16.0, l.bar, 255);
            e.icon(p, v, cx, sy, 22.0);
            let t = ts(9.0, l.fg);
            let name = p.fit(e.label(), t, cell - p.px(4.0));
            p.text(cx, sy + p.px(27.0), &name, t, Align::Center);
            p.hit(cx - cell / 2, sy - p.px(22.0), cell, p.px(56.0), e.kind());
        }
    }
}

fn bottom(l: &Look, s: &Skin, p: &mut Painter, v: &View) {
    let (w, h) = (p.cv.w as i32, p.cv.h as i32);
    let cy = h / 2;
    let n = entries(v).len();
    match l.bottom {
        Bottom::Tasks => {
            // light window list, like the classic two panel desktop
            let light = Look { fg: 0x3C3A36, ..*l };
            p.cv.rect(0, 0, w, h, 0xCCC8C1);
            p.cv.rect(0, 0, w, 1, 0xF2F0EC);
            show_desktop(&light, s, p, v, p.px(20.0), cy);
            let pw = desks(v) as i32 * p.px(26.0);
            pager(&light, s, p, v, w - pw - p.px(8.0), cy, true);
            let mut x = p.px(44.0);
            let room = w - pw - p.px(20.0) - x;
            let cell = slot(p, v.tasks.len(), room, 170.0);
            for t in v.tasks {
                if x + cell > p.px(44.0) + room {
                    break;
                }
                let on = t.id == v.active && !t.hidden;
                let fill = if on { 0xAAA69E } else if p.hovered(HitKind::Window(t.id)) { 0xDDDAD4 } else { 0xC0BCB4 };
                p.cv.round(x, p.px(5.0), cell - p.px(4.0), h - p.px(9.0), p.px(3.0), fill);
                let st = ts(12.0, light.fg);
                let name = p.fit(&t.title, st, cell - p.px(18.0));
                p.text(x + p.px(8.0), cy, &name, st, Align::Left);
                p.hit(x, 0, cell, h, HitKind::Window(t.id));
                x += cell;
            }
        }
        Bottom::Taskbar | Bottom::Centered => {
            for y in 0..h {
                for x in 0..w {
                    p.cv.blend(x, y, l.bar, l.alpha);
                }
            }
            p.cv.rect(0, 0, w, 1, s.field);
            let pw = desks(v) as i32 * p.px(17.0);
            let right = if p.narrow() { pw + p.px(100.0) } else { pw + p.px(200.0) };
            let cell = slot(p, n + 1, w - right - p.px(50.0), 48.0);
            let mut x = p.px(4.0);
            if l.bottom == Bottom::Centered {
                x = ((w - cell * (n as i32 + 1)) / 2).min(w - right - cell * (n as i32 + 1)).max(x);
            }
            if l.id == "lagoa" {
                p.cv.round(x - p.px(14.0), 1, p.px(92.0), h - 2, p.px(14.0), 0x3C8C34);
                p.logo(x + p.px(12.0), cy, 20.0, Some(0xFFFFFF));
                p.text(x + p.px(28.0), cy, "start", ts(16.0, 0xFFFFFF).bold(), Align::Left);
                p.hit(0, 0, x + p.px(78.0), h, HitKind::Menu);
                x += p.px(84.0);
            } else {
                start(l, s, p, x + cell / 2, cy, 30.0);
                x += cell;
            }
            row(l, s, p, v, x, 0, cell, h, 28.0, false);
            let t = ts(13.0, l.fg);
            p.text(w - p.px(10.0), cy, &v.now.hm, t, Align::Right);
            let edge = w - p.px(20.0) - p.width(&v.now.hm, t);
            show_desktop(l, s, p, v, edge - p.px(12.0), cy);
            pager(l, s, p, v, edge - p.px(32.0) - pw, cy, false);
        }
        Bottom::Dock | Bottom::BigDock => {
            let big = l.bottom == Bottom::BigDock;
            let cell = slot(p, n + big as usize, w - p.px(30.0), 58.0);
            let dw = cell * (n as i32 + big as i32) + p.px(16.0);
            let x = (w - dw) / 2;
            pill(l, s, p, x, p.px(8.0), dw, h - p.px(16.0), 22.0);
            if big {
                // the menu sits in the middle of the dock, under the thumb
                let half = n as i32 / 2;
                let mx = x + p.px(8.0) + half * cell;
                p.disc(mx + cell / 2, cy, 28.0, s.accent, 255);
                p.logo(mx + cell / 2, cy, 28.0, Some(s.on_accent));
                p.hit(mx, 0, cell, h, HitKind::Menu);
                let list = entries(v);
                for (i, e) in list.iter().enumerate() {
                    let ex = x + p.px(8.0) + (i as i32 + (i as i32 >= half) as i32) * cell;
                    e.icon(p, v, ex + cell / 2, cy, 30.0);
                    if e.running() {
                        p.cv.rect(ex + cell / 2 - p.px(3.0), h - p.px(13.0), p.px(6.0), p.px(2.0).max(2), s.accent);
                    }
                    p.hit(ex, 0, cell, h, e.kind());
                }
            } else {
                row(l, s, p, v, x + p.px(8.0), p.px(10.0), cell, h - p.px(20.0), 36.0, false);
            }
        }
        Bottom::Ledge => {
            for y in p.px(8.0)..h {
                for x in 0..w {
                    p.cv.blend(x, y, l.bar, l.alpha);
                }
            }
            p.cv.rect(0, p.px(8.0), w, p.px(2.0).max(1), s.accent);
            let cell = slot(p, n, w - p.px(16.0), 100.0);
            row(l, s, p, v, (w - cell * n as i32) / 2, 0, cell, h, 24.0, true);
        }
        Bottom::None => {}
    }
}

fn side(l: &Look, s: &Skin, p: &mut Painter, v: &View) {
    let (w, h) = (p.cv.w as i32, p.cv.h as i32);
    let cx = w / 2;
    let list = entries(v);
    let n = list.len() as i32;
    match l.side {
        Side::LeftDock | Side::RightDock => {
            for y in 0..h {
                for x in 0..w {
                    p.cv.blend(x, y, l.bar, if l.side == Side::RightDock { 90 } else { l.alpha });
                }
            }
            let cell = slot(p, list.len(), h - p.px(16.0), 52.0);
            for (i, e) in list.iter().enumerate() {
                let y = p.px(8.0) + i as i32 * cell;
                if y + cell > h {
                    break;
                }
                let kind = e.kind();
                if e.active(v.active) || p.hovered(kind) {
                    p.cv.round(p.px(5.0), y + 2, w - p.px(10.0), cell - 4, p.px(8.0), s.field);
                }
                e.icon(p, v, cx, y + cell / 2, 34.0f32.min(cell as f32 / p.u - 6.0));
                if e.running() {
                    let mx = if l.side == Side::LeftDock { 1 } else { w - p.px(4.0) };
                    p.cv.rect(mx, y + cell / 2 - p.px(4.0), p.px(3.0).max(2), p.px(8.0), s.accent);
                }
                p.hit(0, y, w, cell, kind);
            }
        }
        Side::Rail | Side::Runes => {
            let runes = l.side == Side::Runes;
            let mut y = p.px(6.0);
            if runes {
                p.text(cx, p.px(20.0), &v.now.hm, ts(20.0, l.fg).bold(), Align::Center);
                p.text(cx, p.px(40.0), &v.now.short(), ts(10.0, s.dim), Align::Center);
                start(l, s, p, cx, p.px(70.0), 30.0);
                y = p.px(94.0);
            }
            let foot = if runes { p.px(64.0) } else { p.px(8.0) };
            let cell = slot(p, list.len(), h - y - foot, 64.0);
            if !runes {
                pill(l, s, p, p.px(5.0), y, w - p.px(10.0), (n * cell + p.px(8.0)).min(h - y), 20.0);
                y += p.px(4.0);
            }
            for e in &list {
                if y + cell > h - foot {
                    break;
                }
                let kind = e.kind();
                let act = e.active(v.active);
                let iy = y + cell / 2 - p.px(7.0);
                let r = 23.0f32.min(cell as f32 / p.u / 2.0 - 7.0);
                if runes {
                    if act {
                        p.disc(cx, iy, r + 6.0, s.accent, 70);
                    }
                    p.disc(cx, iy, r, if act { s.accent } else { s.dim }, 255);
                    p.disc(cx, iy, r - 2.0, l.bar, 245);
                } else if act {
                    p.disc(cx, iy, r, s.accent, 255);
                }
                e.icon(p, v, cx, iy, r * 1.3);
                let t = ts(9.0, if act { s.accent } else { l.fg });
                let name = p.fit(e.label(), t, w - p.px(12.0));
                p.text(cx, y + cell - p.px(9.0), &name, t, Align::Center);
                if e.running() && !act {
                    p.disc(p.px(9.0), iy, 2.5, s.accent, 255);
                }
                p.hit(0, y, w, cell, kind);
                y += cell;
            }
            if runes {
                let step = p.px(17.0);
                pager(l, s, p, v, cx - desks(v).min(4) as i32 * step / 2, h - p.px(44.0), false);
                show_desktop(l, s, p, v, cx, h - p.px(18.0));
            }
        }
        Side::None => {}
    }
}
