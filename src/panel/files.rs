//! The built-in file manager window and the file operations (shared with the
//! desktop). The window is a normal managed top-level window of the panel
//! process: openbox decorates, moves and lists it in the taskbar.

use std::sync::Arc;
use std::time::{Duration, Instant};

use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::wrapper::ConnectionExt as _;

use super::menu::Place;
use super::Panel;
use crate::apps;
use crate::desk::Kind;
use crate::fileops;
use crate::files::{Files, Tb};
use crate::menus::{Act, FileOp, MItem};
use super::prompt::PromptKind;
use crate::textedit as te;
use crate::util;
use crate::xfmt;

/// Events of the file manager window. The taskbar code also selects
/// PROPERTY_CHANGE on every client window, including this one; selecting
/// events again replaces the mask of this connection, so it must use this too.
pub(super) fn files_event_mask() -> EventMask {
    EventMask::EXPOSURE
        | EventMask::BUTTON_PRESS
        | EventMask::POINTER_MOTION
        | EventMask::LEAVE_WINDOW
        | EventMask::KEY_PRESS
        | EventMask::STRUCTURE_NOTIFY
        | EventMask::FOCUS_CHANGE
}

/// `$XDG_DATA_HOME` or `~/.local/share` (where the trash lives).
pub(super) fn data_home() -> String {
    match std::env::var("XDG_DATA_HOME") {
        Ok(d) if d.starts_with('/') => d,
        _ => format!("{}/.local/share", util::home()),
    }
}

fn norm_dir(d: &str) -> String {
    let t = d.trim_end_matches('/');
    if t.is_empty() {
        "/".to_string()
    } else {
        t.to_string()
    }
}

impl Panel {
    pub(super) fn is_files(&self, win: u32) -> bool {
        self.files.as_ref().map_or(false, |f| f.win == win)
    }

    fn trash_dir(&self) -> String {
        fileops::trash_files_dir(&data_home())
    }

    // --------------------------------------------------------
    // Keyboard
    // --------------------------------------------------------

    pub(super) fn load_keymap(&mut self) {
        let (min, max) = {
            let s = self.conn.setup();
            (s.min_keycode, s.max_keycode)
        };
        let reply = self
            .conn
            .get_keyboard_mapping(min, max - min + 1)
            .ok()
            .and_then(|c| c.reply().ok());
        if let Some(r) = reply {
            self.kc_min = min;
            self.kc_per = r.keysyms_per_keycode;
            self.keymap = r.keysyms;
        }
    }

    /// Keysym of a key press: Shift and AltGr (Mod5) select the column.
    pub(super) fn keysym(&self, kc: u8, state: u16) -> u32 {
        let per = self.kc_per as usize;
        if per == 0 {
            return 0;
        }
        let base = kc.saturating_sub(self.kc_min) as usize * per;
        let shift = (state & 0x1 != 0) as usize;
        let col = if state & 0x80 != 0 && per > 4 {
            4 + shift
        } else {
            shift
        };
        let get = |c: usize| self.keymap.get(base + c).copied().unwrap_or(0);
        let s = get(col);
        if s == 0 {
            get(0)
        } else {
            s
        }
    }

    pub(super) fn on_key(&mut self, win: u32, kc: u8, state: u16) {
        if self.prompt.as_ref().map_or(false, |p| p.win == win) {
            self.prompt_key(kc, state);
        } else if self.is_files(win) {
            self.files_key(kc, state);
        } else if self.is_store(win) {
            self.store_key(kc, state);
        } else if self.catcher != 0 && kc == self.esc {
            self.close_menus();
        }
    }

