//! The Kyanite panel: a tiny X11 panel (top bar + taskbar/pager) in pure Rust.
//!
//! * No libxcb, GTK or cairo: x11rb's pure-Rust connection + fontdue.
//! * Event driven: it only wakes up for X events and once per minute.
//! * Works with any EWMH window manager (Openbox, ...), any $DISPLAY
//!   (unix socket or TCP), inside or outside proot.

#![allow(non_snake_case)]

use std::collections::HashSet;
use std::error::Error;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use crate::config::Config;
use crate::draw::{Canvas, Text};
use crate::theme::Theme;
use crate::xfmt::{self, Fmt};

mod menu;

const FONT: &[u8] = include_bytes!("../assets/font.ttf");
const MENUS: [&str; 3] = ["Applications", "Places", "System"];
const ALL_DESKTOPS: u32 = 0xFFFF_FFFF;

x11rb::atom_manager! {
    pub Atoms: AtomsCookie {
        UTF8_STRING,
        WM_CHANGE_STATE,
        KYANITE_PANEL,
        KYANITE_PANEL_TICK,
        _NET_CLIENT_LIST,
        _NET_CLIENT_LIST_STACKING,
        _NET_ACTIVE_WINDOW,
        _NET_CURRENT_DESKTOP,
        _NET_NUMBER_OF_DESKTOPS,
        _NET_WM_NAME,
        _NET_WM_DESKTOP,
        _NET_WM_STATE,
        _NET_WM_STATE_HIDDEN,
        _NET_WM_STATE_SKIP_TASKBAR,
        _NET_WM_STATE_SKIP_PAGER,
        _NET_WM_STATE_STICKY,
        _NET_WM_STATE_ABOVE,
        _NET_WM_WINDOW_TYPE,
        _NET_WM_WINDOW_TYPE_DOCK,
        _NET_WM_WINDOW_TYPE_DESKTOP,
        _NET_WM_WINDOW_TYPE_SPLASH,
        _NET_WM_STRUT,
        _NET_WM_STRUT_PARTIAL,
        _NET_SHOWING_DESKTOP,
        _NET_CLOSE_WINDOW,
        _NET_WM_STATE_MAXIMIZED_VERT,
        _NET_WM_STATE_MAXIMIZED_HORZ,
    }
}

// ------------------------------------------------------------
// Small X helpers
// ------------------------------------------------------------

fn prop_u32s(conn: &RustConnection, win: u32, prop: u32, ty: AtomEnum) -> Vec<u32> {
    conn.get_property(false, win, prop, ty, 0, 8192)
        .ok()
        .and_then(|c| c.reply().ok())
        .and_then(|r| r.value32().map(|i| i.collect::<Vec<u32>>()))
        .unwrap_or_default()
}

fn prop_string(conn: &RustConnection, win: u32, prop: u32, ty: u32) -> Option<String> {
    let r = conn
        .get_property(false, win, prop, ty, 0, 1024)
        .ok()?
        .reply()
        .ok()?;
    if r.value.is_empty() {
        None
    } else {
        Some(String::from_utf8_lossy(&r.value).into_owned())
    }
}

fn format_clock() -> String {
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
    format!(
        "{} {} {}, {:02}:{:02}",
        DAYS[(tm.tm_wday as usize) % 7],
        MONS[(tm.tm_mon as usize) % 12],
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min
    )
}

fn user_name() -> String {
    for k in ["USER", "LOGNAME"] {
        if let Ok(v) = std::env::var(k) {
            if !v.is_empty() {
                return v;
            }
        }
    }
    if unsafe { libc::getuid() } == 0 {
        "root".to_string()
    } else {
        "user".to_string()
    }
}

fn set_struts(
    conn: &RustConnection,
    atoms: &Atoms,
    win: u32,
    top: bool,
    size: u16,
    sw: u16,
) -> Result<(), Box<dyn Error>> {
    let s = size as u32;
    let last = (sw as u32).saturating_sub(1);
    let (strut, partial): ([u32; 4], [u32; 12]) = if top {
        ([0, 0, s, 0], [0, 0, s, 0, 0, 0, 0, 0, 0, last, 0, 0])
    } else {
        ([0, 0, 0, s], [0, 0, 0, s, 0, 0, 0, 0, 0, 0, 0, last])
    };
    conn.change_property32(
        PropMode::REPLACE,
        win,
        atoms._NET_WM_STRUT,
        AtomEnum::CARDINAL,
        &strut,
    )?;
    conn.change_property32(
        PropMode::REPLACE,
        win,
        atoms._NET_WM_STRUT_PARTIAL,
        AtomEnum::CARDINAL,
        &partial,
    )?;
    Ok(())
}

// ------------------------------------------------------------
// Bars
// ------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum HitKind {
    Menu(usize),
    Launcher(usize),
    ShowDesktop,
    Window(u32),
    Desktop(u32),
}

#[derive(Clone, Copy)]
struct Hit {
    x: i32,
    w: i32,
    kind: HitKind,
}

struct Task {
    id: u32,
    title: String,
    hidden: bool,
    maximized: bool,
}

struct Bar {
    win: u32,
    gc: u32,
    w: u16,
    h: u16,
    top: bool,
    cv: Canvas,
    hits: Vec<Hit>,
    hover: Option<HitKind>,
}

