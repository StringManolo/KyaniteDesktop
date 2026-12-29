//! The Kyanite panel: menus, launchers, window list, pager and clock, laid out
//! differently by each theme (bars.rs, themes.rs), in pure Rust.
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

use crate::config::Config;
use crate::draw::Text;
use crate::theme::Theme;
use crate::xfmt::{self, Fmt};

mod bars;
mod desktop;
mod files;
mod menu;
mod pins;
mod prompt;
mod store;
mod themes;

use bars::Now;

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
        _NET_WM_STATE_BELOW,
        _NET_WM_ICON,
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

/// A launcher pinned to the bars.
struct Pin {
    path: String,
    argv: Vec<String>,
    name: String,
    /// `Icon=` of its .desktop file.
    icon: String,
}

struct Task {
    id: u32,
    title: String,
    hidden: bool,
    maximized: bool,
    /// WM_CLASS: instance and class.
    class: Vec<String>,
    /// `_NET_WM_ICON`: width, height, ARGB.
    icon: Option<(usize, usize, Vec<u32>)>,
}

/// The icon the window itself provides: the smallest one of at least 48 px,
/// or the biggest there is.
fn net_icon(conn: &RustConnection, atoms: &Atoms, win: u32) -> Option<(usize, usize, Vec<u32>)> {
    let data: Vec<u32> = conn
        .get_property(false, win, atoms._NET_WM_ICON, AtomEnum::CARDINAL, 0, 1 << 18)
        .ok()?
        .reply()
        .ok()?
        .value32()?
        .collect();
    let mut best: Option<(usize, usize, usize)> = None; // w, h, offset
    let mut i = 0;
    while i + 2 <= data.len() {
        let (w, h) = (data[i] as usize, data[i + 1] as usize);
        let n = w.checked_mul(h)?;
        if w == 0 || h == 0 || n > data.len() - i - 2 {
            break;
        }
        let better = match best {
            None => true,
            Some((bw, ..)) => (bw < 48 && w > bw) || (w >= 48 && w < bw),
        };
        if better {
            best = Some((w, h, i + 2));
        }
        i += 2 + n;
    }
    best.map(|(w, h, o)| (w, h, data[o..o + w * h].to_vec()))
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
    surfs: Vec<bars::Surf>,
    cache: themes::Cache,
    has_shape: bool,
    /// The Washi fan is open.
    fan: bool,
    tasks: Vec<Task>,
    watched: HashSet<u32>,
    active: u32,
    cur_desk: u32,
    n_desk: u32,
    now: Now,
    user: String,
    dirty_bars: bool,
    dirty_geom: bool,
    cfg: Config,
    menus: Vec<crate::popup::Popup>,
    catcher: u32,
    unmanaged: bool,
    esc: u8,
    showing: bool,
    // Desktop icons (see desktop.rs)
    desk: Option<crate::desk::Desk>,
    dirty_desk: bool,
    root_pm: u32,
    pm_size: (u16, u16),
    // Pinned launchers (see pins.rs)
    pins: Vec<Pin>,
    pin_list: Vec<String>,
    pin_file: String,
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
        let mut out: Vec<Task> = Vec::new();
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
            let class = prop_string(&self.conn, id, AtomEnum::WM_CLASS.into(), AtomEnum::STRING.into())
                .map(|s| s.split('\0').filter(|p| !p.is_empty()).map(String::from).collect())
                .unwrap_or_default();
            // reading the icon again on every title change would be a waste
            let icon = match self.tasks.iter().position(|t| t.id == id) {
                Some(i) => self.tasks[i].icon.take(),
                None => {
                    self.cache.forget_window(id);
                    net_icon(&self.conn, &self.atoms, id)
                }
            };
            out.push(Task {
                id,
                class,
                icon,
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
                self.bars_wallpaper_changed();
            }
            if atom == a_list {
                self.refresh_tasks();
                self.dirty_bars = true;
            } else if atom == a_active {
                self.fan_close();
                self.refresh_active();
                self.dirty_bars = true;
            } else if atom == a_cur || atom == a_num || atom == a_show {
                self.refresh_desktops();
                self.refresh_tasks();
                self.dirty_bars = true;
            }
        } else if atom == a_name
            || atom == a_wmname
            || atom == a_state
            || atom == a_desk
            || atom == a_type
        {
            self.refresh_tasks();
            self.dirty_bars = true;
        }
    }

    fn set_hover(&mut self, win: u32, at: Option<(i32, i32)>) {
        if let Some(i) = self.surf_of(win) {
            let kind = at.and_then(|(x, y)| self.surfs[i].hit(x, y)).map(|h| h.kind);
            if self.surfs[i].hover != kind {
                self.surfs[i].hover = kind;
                self.surf_redraw(i);
                let _ = self.conn.flush();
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
                } else if let Some(i) = self.surf_of(e.window) {
                    if e.count == 0 {
                        self.surf_present(i);
                    }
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
                    self.set_hover(e.event, Some((e.event_x as i32, e.event_y as i32)));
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
        self.bars_restack();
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
        self.fan = false;
        self.bars_sync();
        self.bars_wallpaper_changed();
        self.desk_resize();
        self.store_screen_resized();
        crate::apps::restart_compositor(&self.cfg);
    }

    /// Called after each batch of events.
    fn update(&mut self) {
        if self.dirty_geom {
            self.dirty_geom = false;
            self.apply_geometry();
        }
        let now = Now::read();
        if now != self.now {
            self.now = now;
            self.dirty_bars = true;
        }
        if self.dirty_bars {
            self.dirty_bars = false;
            self.bars_redraw();
            let _ = self.conn.flush();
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
    let px = (13.0 * scale).round().max(8.0);
    let text = Text::new(FONT, px)?;
    let theme = Theme::by_name(&cfg.theme);

    if !cfg.top && !cfg.bottom {
        return Err("both bars are disabled".into());
    }
    // A window nobody sees: owner of the single instance selection and target
    // of the events the panel sends to itself. The bars come and go.
    let tick_win = conn.generate_id()?;
    conn.create_window(
        0,
        tick_win,
        screen.root,
        -10,
        -10,
        1,
        1,
        0,
        WindowClass::INPUT_ONLY,
        0,
        &CreateWindowAux::new().override_redirect(1u32),
    )?;
    conn.set_selection_owner(tick_win, atoms.KYANITE_PANEL, 0u32)?;
    let has_shape = conn
        .extension_information(x11rb::protocol::shape::X11_EXTENSION_NAME)?
        .is_some();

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
        surfs: Vec::new(),
        cache: themes::Cache::default(),
        has_shape,
        fan: false,
        tasks: Vec::new(),
        watched: HashSet::new(),
        active: 0,
        cur_desk: 0,
        n_desk: 1,
        now: Now::default(),
        user: user_name(),
        cfg: cfg.clone(),
        menus: Vec::new(),
        catcher: 0,
        unmanaged: or,
        esc: find_keycode(&conn, &setup, 0xff1b),
        showing: false,
        dirty_bars: true,
        dirty_geom: false,
        desk: None,
        dirty_desk: false,
        root_pm: 0,
        pm_size: (0, 0),
        pins: Vec::new(),
        pin_list: Vec::new(),
        pin_file: format!("{}/pinned", crate::util::config_dir()),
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
    panel.bars_sync();
    panel.desk_init();
    panel.update();
    klog!(
        "[Panel] started: screen {}x{}, theme {}, bars {}",
        sw,
        sh,
        panel.theme_id(),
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