    fn files_key(&mut self, kc: u8, state: u16) {
        let sym = self.keysym(kc, state);
        let ctrl = state & 0x4 != 0;
        let alt = state & 0x8 != 0;
        let (dir, sel, cols, trash) = match self.files.as_ref() {
            Some(f) => (
                f.dir.clone(),
                f.sel.and_then(|i| f.items.get(i)).map(|it| it.path.clone()),
                f.cols() as usize,
                f.dir == self.trash_dir(),
            ),
            None => return,
        };
        if alt {
            match sym {
                te::KS_LEFT => self.files_back(),
                te::KS_UP => self.files_up(),
                _ => {}
            }
            return;
        }
        if ctrl {
            match te::keysym_char(sym).map(|c| c.to_ascii_lowercase()) {
                Some('c') => {
                    if let Some(p) = sel {
                        self.file_op(FileOp::Copy(p));
                    }
                }
                Some('x') => {
                    if let Some(p) = sel {
                        self.file_op(FileOp::Cut(p));
                    }
                }
                Some('v') if !trash => self.file_op(FileOp::Paste(dir)),
                Some('h') => self.file_op(FileOp::ToggleHidden),
                Some('n') if !trash => self.file_op(FileOp::NewFolder(dir)),
                _ => {}
            }
            return;
        }
        match sym {
            te::KS_BACKSPACE => self.files_up(),
            te::KS_F5 => self.files_rescan(),
            te::KS_F2 => {
                if let (Some(p), false) = (sel, trash) {
                    self.file_op(FileOp::Rename(p));
                }
            }
            te::KS_DELETE => {
                if let (Some(p), false) = (sel, trash) {
                    self.file_op(FileOp::Trash(p));
                }
            }
            te::KS_RETURN | te::KS_KP_ENTER => {
                if let Some(i) = self.files.as_ref().and_then(|f| f.sel) {
                    self.files_open_item(i);
                }
            }
            te::KS_LEFT | te::KS_RIGHT | te::KS_UP | te::KS_DOWN => {
                let step = match sym {
                    te::KS_LEFT => -1,
                    te::KS_RIGHT => 1,
                    te::KS_UP => -(cols as i32),
                    _ => cols as i32,
                };
                if let Some(f) = self.files.as_mut() {
                    if f.items.is_empty() {
                        return;
                    }
                    let n = match f.sel {
                        Some(i) => (i as i32 + step).clamp(0, f.items.len() as i32 - 1) as usize,
                        None => 0,
                    };
                    f.sel = Some(n);
                    f.ensure_visible(n);
                }
                self.files_redraw();
            }
            _ => {}
        }
    }

    // --------------------------------------------------------
    // Window
    // --------------------------------------------------------

    fn files_set_title(&self) {
        let f = match self.files.as_ref() {
            Some(f) => f,
            None => return,
        };
        let name = if f.dir == self.trash_dir() {
            "Trash".to_string()
        } else if f.dir == "/" {
            "/".to_string()
        } else {
            fileops::file_name(&f.dir)
        };
        let title = format!("{} - Files", name);
        let _ = self.conn.change_property8(
            PropMode::REPLACE,
            f.win,
            AtomEnum::WM_NAME,
            AtomEnum::STRING,
            title.as_bytes(),
        );
        let _ = self.conn.change_property8(
            PropMode::REPLACE,
            f.win,
            self.atoms._NET_WM_NAME,
            self.atoms.UTF8_STRING,
            title.as_bytes(),
        );
    }

    /// Open the file manager on `dir` (reuses the window if it is open).
    pub(super) fn files_open(&mut self, dir: &str) {
        let dir = norm_dir(dir);
        if self.files.is_some() {
            self.files_go(&dir, true);
            if let Some(win) = self.files.as_ref().map(|f| f.win) {
                self.send_root_msg(win, self.atoms._NET_ACTIVE_WINDOW, [2, 0, 0, 0, 0]);
            }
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
        let w = (760.0 * self.scale).round() as i32;
        let h = (500.0 * self.scale).round() as i32;
        let aux = CreateWindowAux::new()
            .background_pixel(self.theme.menu_bg)
            .event_mask(files_event_mask());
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
            b"kyanite-files\0Kyanite-Files\0",
        );
        let _ = self.conn.change_property32(
            PropMode::REPLACE,
            win,
            self.atoms.WM_PROTOCOLS,
            AtomEnum::ATOM,
            &[self.atoms.WM_DELETE_WINDOW],
        );
        let _ = self.conn.create_gc(gc, win, &CreateGCAux::new());
        let mut f = Files::new(win, gc, dir, self.scale, w, h);
        f.rescan(&self.cfg.terminal);
        self.files = Some(f);
        self.files_set_title();
        let _ = self.conn.map_window(win);
        let _ = self.conn.flush();
        self.files_redraw();
    }