impl Bar {
    fn create(
        conn: &RustConnection,
        atoms: &Atoms,
        screen: &Screen,
        name: &str,
        y: i16,
        w: u16,
        h: u16,
        top: bool,
        or: bool,
    ) -> Result<Bar, Box<dyn Error>> {
        let win = conn.generate_id()?;
        let aux = CreateWindowAux::new()
            .background_pixel(screen.black_pixel)
            .event_mask(
                EventMask::EXPOSURE
                    | EventMask::BUTTON_PRESS
                    | EventMask::POINTER_MOTION
                    | EventMask::LEAVE_WINDOW
                    | EventMask::ENTER_WINDOW
                    | EventMask::BUTTON_RELEASE
                    | EventMask::STRUCTURE_NOTIFY,
            );
        // KYANITE_PANEL_OVERRIDE=1: unmanaged bars (diagnostics only).
        let aux = if or { aux.override_redirect(1u32) } else { aux };
        conn.create_window(
            0,
            win,
            screen.root,
            0,
            y,
            w,
            h,
            0,
            WindowClass::INPUT_OUTPUT,
            0,
            &aux,
        )?;

        conn.change_property8(
            PropMode::REPLACE,
            win,
            AtomEnum::WM_NAME,
            AtomEnum::STRING,
            name.as_bytes(),
        )?;
        conn.change_property8(
            PropMode::REPLACE,
            win,
            atoms._NET_WM_NAME,
            atoms.UTF8_STRING,
            name.as_bytes(),
        )?;
        let class = format!("{}\0Kyanite-panel\0", name);
        conn.change_property8(
            PropMode::REPLACE,
            win,
            AtomEnum::WM_CLASS,
            AtomEnum::STRING,
            class.as_bytes(),
        )?;
        conn.change_property32(
            PropMode::REPLACE,
            win,
            atoms._NET_WM_WINDOW_TYPE,
            AtomEnum::ATOM,
            &[atoms._NET_WM_WINDOW_TYPE_DOCK],
        )?;
        conn.change_property32(
            PropMode::REPLACE,
            win,
            atoms._NET_WM_STATE,
            AtomEnum::ATOM,
            &[
                atoms._NET_WM_STATE_ABOVE,
                atoms._NET_WM_STATE_STICKY,
                atoms._NET_WM_STATE_SKIP_TASKBAR,
                atoms._NET_WM_STATE_SKIP_PAGER,
            ],
        )?;
        conn.change_property32(
            PropMode::REPLACE,
            win,
            atoms._NET_WM_DESKTOP,
            AtomEnum::CARDINAL,
            &[ALL_DESKTOPS],
        )?;
        set_struts(conn, atoms, win, top, h, w)?;

        // WM_NORMAL_HINTS: the position/size are explicit (USPosition |
        // USSize | PPosition | PSize), so the window manager must not
        // "place" the bar with its own policy (that put both bars near the
        // centre of the screen on the first load).
        let mut nh = [0u32; 18];
        nh[0] = 1 | 2 | 4 | 8;
        nh[2] = y as i32 as u32;
        nh[3] = w as u32;
        nh[4] = h as u32;
        conn.change_property32(
            PropMode::REPLACE,
            win,
            AtomEnum::WM_NORMAL_HINTS,
            AtomEnum::WM_SIZE_HINTS,
            &nh,
        )?;
        // WM_HINTS: InputHint (input = false: never ask for keyboard focus)
        // and StateHint (NormalState).
        let mut wh = [0u32; 9];
        wh[0] = 1 | 2;
        wh[1] = 0;
        wh[2] = 1;
        conn.change_property32(
            PropMode::REPLACE,
            win,
            AtomEnum::WM_HINTS,
            AtomEnum::WM_HINTS,
            &wh,
        )?;

        let gc = conn.generate_id()?;
        conn.create_gc(gc, win, &CreateGCAux::new())?;
        conn.map_window(win)?;

        Ok(Bar {
            win,
            gc,
            w,
            h,
            top,
            cv: Canvas::new(w as usize, h as usize),
            hits: Vec::new(),
            hover: None,
        })
    }

    fn resize(
        &mut self,
        conn: &RustConnection,
        atoms: &Atoms,
        sw: u16,
        sh: u16,
    ) -> Result<(), Box<dyn Error>> {
        let y: i32 = if self.top {
            0
        } else {
            sh.saturating_sub(self.h) as i32
        };
        conn.configure_window(
            self.win,
            &ConfigureWindowAux::new()
                .x(0)
                .y(y)
                .width(sw as u32)
                .height(self.h as u32),
        )?;
        self.w = sw;
        self.cv = Canvas::new(sw as usize, self.h as usize);
        self.hits.clear();
        set_struts(conn, atoms, self.win, self.top, self.h, sw)?;
        Ok(())
    }

    fn hit_full(&self, x: i32) -> Option<Hit> {
        self.hits.iter().find(|h| x >= h.x && x < h.x + h.w).copied()
    }

    fn hit_at(&self, x: i32) -> Option<HitKind> {
        self.hits
            .iter()
            .find(|h| x >= h.x && x < h.x + h.w)
            .map(|h| h.kind)
    }
}

/// Short text for an event (the Debug output of x11rb events hides the fields).
fn brief(ev: &Event) -> String {
    match ev {
        Event::ButtonPress(e) | Event::ButtonRelease(e) => format!(
            "Button event={:#x} child={:#x} at ({}, {}) detail={}",
            e.event, e.child, e.event_x, e.event_y, e.detail
        ),
        Event::MotionNotify(e) => format!(
            "Motion event={:#x} child={:#x} at ({}, {})",
            e.event, e.child, e.event_x, e.event_y
        ),
        Event::EnterNotify(e) | Event::LeaveNotify(e) => format!(
            "Enter/Leave event={:#x} child={:#x} at ({}, {}) mode={:?}",
            e.event, e.child, e.event_x, e.event_y, e.mode
        ),
        Event::ReparentNotify(e) => format!(
            "ReparentNotify window={:#x} new parent={:#x} at ({}, {})",
            e.window, e.parent, e.x, e.y
        ),
        Event::MapNotify(e) => format!("MapNotify window={:#x}", e.window),
        Event::ConfigureNotify(e) => format!(
            "ConfigureNotify window={:#x} {}x{}{:+}{:+}",
            e.window, e.width, e.height, e.x, e.y
        ),
        Event::Expose(e) => format!(
            "Expose window={:#x} {}x{}{:+}{:+} count={}",
            e.window, e.width, e.height, e.x, e.y, e.count
        ),
        other => format!("{:?}", other),
    }
}

