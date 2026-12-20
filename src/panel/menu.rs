//! Popup menus, button handling and window management actions of the panel.
//!
//! Menus are override-redirect windows. A full-screen InputOnly "catcher"
//! window below them closes the menus when clicked, and a keyboard grab on it
//! lets Escape close them as well.

use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;

use super::{Hit, HitKind, Panel};
use crate::apps;
use crate::menus::{self, Act, MItem, TaskAct};
use crate::popup::{PopHit, Popup};
use crate::xfmt;

pub(super) enum Place {
    /// Top-left corner at (x, y): menus of the top bar.
    Down,
    /// Bottom-left corner at (x, y): menus of the bottom bar.
    Up,
    /// Submenu: x is the parent's right edge, left_x its left edge.
    Right { left_x: i32 },
}

impl Panel {
    // --------------------------------------------------------
    // Drawing
    // --------------------------------------------------------

    pub(super) fn expose(&mut self, win: u32) {
        if let Some(b) = self.top.as_ref() {
            if b.win == win {
                super::present(&self.conn, b, self.fmt);
                return;
            }
        }
        if let Some(b) = self.bottom.as_ref() {
            if b.win == win {
                super::present(&self.conn, b, self.fmt);
                return;
            }
        }
        if let Some(p) = self.menus.iter().find(|p| p.win == win) {
            xfmt::upload(
                &self.conn,
                p.win,
                p.gc,
                p.w as usize,
                p.h as usize,
                &p.cv.buf,
                self.fmt,
            );
        }
    }

    fn redraw_menus(&mut self) {
        for i in 0..self.menus.len() {
            self.menus[i].draw(&self.theme, &mut self.text);
            let p = &self.menus[i];
            xfmt::upload(
                &self.conn,
                p.win,
                p.gc,
                p.w as usize,
                p.h as usize,
                &p.cv.buf,
                self.fmt,
            );
        }
    }

    // --------------------------------------------------------
    // Opening / closing
    // --------------------------------------------------------

    pub(super) fn close_levels(&mut self, level: usize) {
        while self.menus.len() > level {
            if let Some(p) = self.menus.pop() {
                let _ = self.conn.destroy_window(p.win);
                let _ = self.conn.free_gc(p.gc);
            }
        }
        if level > 0 {
            if let Some(p) = self.menus.get_mut(level - 1) {
                p.sub_row = None;
            }
        }
        if self.menus.is_empty() && self.catcher != 0 {
            let _ = self.conn.ungrab_keyboard(0u32);
            let _ = self.conn.destroy_window(self.catcher);
            self.catcher = 0;
        }
        let _ = self.conn.flush();
    }

    pub(super) fn close_menus(&mut self) {
        self.close_levels(0);
    }

    pub(super) fn popup_open(&mut self, items: Vec<MItem>, level: usize, x: i32, y: i32, place: Place) {
        self.close_levels(level);
        if items.is_empty() {
            return;
        }
        let bar_h = self.bar_h as i32;
        let sw = self.sw as i32;
        let sh = self.sh as i32;
        let top_limit = if self.top.is_some() { bar_h } else { 0 };
        let bottom_limit = if self.bottom.is_some() { sh - bar_h } else { sh };

        let mut p = Popup::new(items, &mut self.text, self.scale, bottom_limit - top_limit - 4);
        let (w, h) = (p.w as i32, p.h as i32);
        let (mut px, mut py) = match place {
            Place::Down => (x, y),
            Place::Up => (x, y - h),
            Place::Right { left_x } => (
                if x + w > sw { left_x - w + 2 } else { x - 2 },
                y,
            ),
        };
        if px + w > sw {
            px = sw - w;
        }
        if px < 0 {
            px = 0;
        }
        if py + h > bottom_limit {
            py = bottom_limit - h;
        }
        if py < top_limit {
            py = top_limit;
        }

        // Click catcher (below the popups) + keyboard grab for Escape.
        if self.catcher == 0 {
            if let Ok(c) = self.conn.generate_id() {
                let aux = CreateWindowAux::new()
                    .override_redirect(1u32)
                    .event_mask(EventMask::BUTTON_PRESS | EventMask::KEY_PRESS);
                let _ = self.conn.create_window(
                    0,
                    c,
                    self.root,
                    0,
                    0,
                    self.sw,
                    self.sh,
                    0,
                    WindowClass::INPUT_ONLY,
                    0,
                    &aux,
                );
                let _ = self.conn.map_window(c);
                let _ = self
                    .conn
                    .grab_keyboard(false, c, 0u32, GrabMode::ASYNC, GrabMode::ASYNC);
                self.catcher = c;
            }
        }

        let win = match self.conn.generate_id() {
            Ok(v) => v,
            Err(_) => return,
        };
        let gc = match self.conn.generate_id() {
            Ok(v) => v,
            Err(_) => return,
        };
        let aux = CreateWindowAux::new()
            .override_redirect(1u32)
            .background_pixel(0)
            .event_mask(
                EventMask::EXPOSURE
                    | EventMask::BUTTON_PRESS
                    | EventMask::POINTER_MOTION
                    | EventMask::LEAVE_WINDOW,
            );
        let _ = self.conn.create_window(
            0,
            win,
            self.root,
            px as i16,
            py as i16,
            w as u16,
            h as u16,
            0,
            WindowClass::INPUT_OUTPUT,
            0,
            &aux,
        );
        let _ = self.conn.create_gc(gc, win, &CreateGCAux::new());
        let _ = self.conn.map_window(win);
        p.win = win;
        p.gc = gc;
        p.x = px;
        p.y = py;
        self.menus.push(p);
        self.redraw_menus();
        let _ = self.conn.flush();
    }