    pub(super) fn files_redraw(&mut self) {
        if let Some(mut f) = self.files.take() {
            let trash = f.dir == self.trash_dir();
            f.render(&self.theme, &mut self.text, trash);
            xfmt::upload(
                &self.conn,
                f.win,
                f.gc,
                f.w as usize,
                f.h as usize,
                &f.cv.buf,
                self.fmt,
            );
            self.files = Some(f);
        }
    }

    pub(super) fn files_rescan(&mut self) {
        let gone = match self.files.as_ref() {
            Some(f) => !std::path::Path::new(&f.dir).is_dir(),
            None => return,
        };
        if gone {
            let dir = if f_is_trash_missing(self) {
                // the trash folder does not exist until something is trashed
                self.trash_dir()
            } else {
                util::home()
            };
            if let Some(f) = self.files.as_mut() {
                f.dir = dir;
                f.sel = None;
            }
            self.files_set_title();
        }
        if let Some(f) = self.files.as_mut() {
            f.rescan(&self.cfg.terminal);
        }
        self.files_redraw();
    }

    fn files_go(&mut self, dir: &str, push: bool) {
        let dir = norm_dir(dir);
        let is_trash = dir == self.trash_dir();
        if is_trash {
            let _ = std::fs::create_dir_all(&dir);
        }
        if !std::path::Path::new(&dir).is_dir() {
            klog!("[Files] not a folder: {}", dir);
            return;
        }
        if let Some(f) = self.files.as_mut() {
            if push && f.dir != dir {
                let old = f.dir.clone();
                f.back.push(old);
                if f.back.len() > 100 {
                    f.back.remove(0);
                }
            }
            f.dir = dir;
            f.scroll = 0;
            f.sel = None;
            f.hover = None;
            f.last_click = None;
        }
        self.files_set_title();
        self.files_rescan();
    }

    fn files_back(&mut self) {
        let prev = self.files.as_mut().and_then(|f| f.back.pop());
        if let Some(p) = prev {
            self.files_go(&p, false);
        }
    }

    fn files_up(&mut self) {
        let up = match self.files.as_ref() {
            Some(f) if f.dir == self.trash_dir() => util::home(),
            Some(f) => fileops::parent(&f.dir),
            None => return,
        };
        self.files_go(&up, true);
    }

    fn files_open_item(&mut self, i: usize) {
        enum What {
            Dir(String),
            Run(Vec<String>),
            Nothing,
        }
        let what = match self.files.as_ref().and_then(|f| f.items.get(i)) {
            Some(it) => match &it.kind {
                Kind::Dir => What::Dir(it.path.clone()),
                Kind::Launcher(argv) => What::Run(argv.clone()),
                Kind::File => What::Run(apps::open_file_argv(&it.path, &self.cfg.terminal)),
            },
            None => What::Nothing,
        };
        match what {
            What::Dir(p) => self.files_go(&p, true),
            What::Run(argv) => apps::spawn(&argv, None),
            What::Nothing => {}
        }
    }

    pub(super) fn files_closed(&mut self) {
        if let Some(f) = self.files.take() {
            let _ = self.conn.free_gc(f.gc);
            let _ = self.conn.flush();
        }
    }

    pub(super) fn files_delete_request(&mut self) {
        if let Some(win) = self.files.as_ref().map(|f| f.win) {
            let _ = self.conn.destroy_window(win);
            let _ = self.conn.flush();
            self.files_closed();
        }
    }

    pub(super) fn files_configure(&mut self, w: i32, h: i32) {
        let same = self.files.as_ref().map_or(true, |f| f.w == w && f.h == h);
        if same {
            return;
        }
        if let Some(f) = self.files.as_mut() {
            f.resize(w, h);
        }
        self.files_redraw();
    }

    // --------------------------------------------------------
    // Mouse
    // --------------------------------------------------------

    pub(super) fn files_motion(&mut self, x: i32, y: i32) {
        let changed = match self.files.as_mut() {
            Some(f) => {
                let (h, t) = (f.item_at(x, y), f.tb_at(x, y));
                let c = h != f.hover || t != f.tb_hover;
                f.hover = h;
                f.tb_hover = t;
                c
            }
            None => false,
        };
        if changed {
            self.files_redraw();
        }
    }