/// Send the canvas to the window.
fn present(conn: &RustConnection, bar: &Bar, fmt: Fmt) {
    xfmt::upload(conn, bar.win, bar.gc, bar.w as usize, bar.h as usize, &bar.cv.buf, fmt);
}

fn draw_button(cv: &mut Canvas, x: i32, y: i32, w: i32, h: i32, th: &Theme, active: bool, hover: bool) {
    if active {
        cv.vgrad(x, y, w, h, th.btn_active_a, th.btn_active_b);
        cv.border(x, y, w, h, th.btn_border);
    } else if hover {
        cv.vgrad(x, y, w, h, th.btn_hover_a, th.btn_hover_b);
        cv.border(x, y, w, h, th.btn_border);
    }
}

fn draw_top(bar: &mut Bar, th: &Theme, text: &mut Text, scale: f32, clock: &str, user: &str) {
    let w = bar.w as i32;
    let h = bar.h as i32;
    let pad = (6.0 * scale).round() as i32;
    let base = text.baseline(0, h);

    bar.cv.vgrad(0, 0, w, h, th.top_a, th.top_b);
    bar.cv.rect(0, h - 1, w, 1, th.top_line);
    bar.hits.clear();

    let mut x = pad;
    text.draw(&mut bar.cv, x, base, "◆", th.accent);
    x += text.measure("◆") + pad;

    for (i, label) in MENUS.iter().enumerate() {
        let iw = text.measure(label) + 2 * pad;
        let kind = HitKind::Menu(i);
        let hov = bar.hover == Some(kind);
        if hov {
            bar.cv.vgrad(x, 1, iw, h - 2, th.top_hover_a, th.top_hover_b);
        }
        let col = if hov { th.top_hover_fg } else { th.top_fg };
        text.draw(&mut bar.cv, x + pad, base, label, col);
        bar.hits.push(Hit { x, w: iw, kind });
        x += iw;
    }

    // Launcher: terminal.
    x += pad;
    {
        let label = ">_";
        let iw = text.measure(label) + 2 * pad;
        let kind = HitKind::Launcher(0);
        let hov = bar.hover == Some(kind);
        if hov {
            bar.cv.vgrad(x, 1, iw, h - 2, th.top_hover_a, th.top_hover_b);
        }
        let col = if hov { th.top_hover_fg } else { th.accent };
        text.draw(&mut bar.cv, x + pad, base, label, col);
        bar.hits.push(Hit { x, w: iw, kind });
    }

    let cw = text.measure(clock);
    text.draw(&mut bar.cv, w - pad - cw, base, clock, th.top_fg);
    let uw = text.measure(user);
    text.draw(&mut bar.cv, w - pad - cw - 2 * pad - uw, base, user, th.top_fg);
}

fn draw_bottom(
    bar: &mut Bar,
    th: &Theme,
    text: &mut Text,
    scale: f32,
    tasks: &[Task],
    active: u32,
    n_desk: u32,
    cur_desk: u32,
    showing: bool,
) {
    let w = bar.w as i32;
    let h = bar.h as i32;
    let pad = (6.0 * scale).round() as i32;
    let m = (3.0 * scale).round() as i32;
    let gap = (3.0 * scale).round() as i32;
    let bh = h - 2 * m;
    let base = text.baseline(m, bh);

    bar.cv.vgrad(0, 0, w, h, th.bot_a, th.bot_b);
    bar.cv.rect(0, 0, w, 1, th.bot_line);
    bar.hits.clear();

    // Desktop pager, right aligned.
    let n = n_desk.clamp(1, 12) as i32;
    let pager_w = n * bh + (n - 1) * gap;
    let pager_x = w - pad - pager_w;
    let mut x = pager_x;
    for i in 0..n {
        let kind = HitKind::Desktop(i as u32);
        let is_cur = i as u32 == cur_desk;
        let hov = bar.hover == Some(kind);
        draw_button(&mut bar.cv, x, m, bh, bh, th, is_cur, hov);
        let label = (i + 1).to_string();
        let tw = text.measure(&label);
        let col = if is_cur { th.bot_fg } else { th.bot_fg_dim };
        text.draw(&mut bar.cv, x + (bh - tw) / 2, base, &label, col);
        bar.hits.push(Hit { x, w: bh, kind });
        x += bh + gap;
    }

    // "Show desktop" button, left aligned.
    {
        let kind = HitKind::ShowDesktop;
        let hov = bar.hover == Some(kind);
        draw_button(&mut bar.cv, pad, m, bh, bh, th, showing, hov);
        let ic = (bh as f32 * 0.5).round() as i32;
        let ix = pad + (bh - ic) / 2;
        let iy = m + (bh - ic) / 2;
        bar.cv.border(ix, iy, ic, ic * 3 / 4 + 1, th.bot_fg_dim);
        bar.cv.rect(ix, iy, ic, (ic / 4).max(2), th.bot_fg_dim);
        bar.hits.push(Hit { x: pad, w: bh, kind });
    }

    // Window buttons.
    let x0 = pad + bh + 2 * gap;
    let x1 = pager_x - 2 * pad;
    let count = tasks.len() as i32;
    if count > 0 && x1 > x0 {
        let max_w = (190.0 * scale).round() as i32;
        let min_w = (60.0 * scale).round() as i32;
        let bw = ((x1 - x0 - gap * (count - 1)) / count).min(max_w).max(min_w);
        let mut x = x0;
        for t in tasks {
            if x + bw > x1 {
                break;
            }
            let kind = HitKind::Window(t.id);
            let is_act = t.id == active && !t.hidden;
            let hov = bar.hover == Some(kind);
            draw_button(&mut bar.cv, x, m, bw, bh, th, is_act, hov);
            let label = text.fit(&t.title, bw - 2 * pad);
            let col = if t.hidden { th.bot_fg_dim } else { th.bot_fg };
            text.draw(&mut bar.cv, x + pad, base, &label, col);
            bar.hits.push(Hit { x, w: bw, kind });
            x += bw + gap;
        }
    }
}