    fn open_submenu_or_close(&mut self, l: usize, i: usize) {
        let sub = self.menus[l].items[i].sub.clone();
        if sub.is_empty() {
            self.close_levels(l + 1);
            return;
        }
        if self.menus.len() > l + 1 && self.menus[l].sub_row == Some(i) {
            return; // already open
        }
        let ry = self.menus[l].row_y(i).unwrap_or(0);
        let (px, py, pw) = (self.menus[l].x, self.menus[l].y, self.menus[l].w as i32);
        self.popup_open(sub, l + 1, px + pw, py + ry, Place::Right { left_x: px });
        self.menus[l].sub_row = Some(i);
    }

    fn open_bar_menu(&mut self, kind: HitKind, hit: Hit, is_top: bool) {
        let items = match kind {
            HitKind::Menu(0) => menus::main_menu(&self.cfg),
            HitKind::Pinned(i) => match self.pins.get(i) {
                Some(p) => menus::pin_menu(&p.path, i > 0, i + 1 < self.pins.len()),
                None => return,
            },
            HitKind::Window(id) => match self.tasks.iter().find(|t| t.id == id) {
                Some(t) => menus::task_menu(id, t.hidden, t.maximized, self.n_desk, self.cur_desk),
                None => return,
            },
            _ => return,
        };
        if is_top {
            self.popup_open(items, 0, hit.x, self.bar_h as i32, Place::Down);
        } else {
            self.popup_open(items, 0, hit.x, self.sh as i32 - self.bar_h as i32, Place::Up);
        }
    }

    // --------------------------------------------------------
    // Mouse
    // --------------------------------------------------------

    /// Returns true if `win` is a popup (event consumed).
    pub(super) fn menu_motion(&mut self, win: u32, y: i32) -> bool {
        let l = match self.menus.iter().position(|p| p.win == win) {
            Some(l) => l,
            None => return false,
        };
        match self.menus[l].hit(y) {
            PopHit::Item(i) => {
                if self.menus[l].hover != Some(i) {
                    self.menus[l].hover = Some(i);
                    self.open_submenu_or_close(l, i);
                    self.redraw_menus();
                }
            }
            _ => {
                if self.menus[l].hover.is_some() {
                    self.menus[l].hover = None;
                    self.redraw_menus();
                }
            }
        }
        true
    }

    pub(super) fn menu_leave(&mut self, win: u32) -> bool {
        match self.menus.iter().position(|p| p.win == win) {
            Some(l) => {
                if self.menus[l].hover.is_some() {
                    self.menus[l].hover = None;
                    self.redraw_menus();
                }
                true
            }
            None => false,
        }
    }

    pub(super) fn on_press(&mut self, win: u32, x: i32, y: i32, button: u8) {
        if self.catcher != 0 && win == self.catcher {
            self.close_menus();
            return;
        }
        if let Some(l) = self.menus.iter().position(|p| p.win == win) {
            self.menu_button(l, y, button);
            return;
        }
        if self.prompt.as_ref().map_or(false, |p| p.win == win) {
            self.prompt_press(x, y);
            return;
        }
        if self.is_files(win) {
            self.files_press(x, y, button);
            return;
        }
        if self.is_store(win) {
            self.store_press(x, y, button);
            return;
        }
        if self.is_desk(win) {
            self.desk_press(x, y, button);
            return;
        }
        self.bar_press(win, x, button);
    }

    fn menu_scroll(&mut self, l: usize, delta: i32) {
        self.close_levels(l + 1);
        self.menus[l].scroll_by(delta);
        self.redraw_menus();
    }

    fn menu_button(&mut self, l: usize, y: i32, button: u8) {
        match button {
            4 => self.menu_scroll(l, -1),
            5 => self.menu_scroll(l, 1),
            1 => match self.menus[l].hit(y) {
                PopHit::ScrollUp => self.menu_scroll(l, -1),
                PopHit::ScrollDown => self.menu_scroll(l, 1),
                PopHit::Item(i) => {
                    if !self.menus[l].items[i].sub.is_empty() {
                        self.open_submenu_or_close(l, i);
                        self.redraw_menus();
                    } else {
                        let act = self.menus[l].items[i].act.clone();
                        self.close_menus();
                        self.run_act(act);
                    }
                }
                PopHit::Nothing => {}
            },
            // Right click on an entry that has its own menu (Add to desktop, ...).
            3 => {
                if let PopHit::Item(i) = self.menus[l].hit(y) {
                    let ctx = self.menus[l].items[i].ctx.clone();
                    if !ctx.is_empty() {
                        let ry = self.menus[l].row_y(i).unwrap_or(0);
                        let (px, py, pw) =
                            (self.menus[l].x, self.menus[l].y, self.menus[l].w as i32);
                        self.popup_open(ctx, l + 1, px + pw, py + ry, Place::Right { left_x: px });
                        self.menus[l].sub_row = Some(i);
                        self.redraw_menus();
                    }
                }
            }
            _ => {}
        }
    }