    pub(super) fn files_leave(&mut self) {
        let changed = match self.files.as_mut() {
            Some(f) => {
                let c = f.hover.is_some() || f.tb_hover.is_some();
                f.hover = None;
                f.tb_hover = None;
                c
            }
            None => false,
        };
        if changed {
            self.files_redraw();
        }
    }

    pub(super) fn files_press(&mut self, x: i32, y: i32, button: u8) {
        let (hit, tb) = match self.files.as_ref() {
            Some(f) => (f.item_at(x, y), f.tb_at(x, y)),
            None => return,
        };
        match button {
            1 => {
                if let Some(t) = tb {
                    match t {
                        Tb::Back => self.files_back(),
                        Tb::Up => self.files_up(),
                        Tb::Home => self.files_go(&util::home(), true),
                        Tb::Desktop => {
                            let d = super::desktop::desk_dir(&self.cfg);
                            self.files_go(&d, true);
                        }
                        Tb::Trash => {
                            let d = self.trash_dir();
                            self.files_go(&d, true);
                        }
                    }
                    return;
                }
                let mut open = None;
                if let Some(f) = self.files.as_mut() {
                    f.sel = hit;
                    match hit {
                        Some(i) => {
                            let dbl = matches!(f.last_click,
                                Some((j, t)) if j == i && t.elapsed() < Duration::from_millis(500));
                            if dbl {
                                f.last_click = None;
                                open = Some(i);
                            } else {
                                f.last_click = Some((i, Instant::now()));
                            }
                        }
                        None => f.last_click = None,
                    }
                }
                match open {
                    Some(i) => self.files_open_item(i),
                    None => self.files_redraw(),
                }
            }
            3 => {
                if tb.is_some() || y < 0 {
                    return;
                }
                if let Some(f) = self.files.as_mut() {
                    f.sel = hit;
                }
                self.files_redraw();
                let items = self.files_menu(hit);
                let win = match self.files.as_ref() {
                    Some(f) => f.win,
                    None => return,
                };
                let (rx, ry) = self
                    .conn
                    .translate_coordinates(win, self.root, x as i16, y as i16)
                    .ok()
                    .and_then(|c| c.reply().ok())
                    .map(|r| (r.dst_x as i32, r.dst_y as i32))
                    .unwrap_or((x, y));
                self.popup_open(items, 0, rx, ry, Place::Down);
            }
            4 | 5 => {
                if let Some(f) = self.files.as_mut() {
                    let d = f.st.h / 2;
                    f.scroll_by(if button == 4 { -d } else { d });
                }
                self.files_redraw();
            }
            _ => {}
        }
    }

    fn files_menu(&self, hit: Option<usize>) -> Vec<MItem> {
        let f = match self.files.as_ref() {
            Some(f) => f,
            None => return Vec::new(),
        };
        let trash = f.dir == self.trash_dir();
        match hit {
            Some(i) => {
                let it = &f.items[i];
                let p = it.path.clone();
                if trash {
                    return vec![
                        MItem::item("Restore", Act::File(FileOp::Restore(p.clone()))),
                        MItem::sep(),
                        MItem::item("Delete permanently", Act::File(FileOp::DeleteForever(p))),
                    ];
                }
                let open = match &it.kind {
                    Kind::Dir => Act::File(FileOp::OpenDir(p.clone())),
                    Kind::Launcher(argv) => Act::Run(argv.clone(), None),
                    Kind::File => Act::Run(apps::open_file_argv(&p, &self.cfg.terminal), None),
                };
                let mut v = vec![MItem::item("Open", open)];
                if matches!(it.kind, Kind::Launcher(_)) {
                    if self.cfg.top {
                        v.push(MItem::item("Pin to panel", Act::Pin(p.clone())));
                    }
                    if self.cfg.desktop_icons {
                        v.push(MItem::item("Add to desktop", Act::AddToDesktop(p.clone())));
                    }
                }
                v.push(MItem::sep());
                v.push(MItem::item("Cut", Act::File(FileOp::Cut(p.clone()))));
                v.push(MItem::item("Copy", Act::File(FileOp::Copy(p.clone()))));
                v.push(MItem::sep());
                v.push(MItem::item("Rename", Act::File(FileOp::Rename(p.clone()))));
                v.push(MItem::item("Move to Trash", Act::File(FileOp::Trash(p))));
                v
            }
            None => {
                if trash {
                    return vec![
                        MItem::item("Empty Trash", Act::File(FileOp::EmptyTrash)),
                        MItem::item("Refresh", Act::File(FileOp::Refresh)),
                    ];
                }
                let mut v = vec![
                    MItem::item("New Folder", Act::File(FileOp::NewFolder(f.dir.clone()))),
                    MItem::item("New Text File", Act::File(FileOp::NewFile(f.dir.clone()))),
                    MItem::sep(),
                ];
                if self.clip.is_some() {
                    v.push(MItem::item("Paste", Act::File(FileOp::Paste(f.dir.clone()))));
                    v.push(MItem::sep());
                }
                v.push(MItem::item(
                    "Open terminal here",
                    Act::Run(util::split_args(&self.cfg.terminal), Some(f.dir.clone())),
                ));
                v.push(MItem::item(
                    if f.hidden {
                        "Hide hidden files"
                    } else {
                        "Show hidden files"
                    },
                    Act::File(FileOp::ToggleHidden),
                ));
                v.push(MItem::item("Refresh", Act::File(FileOp::Refresh)));
                v
            }
        }
    }