// ------------------------------------------------------------
// Panel state
// ------------------------------------------------------------

struct Panel {
    conn: Arc<RustConnection>,
    atoms: Atoms,
    root: u32,
    fmt: Fmt,
    theme: Theme,
    text: Text,
    scale: f32,
    sw: u16,
    sh: u16,
    top: Option<Bar>,
    bottom: Option<Bar>,
    tasks: Vec<Task>,
    watched: HashSet<u32>,
    active: u32,
    cur_desk: u32,
    n_desk: u32,
    clock: String,
    user: String,
    dirty_top: bool,
    dirty_bottom: bool,
    dirty_geom: bool,
    cfg: Config,
    bar_h: u16,
    menus: Vec<crate::popup::Popup>,
    catcher: u32,
    unmanaged: bool,
    esc: u8,
    showing: bool,
    debug: bool,
    fixes: u32,
    ev_total: u64,
    prop_total: u64,
    ev_logged: u32,
    motion_logged: u32,
    ptr_logged: u32,
    last_ptr: Option<(i16, i16, u32, KeyButMask)>,
    started: std::time::Instant,
    dump_at: Vec<u64>,
}

impl Panel {
    fn send_root_msg(&self, window: u32, type_: u32, data: [u32; 5]) {
        let ev = ClientMessageEvent::new(32, window, type_, data);
        let _ = self.conn.send_event(
            false,
            self.root,
            EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
            ev,
        );
        let _ = self.conn.flush();
    }

    fn refresh_active(&mut self) {
        self.active = prop_u32s(
            &self.conn,
            self.root,
            self.atoms._NET_ACTIVE_WINDOW,
            AtomEnum::WINDOW,
        )
        .first()
        .copied()
        .unwrap_or(0);
    }

    fn refresh_desktops(&mut self) {
        self.n_desk = prop_u32s(
            &self.conn,
            self.root,
            self.atoms._NET_NUMBER_OF_DESKTOPS,
            AtomEnum::CARDINAL,
        )
        .first()
        .copied()
        .unwrap_or(1);
        self.cur_desk = prop_u32s(
            &self.conn,
            self.root,
            self.atoms._NET_CURRENT_DESKTOP,
            AtomEnum::CARDINAL,
        )
        .first()
        .copied()
        .unwrap_or(0);
        self.showing = prop_u32s(
            &self.conn,
            self.root,
            self.atoms._NET_SHOWING_DESKTOP,
            AtomEnum::CARDINAL,
        )
        .first()
        .copied()
        .unwrap_or(0)
            != 0;
    }

