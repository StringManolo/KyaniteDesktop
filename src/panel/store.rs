//! The Kyanite Store window: a normal managed top-level window of the panel
//! process (like the file manager). Installs run in background threads
//! (`store/installer.rs`) that wake the panel with a client message whenever
//! something changes, so the window only redraws when it has to.

use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::wrapper::ConnectionExt as _;

use super::Panel;
use crate::apps;
use crate::store::catalog::ENTRIES;
use crate::store::installer::{self, Mode};
use crate::store::sizes::Index;
use crate::store::{Hit, Store};
use crate::textedit as te;
use crate::xfmt;

/// Milliseconds per animation frame of the spinner.
const FRAME_MS: u64 = 80;

/// Events of the store window. Clicks and drags end on the release, so whoever
/// selects events on this window again (the taskbar does) must use this mask.
pub(super) fn store_event_mask() -> EventMask {
    super::files::files_event_mask() | EventMask::BUTTON_RELEASE
}

impl Panel {
    pub(super) fn is_store(&self, win: u32) -> bool {
        self.store.as_ref().map_or(false, |s| s.win == win)
    }

    fn store_set_title(&self) {
        if let Some(s) = self.store.as_ref() {
            let title = "Kyanite Store";
            let _ = self.conn.change_property8(
                PropMode::REPLACE,
                s.win,
                AtomEnum::WM_NAME,
                AtomEnum::STRING,
                title.as_bytes(),
            );
            let _ = self.conn.change_property8(
                PropMode::REPLACE,
                s.win,
                self.atoms._NET_WM_NAME,
                self.atoms.UTF8_STRING,
                title.as_bytes(),
            );
        }
    }

    /// Open the store (or bring it to the front when it is open).
    pub(super) fn store_open(&mut self) {
        if let Some(win) = self.store.as_ref().map(|s| s.win) {
            if let Some(s) = self.store.as_mut() {
                s.rescan();
            }
            self.store_redraw();
            self.send_root_msg(win, self.atoms._NET_ACTIVE_WINDOW, [2, 0, 0, 0, 0]);
            return;
        }
        let win = match self.conn.generate_id() {
            Ok(v) => v,
            Err(_) => return,
        };
        let gc = match self.conn.generate_id() {
            Ok(v) => v,
            Err(_) => return,
        };
        let max_w = self.sw as i32;
        let max_h = self.sh as i32 - 2 * self.bar_h as i32;
        let w = ((780.0 * self.scale).round() as i32).min(max_w).max(200);
        // upright (portrait) screens: all the height there is
        let want_h = if max_w < max_h { max_h } else { (520.0 * self.scale).round() as i32 };
        let h = want_h.min(max_h).max(160);
        let aux = CreateWindowAux::new()
            .background_pixel(crate::store::background(&self.cfg.theme))
            .event_mask(store_event_mask());
        let _ = self.conn.create_window(
            0,
            win,
            self.root,
            0,
            0,
            w as u16,
            h as u16,
            0,
            WindowClass::INPUT_OUTPUT,
            0,
            &aux,
        );
        let _ = self.conn.change_property8(
            PropMode::REPLACE,
            win,
            AtomEnum::WM_CLASS,
            AtomEnum::STRING,
            b"kyanite-store\0Kyanite-Store\0",
        );
        let _ = self.conn.change_property32(
            PropMode::REPLACE,
            win,
            self.atoms.WM_PROTOCOLS,
            AtomEnum::ATOM,
            &[self.atoms.WM_DELETE_WINDOW],
        );
        let _ = self.conn.create_gc(gc, win, &CreateGCAux::new());
        let mut store = Store::new(win, gc, self.scale, w, h, self.cfg.desktop_icons);
        store.set_theme(&self.cfg.theme);
        self.store = Some(store);
        self.store_note_running();
        self.store_set_title();
        let _ = self.conn.map_window(win);
        let _ = self.conn.flush();
        self.store_redraw();
        self.store_ensure_ticker();
        self.store_load_sizes();
    }

    /// Remember which installs are running, so the end of one is noticed.
    fn store_note_running(&mut self) {
        let snap = installer::snapshot(&self.store_jobs);
        if let Some(s) = self.store.as_mut() {
            s.was_running = snap
                .iter()
                .filter(|(_, st)| installer::is_active(st))
                .map(|(id, _)| *id)
                .collect();
        }
    }