    // --------------------------------------------------------
    // Operations
    // --------------------------------------------------------

    /// Run a file operation in a thread, then tell the panel to rescan.
    pub(super) fn file_job<F>(&self, f: F)
    where
        F: FnOnce() -> Result<(), String> + Send + 'static,
    {
        let conn = Arc::clone(&self.conn);
        let win = self.tick_win;
        let atom = self.atoms.KYANITE_DESK_CHANGED;
        std::thread::spawn(move || {
            if let Err(e) = f() {
                klog!("[Files] operation failed: {}", e);
            }
            let ev = ClientMessageEvent::new(32, win, atom, [0u32; 5]);
            let _ = conn.send_event(false, win, EventMask::NO_EVENT, ev);
            let _ = conn.flush();
        });
    }

    pub(super) fn file_op(&mut self, op: FileOp) {
        match op {
            FileOp::Copy(p) => self.clip = Some((p, false)),
            FileOp::Cut(p) => self.clip = Some((p, true)),
            FileOp::Paste(dir) => {
                if let Some((src, cut)) = self.clip.clone() {
                    if cut {
                        self.clip = None;
                    }
                    self.file_job(move || fileops::paste(&src, &dir, cut).map(|_| ()));
                }
            }
            FileOp::Trash(p) => {
                let dh = data_home();
                self.file_job(move || fileops::trash(&p, &dh).map(|_| ()));
            }
            FileOp::DeleteForever(p) => {
                let dh = data_home();
                self.file_job(move || fileops::delete_forever(&p, &dh));
            }
            FileOp::Restore(p) => {
                let dh = data_home();
                self.file_job(move || fileops::restore(&p, &dh).map(|_| ()));
            }
            FileOp::EmptyTrash => {
                let dh = data_home();
                self.file_job(move || fileops::empty_trash(&dh));
            }
            FileOp::Rename(p) => {
                let name = fileops::file_name(&p);
                self.prompt_open(PromptKind::Rename(p), "Rename", &name);
            }
            FileOp::NewFolder(d) => self.prompt_open(PromptKind::NewFolder(d), "New folder", "New Folder"),
            FileOp::NewFile(d) => self.prompt_open(PromptKind::NewFile(d), "New text file", "New File.txt"),
            FileOp::OpenDir(d) => self.files_open(&d),
            FileOp::ToggleHidden => {
                if let Some(f) = self.files.as_mut() {
                    f.hidden = !f.hidden;
                }
                self.files_rescan();
            }
            FileOp::Refresh => {
                self.files_rescan();
                self.desk_rescan();
            }
        }
    }
}

fn f_is_trash_missing(p: &Panel) -> bool {
    match p.files.as_ref() {
        Some(f) => f.dir == fileops::trash_files_dir(&data_home()),
        None => false,
    }
}