    fn refresh_tasks(&mut self) {
        let ids = prop_u32s(
            &self.conn,
            self.root,
            self.atoms._NET_CLIENT_LIST,
            AtomEnum::WINDOW,
        );
        let mut out = Vec::new();
        for &id in &ids {
            if self.watched.insert(id) {
                let _ = self.conn.change_window_attributes(
                    id,
                    &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE),
                );
            }
            let types = prop_u32s(
                &self.conn,
                id,
                self.atoms._NET_WM_WINDOW_TYPE,
                AtomEnum::ATOM,
            );
            if types.iter().any(|t| {
                *t == self.atoms._NET_WM_WINDOW_TYPE_DOCK
                    || *t == self.atoms._NET_WM_WINDOW_TYPE_DESKTOP
                    || *t == self.atoms._NET_WM_WINDOW_TYPE_SPLASH
            }) {
                continue;
            }
            let states = prop_u32s(&self.conn, id, self.atoms._NET_WM_STATE, AtomEnum::ATOM);
            if states.contains(&self.atoms._NET_WM_STATE_SKIP_TASKBAR) {
                continue;
            }
            let desk = prop_u32s(&self.conn, id, self.atoms._NET_WM_DESKTOP, AtomEnum::CARDINAL)
                .first()
                .copied()
                .unwrap_or(ALL_DESKTOPS);
            if desk != ALL_DESKTOPS && desk != self.cur_desk {
                continue;
            }
            let title = prop_string(
                &self.conn,
                id,
                self.atoms._NET_WM_NAME,
                self.atoms.UTF8_STRING,
            )
            .or_else(|| prop_string(&self.conn, id, AtomEnum::WM_NAME.into(), 0))
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| "(untitled)".to_string());
            out.push(Task {
                id,
                title,
                hidden: states.contains(&self.atoms._NET_WM_STATE_HIDDEN),
                maximized: states.contains(&self.atoms._NET_WM_STATE_MAXIMIZED_VERT)
                    && states.contains(&self.atoms._NET_WM_STATE_MAXIMIZED_HORZ),
            });
        }
        self.watched.retain(|w| ids.contains(w));
        self.tasks = out;
    }

    fn on_property(&mut self, win: u32, atom: u32) {
        let a_list = self.atoms._NET_CLIENT_LIST;
        let a_active = self.atoms._NET_ACTIVE_WINDOW;
        let a_cur = self.atoms._NET_CURRENT_DESKTOP;
        let a_num = self.atoms._NET_NUMBER_OF_DESKTOPS;
        let a_name = self.atoms._NET_WM_NAME;
        let a_state = self.atoms._NET_WM_STATE;
        let a_desk = self.atoms._NET_WM_DESKTOP;
        let a_type = self.atoms._NET_WM_WINDOW_TYPE;
        let a_wmname: u32 = AtomEnum::WM_NAME.into();
        let a_show = self.atoms._NET_SHOWING_DESKTOP;

        if win == self.root {
            // Unmanaged bars are not part of the window manager's stacking:
            // put them back on top whenever the stacking or the client list changes.
            if self.unmanaged
                && (atom == a_list || atom == self.atoms._NET_CLIENT_LIST_STACKING)
            {
                self.raise_ui();
            }
            if atom == a_list {
                self.refresh_tasks();
                self.dirty_bottom = true;
            } else if atom == a_active {
                self.refresh_active();
                self.dirty_bottom = true;
            } else if atom == a_cur || atom == a_num || atom == a_show {
                self.refresh_desktops();
                self.refresh_tasks();
                self.dirty_bottom = true;
            }
        } else if atom == a_name
            || atom == a_wmname
            || atom == a_state
            || atom == a_desk
            || atom == a_type
        {
            self.refresh_tasks();
            self.dirty_bottom = true;
        }
    }

    fn kind_at(&self, win: u32, x: i32) -> Option<HitKind> {
        for bar in [self.top.as_ref(), self.bottom.as_ref()].into_iter().flatten() {
            if bar.win == win {
                return bar.hit_at(x);
            }
        }
        None
    }

    fn set_hover(&mut self, win: u32, kind: Option<HitKind>) {
        if let Some(b) = self.top.as_mut() {
            if b.win == win {
                if b.hover != kind {
                    b.hover = kind;
                    self.dirty_top = true;
                }
                return;
            }
        }
        if let Some(b) = self.bottom.as_mut() {
            if b.win == win && b.hover != kind {
                b.hover = kind;
                self.dirty_bottom = true;
            }
        }
    }

    fn on_event(&mut self, ev: Event) {
        self.ev_total += 1;
        if self.debug {
            match &ev {
                Event::PropertyNotify(_) => self.prop_total += 1,
                Event::ClientMessage(_) | Event::ButtonPress(_) => {}
                Event::MotionNotify(_) => {
                    if self.motion_logged < 40 {
                        self.motion_logged += 1;
                        klog!("[Panel] event #{}: {}", self.ev_total, brief(&ev));
                    }
                }
                _ => {
                    if self.ev_logged < 400 {
                        self.ev_logged += 1;
                        klog!("[Panel] event #{}: {}", self.ev_total, brief(&ev));
                    }
                }
            }
        }
        match ev {
            Event::Expose(e) => {
                if e.count == 0 {
                    self.expose(e.window);
                }
            }
            Event::MotionNotify(e) => {
                if !self.menu_motion(e.event, e.event_y as i32) {
                    let k = self.kind_at(e.event, e.event_x as i32);
                    self.set_hover(e.event, k);
                }
            }
            Event::LeaveNotify(e) => {
                if !self.menu_leave(e.event) {
                    self.set_hover(e.event, None);
                }
            }
            Event::ButtonPress(e) => {
                if self.debug {
                    klog!(
                        "[Panel] ButtonPress win={:#x} x={} y={} button={}",
                        e.event, e.event_x, e.event_y, e.detail
                    );
                }
                self.on_press(e.event, e.event_x as i32, e.event_y as i32, e.detail);
            }
            Event::KeyPress(e) => {
                if self.catcher != 0 && e.detail == self.esc {
                    self.close_menus();
                }
            }
            Event::PropertyNotify(e) => self.on_property(e.window, e.atom),
            Event::ConfigureNotify(e) => {
                if e.window == self.root {
                    self.dirty_geom = true;
                } else {
                    self.fix_bar_pos(e.window);
                }
            }
            Event::ClientMessage(e) => {
                if e.type_ == self.atoms.KYANITE_PANEL_TICK {
                    self.on_tick();
                }
            }
            Event::ReparentNotify(e) => {
                if self.is_bar(e.window) {
                    self.dump_tree("bar reparented by the window manager");
                }
            }
            Event::MapNotify(e) => {
                if self.is_bar(e.window) {
                    self.dump_tree("bar mapped");
                }
            }
            _ => {}
        }
    }

    /// Keep the unmanaged UI in this order, bottom to top: bars, click catcher,
    /// menus. Raising a window that is already on top changes nothing.
    fn raise_ui(&self) {
        let aux = ConfigureWindowAux::new().stack_mode(StackMode::ABOVE);
        for b in [self.top.as_ref(), self.bottom.as_ref()].into_iter().flatten() {
            let _ = self.conn.configure_window(b.win, &aux);
        }
        if self.catcher != 0 {
            let _ = self.conn.configure_window(self.catcher, &aux);
        }
        for m in &self.menus {
            let _ = self.conn.configure_window(m.win, &aux);
        }
        let _ = self.conn.flush();
    }

    fn is_bar(&self, w: u32) -> bool {
        [self.top.as_ref(), self.bottom.as_ref()]
            .into_iter()
            .flatten()
            .any(|b| b.win == w)
    }

    /// One line about a window: geometry, map state, event masks, name.
    fn describe(&self, w: u32) -> String {
        let g = self.conn.get_geometry(w).ok().and_then(|c| c.reply().ok());
        let a = self
            .conn
            .get_window_attributes(w)
            .ok()
            .and_then(|c| c.reply().ok());
        let name = prop_string(&self.conn, w, AtomEnum::WM_NAME.into(), 0).unwrap_or_default();
        let geo = g
            .map(|g| format!("{}x{}{:+}{:+} bw={}", g.width, g.height, g.x, g.y, g.border_width))
            .unwrap_or_else(|| "?".into());
        let attr = a
            .map(|a| {
                format!(
                    "map={:?} or={} mine={:?} all={:?} dnp={:?}",
                    a.map_state,
                    a.override_redirect,
                    a.your_event_mask,
                    a.all_event_masks,
                    a.do_not_propagate_mask
                )
            })
            .unwrap_or_else(|| "?".into());
        format!(
            "{:#x}{} {} {} name={:?}",
            w,
            if self.is_bar(w) { " (OUR BAR)" } else { "" },
            geo,
            attr,
            name
        )
    }

    /// Diagnostics: top-level windows (bottom to top) and, for each bar, the
    /// frame the window manager put it in and everything inside that frame.
    fn dump_tree(&self, tag: &str) {
        klog!(
            "[Panel] --- window tree ({}) after {} s: events={} (property={}) root={}x{} ---",
            tag,
            self.started.elapsed().as_secs(),
            self.ev_total,
            self.prop_total,
            self.sw,
            self.sh
        );
        if let Some(p) = self
            .conn
            .query_pointer(self.root)
            .ok()
            .and_then(|c| c.reply().ok())
        {
            klog!(
                "[Panel] pointer at ({}, {}) in top-level window {:#x}",
                p.root_x,
                p.root_y,
                p.child
            );
        }
        if let Some(tree) = self
            .conn
            .query_tree(self.root)
            .ok()
            .and_then(|c| c.reply().ok())
        {
            let mut hidden = 0;
            for (i, &w) in tree.children.iter().enumerate().take(80) {
                let d = self.describe(w);
                if d.contains("map=UNMAPPED") && !d.contains("OUR BAR") {
                    hidden += 1;
                    continue;
                }
                klog!("[Panel] z#{} {}", i, d);
            }
            klog!("[Panel] ({} unmapped windows not shown; z#0 is the bottom)", hidden);
        }
        for b in [self.top.as_ref(), self.bottom.as_ref()].into_iter().flatten() {
            let parent = self
                .conn
                .query_tree(b.win)
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|t| t.parent);
            klog!("[Panel] bar {:#x}: parent={:?} (root={:#x})", b.win, parent, self.root);
            klog!("[Panel]   client {}", self.describe(b.win));
            if let Some(p) = parent {
                if p != self.root {
                    klog!("[Panel]   frame {}", self.describe(p));
                    if let Some(t) = self.conn.query_tree(p).ok().and_then(|c| c.reply().ok()) {
                        let mut hidden = 0;
                        for (i, &c) in t.children.iter().enumerate().take(80) {
                            let d = self.describe(c);
                            if d.contains("map=UNMAPPED") {
                                hidden += 1;
                                continue;
                            }
                            klog!("[Panel]     inside the frame, z#{}: {}", i, d);
                        }
                        klog!("[Panel]     ({} unmapped children not shown; z#0 is the bottom)", hidden);
                    }
                }
            }
        }
    }

    /// Short description of a top-level window (for the pointer probe).
    fn short(&self, w: u32) -> String {
        let geo = self
            .conn
            .get_geometry(w)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|g| format!("{}x{}{:+}{:+}", g.width, g.height, g.x, g.y))
            .unwrap_or_else(|| "?".into());
        let is_bar_frame = [self.top.as_ref(), self.bottom.as_ref()]
            .into_iter()
            .flatten()
            .any(|b| {
                self.conn
                    .query_tree(b.win)
                    .ok()
                    .and_then(|c| c.reply().ok())
                    .map(|t| t.parent == w)
                    .unwrap_or(false)
            });
        let what = if is_bar_frame {
            " (frame of one of our bars)"
        } else if self.is_bar(w) {
            " (our bar, unmanaged)"
        } else {
            ""
        };
        format!("{:#x} {}{}", w, geo, what)
    }

    /// Where is the pointer and which top-level window is under it? Logged
    /// only when it changes, so touching the bars leaves a trace even if no
    /// X event ever reaches the panel.
    fn probe_pointer(&mut self) {
        if !self.debug || self.ptr_logged >= 1500 {
            return;
        }
        let p = match self
            .conn
            .query_pointer(self.root)
            .ok()
            .and_then(|c| c.reply().ok())
        {
            Some(p) => p,
            None => return,
        };
        let cur = (p.root_x, p.root_y, p.child, p.mask);
        if self.last_ptr == Some(cur) {
            return;
        }
        self.last_ptr = Some(cur);
        self.ptr_logged += 1;
        let over = if p.child != 0 {
            self.short(p.child)
        } else {
            "root window".to_string()
        };
        klog!(
            "[Panel] pointer ({}, {}) buttons={:?} top-level under it: {}",
            p.root_x,
            p.root_y,
            p.mask,
            over
        );
    }

    fn on_tick(&mut self) {
        self.probe_pointer();
        if self.unmanaged {
            self.raise_ui(); // safety net; a no-op when already on top
        }
        let el = self.started.elapsed().as_secs();
        if let Some(&t) = self.dump_at.first() {
            if el >= t {
                self.dump_at.remove(0);
                self.dump_tree("timed");
            }
        }
    }

    /// If the window manager moved one of our bars (placement on first map,
    /// restart of the WM, ...), put it back where it belongs.
    fn fix_bar_pos(&mut self, win: u32) {
        let found = [self.top.as_ref(), self.bottom.as_ref()]
            .into_iter()
            .flatten()
            .find(|b| b.win == win)
            .map(|b| (b.h as i32, b.top));
        let (bh, top) = match found {
            Some(f) => f,
            None => return,
        };
        if self.fixes >= 30 {
            return; // do not fight a window manager forever
        }
        let want_y = if top { 0 } else { (self.sh as i32 - bh).max(0) };
        let rc = self
            .conn
            .translate_coordinates(win, self.root, 0, 0)
            .ok()
            .and_then(|c| c.reply().ok());
        if let Some(r) = rc {
            if r.dst_x as i32 != 0 || r.dst_y as i32 != want_y {
                if self.debug {
                    klog!(
                        "[Panel] bar {:#x} at ({}, {}), moving to (0, {})",
                        win, r.dst_x, r.dst_y, want_y
                    );
                }
                self.fixes += 1;
                let _ = self.conn.configure_window(
                    win,
                    &ConfigureWindowAux::new()
                        .x(0)
                        .y(want_y)
                        .width(self.sw as u32)
                        .height(bh as u32),
                );
                let _ = self.conn.flush();
            }
        }
    }

    fn apply_geometry(&mut self) {
        let geo = match self
            .conn
            .get_geometry(self.root)
            .ok()
            .and_then(|c| c.reply().ok())
        {
            Some(g) => g,
            None => return,
        };
        if geo.width == self.sw && geo.height == self.sh {
            return;
        }
        self.sw = geo.width;
        self.sh = geo.height;
        self.fixes = 0;
        self.close_menus();
        if let Some(b) = self.top.as_mut() {
            let _ = b.resize(&self.conn, &self.atoms, geo.width, geo.height);
        }
        if let Some(b) = self.bottom.as_mut() {
            let _ = b.resize(&self.conn, &self.atoms, geo.width, geo.height);
        }
        self.dirty_top = true;
        self.dirty_bottom = true;
    }

    fn redraw_top(&mut self) {
        if let Some(mut bar) = self.top.take() {
            draw_top(
                &mut bar,
                &self.theme,
                &mut self.text,
                self.scale,
                &self.clock,
                &self.user,
            );
            present(&self.conn, &bar, self.fmt);
            self.top = Some(bar);
        }
    }

    fn redraw_bottom(&mut self) {
        if let Some(mut bar) = self.bottom.take() {
            draw_bottom(
                &mut bar,
                &self.theme,
                &mut self.text,
                self.scale,
                &self.tasks,
                self.active,
                self.n_desk,
                self.cur_desk,
                self.showing,
            );
            present(&self.conn, &bar, self.fmt);
            self.bottom = Some(bar);
        }
    }

    /// Called after each batch of events.
    fn update(&mut self) {
        if self.dirty_geom {
            self.dirty_geom = false;
            self.apply_geometry();
        }
        let clock = format_clock();
        if clock != self.clock {
            self.clock = clock;
            self.dirty_top = true;
        }
        if self.dirty_top {
            self.dirty_top = false;
            self.redraw_top();
        }
        if self.dirty_bottom {
            self.dirty_bottom = false;
            self.redraw_bottom();
        }
    }
}

