//! Popup menus, button handling and window management actions of the panel.
//!
//! Menus are override-redirect windows. A full-screen InputOnly "catcher"
//! window below them closes the menus when clicked, and a keyboard grab on it
//! lets Escape close them as well.

use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;

use super::bars::{self, Hit, HitKind, Key};
use super::Panel;
use crate::apps;
use crate::menus::{self, Act, MItem, TaskAct};
use crate::popup::{PopHit, Popup};
use crate::xfmt;

pub(super) enum Place {
    /// Top-left corner at (x, y): menus of the top bar.
    Down,
    /// Bottom-left corner at (x, y): menus of the bottom bar.
    Up,
    /// Top-right corner at (x, y): menus of a bar on the right.
    Left,
    /// Submenu: x is the parent's right edge, left_x its left edge.
    Right { left_x: i32 },
}

impl Panel {
    // --------------------------------------------------------
    // Drawing
    // --------------------------------------------------------

    pub(super) fn expose(&mut self, win: u32) {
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
        let sw = self.sw as i32;
        let (_, work_y, _, work_h) = self.work_area();
        let (top_limit, bottom_limit) = (work_y, work_y + work_h);

        let mut p = Popup::new(items, &mut self.text, self.scale, bottom_limit - top_limit - 4);
        let (w, h) = (p.w as i32, p.h as i32);
        let (mut px, mut py) = match place {
            Place::Down => (x, y),
            Place::Up => (x, y - h),
            Place::Left => (x - w, y),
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

    /// The menu of something clicked on the bar `i`, opened away from its edge.
    fn open_bar_menu(&mut self, i: usize, hit: Hit) {
        let pin_items = |p: &Self, n: usize| {
            p.pins
                .get(n)
                .map(|pin| menus::pin_menu(&pin.path, n > 0, n + 1 < p.pins.len()))
        };
        let task_items = |p: &Self, id: u32| {
            p.tasks
                .iter()
                .find(|t| t.id == id)
                .map(|t| menus::task_menu(id, t.hidden, t.maximized, p.n_desk, p.cur_desk))
        };
        let items = match hit.kind {
            HitKind::Menu => Some(menus::main_menu(&self.cfg)),
            HitKind::Pinned(n) => pin_items(self, n),
            HitKind::Window(id) => task_items(self, id),
            // a running application: its window menu, then the pin entries
            HitKind::App(n) => {
                let win = bars::owned_windows(&self.pins, &self.tasks, n)
                    .first()
                    .map(|t| t.id);
                let mut items = win.and_then(|id| task_items(self, id)).unwrap_or_default();
                if !items.is_empty() {
                    items.push(MItem::sep());
                }
                items.extend(pin_items(self, n).unwrap_or_default());
                Some(items)
            }
            _ => None,
        };
        let Some(items) = items else { return };
        let s = self.surfs[i].spec;
        let theme = self.theme_id();
        let sh = self.sh as i32;
        if crate::looks::by_id(theme).is_some() && s.key == Key::Column {
            self.popup_open(items, 0, s.x + s.w, s.y + hit.y, Place::Down);
        } else if crate::looks::by_id(theme).is_some() && s.key == Key::Tiles {
            self.popup_open(items, 0, s.x, s.y + hit.y, Place::Left);
        } else if theme == "dojo" {
            self.popup_open(items, 0, s.x + s.w, s.y + hit.y, Place::Down);
        } else if theme == "panel" || s.key == Key::Column {
            self.popup_open(items, 0, s.x, s.y + hit.y, Place::Left);
        } else if s.y + hit.y + hit.h / 2 < sh / 2 {
            self.popup_open(items, 0, s.x + hit.x, s.y + hit.y + hit.h, Place::Down);
        } else {
            self.popup_open(items, 0, s.x + hit.x, s.y + hit.y, Place::Up);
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
        self.bar_press(win, x, y, button);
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

    fn bar_press(&mut self, win: u32, x: i32, y: i32, button: u8) {
        let Some(i) = self.surf_of(win) else { return };

        // Mouse wheel over a bar: switch desktop.
        if button == 4 || button == 5 {
            self.cycle_desktop(button == 4);
            return;
        }
        let Some(hit) = self.surfs[i].hit(x, y) else { return };

        match (hit.kind, button) {
            (HitKind::Fan, 1) => {
                self.fan = !self.fan;
                self.bars_sync();
                return;
            }
            (HitKind::Menu, 1) => self.open_bar_menu(i, hit),
            (HitKind::Pinned(n), 1) => {
                if let Some(p) = self.pins.get(n) {
                    apps::spawn(&p.argv, None);
                }
            }
            (HitKind::Pinned(_) | HitKind::App(_) | HitKind::Window(_), 3) => {
                self.open_bar_menu(i, hit)
            }
            (HitKind::App(n), 1 | 2) => {
                let wins: Vec<u32> = bars::owned_windows(&self.pins, &self.tasks, n)
                    .iter()
                    .map(|t| t.id)
                    .collect();
                let at = wins.iter().position(|&w| w == self.active);
                if wins.is_empty() {
                    if button == 1 {
                        if let Some(p) = self.pins.get(n) {
                            apps::spawn(&p.argv, None);
                        }
                    }
                } else if button == 2 {
                    let id = wins[at.unwrap_or(0)];
                    self.run_act(Act::Task(TaskAct::Close(id)));
                } else {
                    match at {
                        // several windows: go through them
                        Some(k) if wins.len() > 1 => {
                            let id = wins[(k + 1) % wins.len()];
                            self.run_act(Act::Task(TaskAct::Activate(id)));
                        }
                        Some(k) => self.toggle_window(wins[k]),
                        None => self.run_act(Act::Task(TaskAct::Activate(wins[0]))),
                    }
                }
            }
            (HitKind::ShowDesktop, 1) => {
                let v = if self.showing { 0 } else { 1 };
                self.send_root_msg(self.root, self.atoms._NET_SHOWING_DESKTOP, [v, 0, 0, 0, 0]);
            }
            (HitKind::Desktop(n), 1) => {
                self.send_root_msg(self.root, self.atoms._NET_CURRENT_DESKTOP, [n, 0, 0, 0, 0]);
            }
            (HitKind::NextDesktop, 1) => self.cycle_desktop(false),
            (HitKind::Window(id), 1) => self.toggle_window(id),
            (HitKind::Window(id), 2) => self.run_act(Act::Task(TaskAct::Close(id))),
            _ => {}
        }
        // whatever was picked from the fan, it has done its job
        if button == 1 && hit.kind != HitKind::Menu {
            self.fan_close();
        }
    }

    /// Minimize the active window, bring any other one forward.
    fn toggle_window(&mut self, id: u32) {
        let hidden = self.tasks.iter().find(|t| t.id == id).map_or(false, |t| t.hidden);
        if id == self.active && !hidden {
            self.run_act(Act::Task(TaskAct::Minimize(id)));
        } else {
            self.run_act(Act::Task(TaskAct::Activate(id)));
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