    pub(super) fn store_redraw(&mut self) {
        let jobs = installer::snapshot(&self.store_jobs);
        if let Some(mut s) = self.store.take() {
            s.render(&self.theme, &mut self.text, &jobs);
            xfmt::upload(
                &self.conn,
                s.win,
                s.gc,
                s.w as usize,
                s.h as usize,
                &s.cv.buf,
                self.fmt,
            );
            self.store = Some(s);
        }
    }

    /// An install changed (or the spinner must turn): see `store_notifier`.
    pub(super) fn store_changed(&mut self) {
        let snap = installer::snapshot(&self.store_jobs);
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let mut finished = false;
        if let Some(s) = self.store.as_mut() {
            let running: HashSet<&'static str> = snap
                .iter()
                .filter(|(_, st)| installer::is_active(st))
                .map(|(id, _)| *id)
                .collect();
            finished = s.was_running.iter().any(|id| !running.contains(id));
            s.was_running = running;
            s.frame = ((now_ms / FRAME_MS) % 12) as u32;
            if finished {
                s.rescan();
            }
        }
        if finished {
            // a new launcher may have appeared: the Applications menu reads the folders every time it opens
            klog!("[Store] an install finished");
            self.store_load_sizes();
        }
        self.store_redraw();
    }

    /// Sends the events that keep the spinner turning while something installs.
    fn store_ensure_ticker(&mut self) {
        if !installer::any_running(&self.store_jobs) || self.store_tick.swap(true, Ordering::SeqCst) {
            return;
        }
        let conn = Arc::clone(&self.conn);
        let (win, atom) = (self.tick_win, self.atoms.KYANITE_STORE_CHANGED);
        let jobs = Arc::clone(&self.store_jobs);
        let flag = Arc::clone(&self.store_tick);
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(FRAME_MS));
            let ev = ClientMessageEvent::new(32, win, atom, [0u32; 5]);
            if conn.send_event(false, win, EventMask::NO_EVENT, ev).is_err() || conn.flush().is_err() {
                flag.store(false, Ordering::SeqCst);
                break;
            }
            if !installer::any_running(&jobs) {
                flag.store(false, Ordering::SeqCst);
                // an install may have started right now: keep going if nobody else took over
                if installer::any_running(&jobs) && !flag.swap(true, Ordering::SeqCst) {
                    continue;
                }
                break;
            }
        });
    }

    fn store_notifier(&self) -> installer::Notify {
        let conn = Arc::clone(&self.conn);
        let (win, atom) = (self.tick_win, self.atoms.KYANITE_STORE_CHANGED);
        Arc::new(move || {
            let ev = ClientMessageEvent::new(32, win, atom, [0u32; 5]);
            let _ = conn.send_event(false, win, EventMask::NO_EVENT, ev);
            let _ = conn.flush();
        })
    }

    fn store_run(&mut self, ei: usize, mode: Mode) {
        let backend = match self.store.as_ref().and_then(|s| s.backend) {
            Some(b) => b,
            None => return,
        };
        let entry = match ENTRIES.get(ei) {
            Some(e) => e,
            None => return,
        };
        if mode == Mode::Install && entry.available(Some(backend)).is_err() {
            return;
        }
        let notify = self.store_notifier();
        installer::start(entry, backend, mode, &self.store_jobs, notify);
        self.store_note_running();
        self.store_ensure_ticker();
        self.store_redraw();
    }

    fn store_open_app(&mut self, ei: usize) {
        let path = match self.store.as_ref().and_then(|s| s.status.get(ei)).and_then(|s| s.desktop.clone()) {
            Some(p) => p,
            None => return,
        };
        match apps::parse(Path::new(&path)) {
            Some(app) => apps::spawn(&app.command(&self.cfg.terminal), None),
            None => klog!("[Store] cannot read {}", path),
        }
    }

    // --------------------------------------------------------
    // Window events
    // --------------------------------------------------------

    pub(super) fn store_closed(&mut self) {
        if let Some(s) = self.store.take() {
            let _ = self.conn.free_gc(s.gc);
            let _ = self.conn.flush();
        }
    }

    pub(super) fn store_delete_request(&mut self) {
        if let Some(win) = self.store.as_ref().map(|s| s.win) {
            let _ = self.conn.destroy_window(win);
            let _ = self.conn.flush();
            self.store_closed();
        }
    }

    pub(super) fn store_configure(&mut self, w: i32, h: i32) {
        let same = self.store.as_ref().map_or(true, |s| s.w == w && s.h == h);
        if same {
            return;
        }
        if let Some(s) = self.store.as_mut() {
            s.resize(w, h);
        }
        self.store_redraw();
    }

    /// The screen changed (the phone was turned): the window must still fit in it.
    pub(super) fn store_screen_resized(&mut self) {
        let Some(win) = self.store.as_ref().map(|s| s.win) else { return };
        let max_w = self.sw as i32;
        let max_h = self.sh as i32 - 2 * self.bar_h as i32;
        let w = ((780.0 * self.scale).round() as i32).min(max_w).max(200);
        let want_h = if max_w < max_h { max_h } else { (520.0 * self.scale).round() as i32 };
        let h = want_h.min(max_h).max(160);
        let aux = ConfigureWindowAux::new().x(0).y(self.bar_h as i32).width(w as u32).height(h as u32);
        let _ = self.conn.configure_window(win, &aux);
        let _ = self.conn.flush();
    }

    /// Window got the focus: apps may have been installed from a terminal.
    pub(super) fn store_focus(&mut self) {
        if let Some(s) = self.store.as_mut() {
            s.rescan();
        }
        self.store_redraw();
    }

    pub(super) fn store_release(&mut self, x: i32, y: i32, button: u8) {
        if button != 1 {
            return;
        }
        if let Some(hit) = self.store.as_mut().and_then(|s| s.release(x, y)) {
            self.store_click(hit);
        }
    }

    /// Two clicks: the restart closes the open apps. Ignored while something is
    /// being installed.
    fn store_update_desktop(&mut self) {
        let busy = self.store_jobs.lock().map_or(true, |g| g.values().any(installer::is_active));
        let Some(s) = self.store.as_mut() else { return };
        if busy {
            s.confirm_desktop = false;
        } else if s.confirm_desktop {
            klog!("[Store] restarting to update the desktop");
            std::process::exit(crate::store::RESTART_FOR_UPDATE);
        } else {
            s.confirm_desktop = true;
        }
        s.dirty = true;
    }

    fn store_update_all(&mut self) {
        let (backend, apps) = match self.store.as_ref() {
            Some(s) => match s.backend {
                Some(b) => (b, s.to_refresh()),
                None => return,
            },
            None => return,
        };
        installer::start_system_update(backend, &self.store_jobs, self.store_notifier());
        for ei in apps {
            self.store_run(ei, Mode::Install);
        }
        self.store_note_running();
        self.store_ensure_ticker();
        self.store_redraw();
    }

    pub(super) fn store_motion(&mut self, x: i32, y: i32, held: bool) {
        if let Some(s) = self.store.as_mut() {
            s.motion(x, y, held);
        }
    }

    pub(super) fn store_leave(&mut self) {
        let changed = match self.store.as_mut() {
            Some(s) => {
                let c = s.hover.is_some();
                s.hover = None;
                c
            }
            None => false,
        };
        if changed {
            self.store_redraw();
        }
    }

    pub(super) fn store_press(&mut self, x: i32, y: i32, button: u8) {
        if let Some(s) = self.store.as_mut() {
            match button {
                1 => s.press(x, y),
                4 | 5 => s.wheel(x, y, if button == 4 { -1 } else { 1 }),
                _ => {}
            }
        }
    }

    /// A click: the button was pressed and released on the same spot.
    fn store_click(&mut self, hit: Hit) {
        // Uninstall asks for a second click; any other click cancels it.
        let mut was_confirm = None;
        if let Some(s) = self.store.as_mut() {
            if hit != Hit::UpdateDesktop {
                s.confirm_desktop = false;
            }
            // the other actions stay open only while they are being used
            if !matches!(hit, Hit::Uninstall(_) | Hit::More(_) | Hit::Thumb | Hit::Track(_)) {
                s.more = None;
            }
            if !matches!(hit, Hit::Uninstall(_)) {
                s.confirm = None;
            } else {
                was_confirm = s.confirm;
            }
        }
        match hit {
            Hit::Tab(i) => {
                if let Some(s) = self.store.as_mut() {
                    s.select_tab(i);
                }
            }
            Hit::Install(ei) => {
                self.store_started = Some((ei, std::time::Instant::now()));
                self.store_run(ei, Mode::Install);
            }
            Hit::Cancel(ei) => {
                // Cancel appears where Install was: a double tap must not cancel
                let double = self
                    .store_started
                    .map_or(false, |(i, t)| i == ei && t.elapsed() < Duration::from_millis(700));
                if let (false, Some(e)) = (double, ENTRIES.get(ei)) {
                    installer::cancel(e.id);
                }
            }
            Hit::Uninstall(ei) => {
                if let Some(s) = self.store.as_mut() {
                    s.confirm = if was_confirm == Some(ei) { None } else { Some(ei) };
                }
                if was_confirm == Some(ei) {
                    self.store_run(ei, Mode::Uninstall);
                }
            }
            Hit::More(ei) => {
                if let Some(s) = self.store.as_mut() {
                    s.more = if s.more == Some(ei) { None } else { Some(ei) };
                }
            }
            Hit::ClearSearch => {
                if let Some(s) = self.store.as_mut() {
                    s.clear_query();
                }
            }
            Hit::Open(ei) => self.store_open_app(ei),
            Hit::Update(ei) => {
                self.store_started = Some((ei, std::time::Instant::now()));
                self.store_run(ei, Mode::Install);
            }
            Hit::UpdateAll => self.store_update_all(),
            Hit::UpdateDesktop => self.store_update_desktop(),
            Hit::TabsLeft | Hit::TabsRight => {
                if let Some(s) = self.store.as_mut() {
                    s.scroll_tabs(if hit == Hit::TabsLeft { -1 } else { 1 });
                }
            }
            Hit::Thumb | Hit::Track(_) => {}
            Hit::Desktop(ei) => {
                let path = self
                    .store
                    .as_ref()
                    .and_then(|s| s.status.get(ei))
                    .and_then(|s| s.desktop.clone());
                if let Some(p) = path {
                    self.desk_add_shortcut(&p);
                }
            }
        }
        self.store_redraw();
    }

    /// Draw what the pointer events of this batch changed.
    pub(super) fn store_flush(&mut self) {
        if self.store.as_mut().map_or(false, |s| std::mem::take(&mut s.dirty)) {
            self.store_redraw();
        }
    }

    /// Estimate the sizes away from the event loop: the package index is big.
    fn store_load_sizes(&self) {
        let (backend, sizes) = match self.store.as_ref() {
            Some(s) => match s.backend {
                Some(b) => (b, Arc::clone(&s.sizes)),
                None => return,
            },
            None => return,
        };
        let notify = self.store_notifier();
        std::thread::spawn(move || {
            let ix = Index::load(&installer::rootfs(), backend);
            let all = ENTRIES.iter().map(|e| ix.estimate(e, backend)).collect();
            if let Ok(mut g) = sizes.lock() {
                *g = all;
            }
            notify();
        });
    }

    pub(super) fn store_key(&mut self, kc: u8, state: u16) {
        let sym = self.keysym(kc, state);
        let ctrl = state & 0x4 != 0;
        let alt = state & 0x8 != 0;
        match sym {
            te::KS_ESCAPE => {
                // first Escape clears the search, the next one closes the window
                if self.store.as_ref().map_or(false, |s| !s.query.is_empty()) {
                    if let Some(s) = self.store.as_mut() {
                        s.clear_query();
                    }
                    self.store_redraw();
                } else {
                    self.store_delete_request();
                }
            }
            te::KS_F5 => {
                if let Some(s) = self.store.as_mut() {
                    s.rescan();
                }
                self.store_redraw();
            }
            te::KS_BACKSPACE => {
                if let Some(s) = self.store.as_mut() {
                    s.backspace();
                }
                self.store_redraw();
            }
            te::KS_UP | te::KS_DOWN => {
                if let Some(s) = self.store.as_mut() {
                    let d = s.page() / 2;
                    s.scroll_by(if sym == te::KS_UP { -d } else { d });
                }
                self.store_redraw();
            }
            _ => {
                if ctrl || alt {
                    return;
                }
                if let Some(c) = te::keysym_char(sym) {
                    if let Some(s) = self.store.as_mut() {
                        s.type_char(c);
                    }
                    self.store_redraw();
                }
            }
        }
    }
}