// ------------------------------------------------------------
// main
// ------------------------------------------------------------

fn find_keycode(conn: &RustConnection, setup: &Setup, keysym: u32) -> u8 {
    let min = setup.min_keycode;
    let max = setup.max_keycode;
    if max < min {
        return 9;
    }
    let reply = conn
        .get_keyboard_mapping(min, max - min + 1)
        .ok()
        .and_then(|c| c.reply().ok());
    if let Some(r) = reply {
        let per = r.keysyms_per_keycode.max(1) as usize;
        for (i, chunk) in r.keysyms.chunks(per).enumerate() {
            if chunk.contains(&keysym) {
                return min.saturating_add(i as u8);
            }
        }
    }
    9
}

pub fn run(cfg: &Config) -> Result<(), Box<dyn Error>> {
    let (conn, screen_num) = crate::xconn::connect()?;
    let conn = Arc::new(conn);
    let setup = conn.setup().clone();
    let screen = setup.roots[screen_num].clone();
    let fmt = xfmt::detect(&setup, &screen)?;
    let atoms = Atoms::new(&*conn)?.reply()?;

    // Single instance: the selection owner vanishes with its connection,
    // so a crashed panel never blocks the next one.
    if conn.get_selection_owner(atoms.KYANITE_PANEL)?.reply()?.owner != 0 {
        return Err("another kyanite-panel is already running".into());
    }

    let geo = conn.get_geometry(screen.root)?.reply()?;
    let (sw, sh) = (geo.width, geo.height);

    let or = crate::config::panel_unmanaged(cfg);
    let scale = cfg.scale;
    let bar_h = crate::config::bar_height(scale);
    let px = (13.0 * scale).round().max(8.0);
    let text = Text::new(FONT, px)?;
    let theme = Theme::by_name(&cfg.theme);

    let top = if cfg.top {
        Some(Bar::create(
            &conn,
            &atoms,
            &screen,
            "Kyanite-Top-Panel",
            0,
            sw,
            bar_h,
            true,
            or,
        )?)
    } else {
        None
    };
    let bottom = if cfg.bottom {
        Some(Bar::create(
            &conn,
            &atoms,
            &screen,
            "Kyanite-Bottom-Panel",
            sh.saturating_sub(bar_h) as i16,
            sw,
            bar_h,
            false,
            or,
        )?)
    } else {
        None
    };

    let tick_win = match (&top, &bottom) {
        (Some(b), _) => b.win,
        (None, Some(b)) => b.win,
        (None, None) => return Err("both bars are disabled".into()),
    };
    conn.set_selection_owner(tick_win, atoms.KYANITE_PANEL, 0u32)?;

    conn.change_window_attributes(
        screen.root,
        &ChangeWindowAttributesAux::new()
            .event_mask(EventMask::PROPERTY_CHANGE | EventMask::STRUCTURE_NOTIFY),
    )?;
    conn.flush()?;

    // Wake the event loop once a minute so the clock stays right.
    {
        let conn2 = Arc::clone(&conn);
        let tick_atom = atoms.KYANITE_PANEL_TICK;
        std::thread::spawn(move || {
            // Two extra wake-ups (3 s and 6 s after start) so the diagnostics
            // dump runs even if no X event ever reaches the panel.
            let mut extra: Vec<u64> = vec![3, 3];
            loop {
                let wait = match extra.pop() {
                    Some(s) => s,
                    None => {
                        let now = SystemTime::now()
                            .duration_since(UNIX_EPOCH)
                            .map(|d| d.as_secs())
                            .unwrap_or(0);
                        61 - (now % 60)
                    }
                };
                std::thread::sleep(Duration::from_secs(wait));
                let ev = ClientMessageEvent::new(32, tick_win, tick_atom, [0u32; 5]);
                if conn2
                    .send_event(false, tick_win, EventMask::NO_EVENT, ev)
                    .is_err()
                    || conn2.flush().is_err()
                {
                    break;
                }
            }
        });
    }

    // Pointer probe: 2 wake-ups per second during the first 3 minutes (the
    // handler logs where the pointer is when it moves or a button changes).
    {
        let conn3 = Arc::clone(&conn);
        let tick_atom = atoms.KYANITE_PANEL_TICK;
        std::thread::spawn(move || {
            for _ in 0..1800 {
                std::thread::sleep(Duration::from_millis(100));
                let ev = ClientMessageEvent::new(32, tick_win, tick_atom, [1u32, 0, 0, 0, 0]);
                if conn3
                    .send_event(false, tick_win, EventMask::NO_EVENT, ev)
                    .is_err()
                    || conn3.flush().is_err()
                {
                    break;
                }
            }
        });
    }

    let mut panel = Panel {
        conn: Arc::clone(&conn),
        atoms,
        root: screen.root,
        fmt,
        theme,
        text,
        scale,
        sw,
        sh,
        top,
        bottom,
        tasks: Vec::new(),
        watched: HashSet::new(),
        active: 0,
        cur_desk: 0,
        n_desk: 1,
        clock: String::new(),
        user: user_name(),
        cfg: cfg.clone(),
        bar_h,
        menus: Vec::new(),
        catcher: 0,
        unmanaged: or,
        esc: find_keycode(&conn, &setup, 0xff1b),
        showing: false,
        debug: std::env::var_os("KYANITE_QUIET").is_none(),
        fixes: 0,
        ev_total: 0,
        prop_total: 0,
        ev_logged: 0,
        motion_logged: 0,
        ptr_logged: 0,
        last_ptr: None,
        started: std::time::Instant::now(),
        dump_at: vec![3, 6, 12, 20, 30, 60],
        dirty_top: true,
        dirty_bottom: true,
        dirty_geom: false,
    };
    panel.refresh_desktops();
    panel.refresh_tasks();
    panel.refresh_active();
    panel.update();
    klog!(
        "[Panel] started: screen {}x{} bar_h={} scale={} override={} top={:?} bottom={:?}",
        sw,
        sh,
        bar_h,
        scale,
        or,
        panel.top.as_ref().map(|b| b.win),
        panel.bottom.as_ref().map(|b| b.win)
    );
    for b in [panel.top.as_ref(), panel.bottom.as_ref()].into_iter().flatten() {
        for h in &b.hits {
            klog!("[Panel] bar {:#x} hit x={}..{} {:?}", b.win, h.x, h.x + h.w, h.kind);
        }
    }
    let pad_on = crate::log::flag("pad");
    klog!(
        "[Panel] marker files: panel_override={} pad={}",
        or,
        pad_on
    );
    if pad_on {
        // Test pad: a white box in the middle of the screen, NOT managed by the
        // window manager. If it gets pointer events and the bars do not, the
        // problem is how the window manager treats the bars.
        let pad = conn.generate_id()?;
        let aux = CreateWindowAux::new()
            .background_pixel(screen.white_pixel)
            .override_redirect(1u32)
            .event_mask(
                EventMask::BUTTON_PRESS
                    | EventMask::BUTTON_RELEASE
                    | EventMask::POINTER_MOTION
                    | EventMask::ENTER_WINDOW
                    | EventMask::LEAVE_WINDOW,
            );
        conn.create_window(
            0,
            pad,
            screen.root,
            (sw / 2) as i16 - 60,
            (sh / 2) as i16 - 40,
            120,
            80,
            0,
            WindowClass::INPUT_OUTPUT,
            0,
            &aux,
        )?;
        conn.map_window(pad)?;
        conn.flush()?;
        klog!("[Panel] test pad {:#x}: white 120x80 box in the middle of the screen", pad);
    }

    loop {
        let ev = match conn.wait_for_event() {
            Ok(e) => e,
            Err(_) => break, // X server went away
        };
        panel.on_event(ev);
        loop {
            match conn.poll_for_event() {
                Ok(Some(e)) => panel.on_event(e),
                Ok(None) => break,
                Err(_) => return Ok(()),
            }
        }
        panel.update();
    }
    Ok(())
}