    pub(super) fn cycle_desktop(&mut self, prev: bool) {
        let n = self.n_desk.max(1);
        let to = if prev {
            (self.cur_desk + n - 1) % n
        } else {
            (self.cur_desk + 1) % n
        };
        self.send_root_msg(self.root, self.atoms._NET_CURRENT_DESKTOP, [to, 0, 0, 0, 0]);
    }

    fn bar_press(&mut self, win: u32, x: i32, button: u8) {
        let mut found: Option<(Option<Hit>, bool)> = None;
        if let Some(b) = self.top.as_ref() {
            if b.win == win {
                found = Some((b.hit_full(x), true));
            }
        }
        if found.is_none() {
            if let Some(b) = self.bottom.as_ref() {
                if b.win == win {
                    found = Some((b.hit_full(x), false));
                }
            }
        }
        let (hit, is_top) = match found {
            Some(f) => f,
            None => return,
        };

        // Mouse wheel over the bottom bar: switch desktop.
        if button == 4 || button == 5 {
            if !is_top {
                self.cycle_desktop(button == 4);
            }
            return;
        }
        let hit = match hit {
            Some(h) => h,
            None => return,
        };

        match (hit.kind, button) {
            (HitKind::Menu(_), 1) => self.open_bar_menu(hit.kind, hit, is_top),
            (HitKind::Pinned(i), 1) => {
                if let Some(p) = self.pins.get(i) {
                    apps::spawn(&p.argv, None);
                }
            }
            (HitKind::Pinned(_), 3) => self.open_bar_menu(hit.kind, hit, is_top),
            (HitKind::ShowDesktop, 1) => {
                let v = if self.showing { 0 } else { 1 };
                self.send_root_msg(self.root, self.atoms._NET_SHOWING_DESKTOP, [v, 0, 0, 0, 0]);
            }
            (HitKind::Desktop(i), 1) => {
                self.send_root_msg(self.root, self.atoms._NET_CURRENT_DESKTOP, [i, 0, 0, 0, 0]);
            }
            (HitKind::Window(id), 1) => {
                let hidden = self
                    .tasks
                    .iter()
                    .find(|t| t.id == id)
                    .map_or(false, |t| t.hidden);
                if id == self.active && !hidden {
                    self.run_act(Act::Task(TaskAct::Minimize(id)));
                } else {
                    self.run_act(Act::Task(TaskAct::Activate(id)));
                }
            }
            (HitKind::Window(id), 2) => self.run_act(Act::Task(TaskAct::Close(id))),
            (HitKind::Window(_), 3) => self.open_bar_menu(hit.kind, hit, is_top),
            _ => {}
        }
    }

    // --------------------------------------------------------
    // Actions
    // --------------------------------------------------------

    pub(super) fn run_act(&mut self, act: Act) {
        match act {
            Act::None => {}
            Act::Run(argv, cwd) => apps::spawn(&argv, cwd.as_deref()),
            Act::Ctl(line) => crate::ctl::send(&line),
            Act::AddToDesktop(src) => self.desk_add_shortcut(&src),
            Act::DeskRemove(path) => self.desk_remove(&path),
            Act::DeskRefresh => self.desk_rescan(),
            Act::File(op) => self.file_op(op),
            Act::Store => self.store_open(),
            Act::Pin(path) => self.pin_add(&path),
            Act::Unpin(path) => self.pin_remove(&path),
            Act::PinMove(path, d) => self.pin_move(&path, d),
            Act::Task(t) => match t {
                // EWMH client messages to the root window (source = pager).
                TaskAct::Activate(id) => {
                    self.send_root_msg(id, self.atoms._NET_ACTIVE_WINDOW, [2, 0, 0, 0, 0])
                }
                // ICCCM: WM_CHANGE_STATE -> IconicState.
                TaskAct::Minimize(id) => {
                    self.send_root_msg(id, self.atoms.WM_CHANGE_STATE, [3, 0, 0, 0, 0])
                }
                TaskAct::ToggleMax(id) => self.send_root_msg(
                    id,
                    self.atoms._NET_WM_STATE,
                    [
                        2, // _NET_WM_STATE_TOGGLE
                        self.atoms._NET_WM_STATE_MAXIMIZED_HORZ,
                        self.atoms._NET_WM_STATE_MAXIMIZED_VERT,
                        2,
                        0,
                    ],
                ),
                TaskAct::Close(id) => {
                    self.send_root_msg(id, self.atoms._NET_CLOSE_WINDOW, [0, 2, 0, 0, 0])
                }
                TaskAct::MoveTo(id, d) => {
                    self.send_root_msg(id, self.atoms._NET_WM_DESKTOP, [d, 2, 0, 0, 0])
                }
            },
        }
    }
}
