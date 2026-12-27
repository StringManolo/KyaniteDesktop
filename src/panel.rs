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

mod desktop;
mod files;
mod menu;
mod pins;
mod prompt;
mod store;

pub(crate) const FONT: &[u8] = include_bytes!("../assets/font.ttf");
const ALL_DESKTOPS: u32 = 0xFFFF_FFFF;

x11rb::atom_manager! {
    pub Atoms: AtomsCookie {
        UTF8_STRING,
        WM_CHANGE_STATE,
        KYANITE_PANEL,
        KYANITE_PANEL_TICK,
        KYANITE_DESK_CHANGED,
        KYANITE_STORE_CHANGED,
        KYANITE_STORE_OPEN,
        WM_PROTOCOLS,
        WM_DELETE_WINDOW,
        _XROOTPMAP_ID,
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
    Pinned(usize),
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

/// A launcher pinned to the top bar.
struct Pin {
    path: String,
    argv: Vec<String>,
    icon: crate::logo::Logo,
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
                    | EventMask::LEAVE_WINDOW,
            );
        // Unmanaged bars: the window manager does not frame them (see config::panel_unmanaged).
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

fn draw_top(
    bar: &mut Bar,
    th: &Theme,
    text: &mut Text,
    logo: Option<&crate::logo::Logo>,
    pins: &[Pin],
    scale: f32,
    clock: &str,
    user: &str,
) {
    let w = bar.w as i32;
    let h = bar.h as i32;
    let pad = (6.0 * scale).round() as i32;
    let base = text.baseline(0, h);

    bar.cv.vgrad(0, 0, w, h, th.top_a, th.top_b);
    bar.cv.rect(0, h - 1, w, 1, th.top_line);
    bar.hits.clear();

    // The logo opens the main menu (applications, places, system).
    let (icon_w, icon_h) = match logo {
        Some(l) => (l.w as i32, l.h as i32),
        None => (text.measure("◆"), 0),
    };
    let bw = icon_w + 2 * pad;
    let kind = HitKind::Menu(0);
    if bar.hover == Some(kind) {
        bar.cv.vgrad(0, 1, bw, h - 2, th.top_hover_a, th.top_hover_b);
    }
    match logo {
        Some(l) => l.blit(&mut bar.cv, pad, (h - icon_h) / 2),
        None => text.draw(&mut bar.cv, pad, base, "◆", th.accent),
    }
    bar.hits.push(Hit { x: 0, w: bw, kind });
    let mut x = bw;

    // The rest of the bar is for the pinned launchers.
    x += pad;

    let cw = text.measure(clock);
    let uw = text.measure(user);
    let limit = w - pad - cw - 2 * pad - uw - pad;

    // Pinned launchers, in order, as far as they fit before the user name.
    for (i, p) in pins.iter().enumerate() {
        let pw = p.icon.w as i32 + 2 * pad;
        if x + pw > limit {
            break;
        }
        let kind = HitKind::Pinned(i);
        if bar.hover == Some(kind) {
            bar.cv.vgrad(x, 1, pw, h - 2, th.top_hover_a, th.top_hover_b);
        }
        p.icon.blit(&mut bar.cv, x + pad, (h - p.icon.h as i32) / 2);
        bar.hits.push(Hit { x, w: pw, kind });
        x += pw;
    }

    text.draw(&mut bar.cv, w - pad - cw, base, clock, th.top_fg);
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
    logo: Option<crate::logo::Logo>,
    // Desktop icons (see desktop.rs)
    desk: Option<crate::desk::Desk>,
    dirty_desk: bool,
    root_pm: u32,
    pm_size: (u16, u16),
    // Pinned launchers of the top bar (see pins.rs)
    pins: Vec<Pin>,
    pin_list: Vec<String>,
    pin_icons: crate::icons::Icons,
    pin_file: String,
    pin_px: usize,
    // File manager, name dialog, clipboard (see files.rs, prompt.rs)
    files: Option<crate::files::Files>,
    prompt: Option<prompt::Prompt>,
    clip: Option<(String, bool)>, // path, cut?
    keymap: Vec<u32>,
    kc_min: u8,
    kc_per: u8,
    tick_win: u32,
    // Kyanite Store window and its installs (see store.rs)
    store: Option<crate::store::Store>,
    store_jobs: crate::store::installer::Jobs,
    store_tick: Arc<std::sync::atomic::AtomicBool>,
    /// The last install clicked, to ignore a double tap on its "Cancel".
    store_started: Option<(usize, std::time::Instant)>,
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
                let mut mask = EventMask::PROPERTY_CHANGE;
                // our own windows: keep the events they need
                if self.is_files(id) {
                    mask = mask | files::files_event_mask();
                } else if self.is_store(id) {
                    mask = mask | store::store_event_mask();
                }
                let _ = self
                    .conn
                    .change_window_attributes(id, &ChangeWindowAttributesAux::new().event_mask(mask));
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
            if atom == a_list || atom == self.atoms._NET_CLIENT_LIST_STACKING {
                self.desk_lower();
            }
            if atom == self.atoms._XROOTPMAP_ID {
                self.desk_wallpaper_changed();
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
        match ev {
            Event::Expose(e) => {
                if self.prompt.as_ref().map_or(false, |p| p.win == e.window) {
                    self.prompt_redraw();
                } else if self.is_files(e.window) {
                    if e.count == 0 {
                        self.files_redraw();
                    }
                } else if self.is_store(e.window) {
                    if e.count == 0 {
                        self.store_redraw();
                    }
                } else if self.is_desk(e.window) {
                    self.desk_expose(e.x as i32, e.y as i32, e.width as i32, e.height as i32);
                } else if e.count == 0 {
                    self.expose(e.window);
                }
            }
            Event::MotionNotify(e) => {
                if self.is_files(e.event) {
                    self.files_motion(e.event_x as i32, e.event_y as i32);
                } else if self.is_store(e.event) {
                    let held = u16::from(e.state) & u16::from(KeyButMask::BUTTON1) != 0;
                    self.store_motion(e.event_x as i32, e.event_y as i32, held);
                } else if self.is_desk(e.event) {
                    self.desk_motion(e.event_x as i32, e.event_y as i32);
                } else if !self.menu_motion(e.event, e.event_y as i32) {
                    let k = self.kind_at(e.event, e.event_x as i32);
                    self.set_hover(e.event, k);
                }
            }
            Event::LeaveNotify(e) => {
                if self.is_files(e.event) {
                    self.files_leave();
                } else if self.is_store(e.event) {
                    self.store_leave();
                } else if self.is_desk(e.event) {
                    self.desk_leave();
                } else if !self.menu_leave(e.event) {
                    self.set_hover(e.event, None);
                }
            }
            Event::ButtonPress(e) => {
                self.on_press(e.event, e.event_x as i32, e.event_y as i32, e.detail);
            }
            Event::ButtonRelease(e) => {
                if self.is_desk(e.event) {
                    self.desk_release(e.event_x as i32, e.event_y as i32, e.detail);
                } else if self.is_store(e.event) {
                    self.store_release(e.event_x as i32, e.event_y as i32, e.detail);
                }
            }
            Event::KeyPress(e) => self.on_key(e.event, e.detail, u16::from(e.state)),
            Event::FocusIn(e) => {
                if self.is_files(e.event) {
                    self.files_rescan();
                } else if self.is_store(e.event) {
                    self.store_focus();
                }
            }
            Event::DestroyNotify(e) => {
                if self.is_files(e.window) {
                    self.files_closed();
                } else if self.is_store(e.window) {
                    self.store_closed();
                }
            }
            Event::PropertyNotify(e) => self.on_property(e.window, e.atom),
            Event::ConfigureNotify(e) => {
                if e.window == self.root {
                    self.dirty_geom = true;
                } else if self.is_files(e.window) {
                    self.files_configure(e.width as i32, e.height as i32);
                } else if self.is_store(e.window) {
                    self.store_configure(e.width as i32, e.height as i32);
                }
            }
            Event::ClientMessage(e) => {
                // The once-a-minute tick: a safety net that keeps unmanaged bars on top.
                if e.type_ == self.atoms.KYANITE_PANEL_TICK && self.unmanaged {
                    self.raise_ui();
                }
                // Something changed in the desktop folder.
                if e.type_ == self.atoms.KYANITE_DESK_CHANGED {
                    self.desk_rescan();
                }
                // An install of the store made progress, or the spinner must turn.
                if e.type_ == self.atoms.KYANITE_STORE_CHANGED {
                    self.store_changed();
                }
                // `kyanite-desktop store` (launcher of the store): open the window.
                if e.type_ == self.atoms.KYANITE_STORE_OPEN {
                    self.store_open();
                }
                // The window manager asks the file manager to close.
                if e.type_ == self.atoms.WM_PROTOCOLS
                    && e.data.as_data32()[0] == self.atoms.WM_DELETE_WINDOW
                {
                    if self.is_files(e.window) {
                        self.files_delete_request();
                    } else if self.is_store(e.window) {
                        self.store_delete_request();
                    }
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
        self.desk_lower();
        let _ = self.conn.flush();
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
        self.close_menus();
        if let Some(b) = self.top.as_mut() {
            let _ = b.resize(&self.conn, &self.atoms, geo.width, geo.height);
        }
        if let Some(b) = self.bottom.as_mut() {
            let _ = b.resize(&self.conn, &self.atoms, geo.width, geo.height);
        }
        self.dirty_top = true;
        self.dirty_bottom = true;
        self.desk_resize();
        self.store_screen_resized();
        crate::apps::restart_compositor(&self.cfg);
    }

    fn redraw_top(&mut self) {
        if let Some(mut bar) = self.top.take() {
            draw_top(
                &mut bar,
                &self.theme,
                &mut self.text,
                self.logo.as_ref(),
                &self.pins,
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
        if self.dirty_desk {
            self.dirty_desk = false;
            self.desk_redraw_all();
        }
        self.store_flush();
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

/// `kyanite-desktop store`: ask the running panel to open the Kyanite Store.
pub fn ask_store_open() -> Result<(), Box<dyn Error>> {
    let (conn, _) = crate::xconn::connect()?;
    let atoms = Atoms::new(&conn)?.reply()?;
    let owner = conn.get_selection_owner(atoms.KYANITE_PANEL)?.reply()?.owner;
    if owner == 0 {
        return Err("the Kyanite panel is not running".into());
    }
    let ev = ClientMessageEvent::new(32, owner, atoms.KYANITE_STORE_OPEN, [0u32; 5]);
    conn.send_event(false, owner, EventMask::NO_EVENT, ev)?;
    conn.flush()?;
    // a round trip: the request is processed before this process exits
    conn.get_input_focus()?.reply()?;
    Ok(())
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
        std::thread::spawn(move || loop {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            std::thread::sleep(Duration::from_secs(61 - (now % 60)));
            let ev = ClientMessageEvent::new(32, tick_win, tick_atom, [0u32; 5]);
            if conn2
                .send_event(false, tick_win, EventMask::NO_EVENT, ev)
                .is_err()
                || conn2.flush().is_err()
            {
                break;
            }
        });
    }

    // `kyanite-desktop store` launched from a pinned icon, the desktop or a menu.
    {
        let conn2 = Arc::clone(&conn);
        let atom = atoms.KYANITE_STORE_OPEN;
        crate::apps::set_store_opener(Box::new(move || {
            let ev = ClientMessageEvent::new(32, tick_win, atom, [0u32; 5]);
            let _ = conn2.send_event(false, tick_win, EventMask::NO_EVENT, ev);
            let _ = conn2.flush();
        }));
    }

    // Look for changes in the desktop folder every 2 seconds (cheap: one stat).
    if cfg.desktop_icons {
        let conn2 = Arc::clone(&conn);
        let atom = atoms.KYANITE_DESK_CHANGED;
        let dir = desktop::desk_dir(cfg);
        std::thread::spawn(move || {
            let stamp = |d: &str| std::fs::metadata(d).and_then(|m| m.modified()).ok();
            let mut last = stamp(&dir);
            loop {
                std::thread::sleep(Duration::from_secs(2));
                let now = stamp(&dir);
                if now != last {
                    last = now;
                    let ev = ClientMessageEvent::new(32, tick_win, atom, [0u32; 5]);
                    if conn2
                        .send_event(false, tick_win, EventMask::NO_EVENT, ev)
                        .is_err()
                        || conn2.flush().is_err()
                    {
                        break;
                    }
                }
            }
        });
    }

    // The logo is as tall as the bar minus a small margin.
    let logo_h = (bar_h as i32 - 2 * (4.0 * scale).round() as i32).max(8) as usize;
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
        logo: crate::logo::load(logo_h),
        dirty_top: true,
        dirty_bottom: true,
        dirty_geom: false,
        desk: None,
        dirty_desk: false,
        root_pm: 0,
        pm_size: (0, 0),
        pins: Vec::new(),
        pin_list: Vec::new(),
        pin_icons: crate::icons::Icons::new(),
        pin_file: format!("{}/pinned", crate::util::config_dir()),
        pin_px: logo_h,
        files: None,
        prompt: None,
        clip: None,
        keymap: Vec::new(),
        kc_min: 0,
        kc_per: 0,
        tick_win,
        store: None,
        store_jobs: crate::store::installer::new_jobs(),
        store_tick: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        store_started: None,
    };
    panel.load_keymap();
    panel.pins_load();
    panel.refresh_desktops();
    panel.refresh_tasks();
    panel.refresh_active();
    panel.desk_init();
    panel.update();
    klog!(
        "[Panel] started: screen {}x{}, bar height {}, bars {}",
        sw,
        sh,
        bar_h,
        if or { "unmanaged" } else { "managed" }
    );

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
