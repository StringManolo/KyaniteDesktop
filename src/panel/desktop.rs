//! The desktop icon layer of the panel: a full-screen unmanaged window kept
//! below every other window. Its background is the root's (ParentRelative),
//! so the wallpaper shows through; each icon is drawn on a copy of the
//! wallpaper pixels behind it. It shows the icons of the desktop folder and
//! handles clicks on it (the window manager never sees them, so its own root
//! menu is replaced by ours).

use std::time::{Duration, Instant};

use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::wrapper::ConnectionExt as _;

use super::menu::Place;
use super::{prop_u32s, Panel};
use crate::apps;
use crate::config::Config;
use crate::desk::{Desk, Item, Kind};
use crate::deskfs;
use crate::menus::{self, Act, FileOp, MItem};
use crate::util;
use crate::xfmt;

fn user_dirs_file() -> String {
    match std::env::var("XDG_CONFIG_HOME") {
        Ok(d) if !d.is_empty() => format!("{}/user-dirs.dirs", d.trim_end_matches('/')),
        _ => format!("{}/.config/user-dirs.dirs", util::home()),
    }
}

/// The folder whose contents are shown on the desktop.
pub(super) fn desk_dir(cfg: &Config) -> String {
    let ud = std::fs::read_to_string(user_dirs_file()).ok();
    deskfs::desktop_dir(&cfg.desktop_dir, &util::home(), ud.as_deref())
}

/// What "Open" does for an icon.
fn open_act(cfg: &Config, it: &Item) -> Act {
    match &it.kind {
        Kind::Launcher(argv) => Act::Run(argv.clone(), None),
        Kind::Dir => menus::open_dir_act(cfg, &it.path),
        Kind::File => Act::Run(vec!["xdg-open".to_string(), it.path.clone()], None),
    }
}

impl Panel {
    pub(super) fn is_desk(&self, win: u32) -> bool {
        self.desk.as_ref().map_or(false, |d| d.win == win)
    }

    /// Top and bottom (y) of the area between the bars.
    fn desk_limits(&self) -> (i32, i32) {
        let bar_h = self.bar_h as i32;
        let top = if self.top.is_some() { bar_h } else { 0 };
        let bottom = if self.bottom.is_some() {
            self.sh as i32 - bar_h
        } else {
            self.sh as i32
        };
        (top, bottom)
    }

    pub(super) fn desk_init(&mut self) {
        if !self.cfg.desktop_icons {
            return;
        }
        let dir = desk_dir(&self.cfg);
        let _ = std::fs::create_dir_all(&dir);
        let win = match self.conn.generate_id() {
            Ok(v) => v,
            Err(_) => return,
        };
        let gc = match self.conn.generate_id() {
            Ok(v) => v,
            Err(_) => return,
        };
        // background_pixmap(1) is ParentRelative: the wallpaper shows through.
        let aux = CreateWindowAux::new()
            .override_redirect(1u32)
            .background_pixmap(1u32)
            .event_mask(
                EventMask::EXPOSURE
                    | EventMask::BUTTON_PRESS
                    | EventMask::BUTTON_RELEASE
                    | EventMask::POINTER_MOTION
                    | EventMask::LEAVE_WINDOW,
            );
        let _ = self.conn.create_window(
            0,
            win,
            self.root,
            0,
            0,
            self.sw,
            self.sh,
            0,
            WindowClass::INPUT_OUTPUT,
            0,
            &aux,
        );
        let _ = self.conn.change_property8(
            PropMode::REPLACE,
            win,
            AtomEnum::WM_NAME,
            AtomEnum::STRING,
            b"Kyanite-Desktop",
        );
        let _ = self.conn.create_gc(gc, win, &CreateGCAux::new());
        let _ = self.conn.map_window(win);
        let _ = self
            .conn
            .configure_window(win, &ConfigureWindowAux::new().stack_mode(StackMode::BELOW));

        let (top, bottom) = self.desk_limits();
        let mut d = Desk::new(win, gc, dir, self.scale);
        d.set_area(self.sw as i32, top, bottom);
        d.rescan(&self.cfg.terminal);
        klog!(
            "[Panel] desktop icons: {} ({} items)",
            d.dir,
            d.items.len()
        );
        self.desk = Some(d);
        self.desk_read_wallpaper();
        self.dirty_desk = true;
        let _ = self.conn.flush();
    }

    /// Keep the icon layer below every other window.
    pub(super) fn desk_lower(&self) {
        if let Some(d) = self.desk.as_ref() {
            let _ = self.conn.configure_window(
                d.win,
                &ConfigureWindowAux::new().stack_mode(StackMode::BELOW),
            );
        }
    }

    // --------------------------------------------------------
    // Wallpaper behind the icons
    // --------------------------------------------------------

    fn desk_read_wallpaper(&mut self) {
        let pm = prop_u32s(
            &self.conn,
            self.root,
            self.atoms._XROOTPMAP_ID,
            AtomEnum::PIXMAP,
        )
        .first()
        .copied()
        .unwrap_or(0);
        self.root_pm = 0;
        self.pm_size = (0, 0);
        if pm != 0 {
            if let Some(g) = self
                .conn
                .get_geometry(pm)
                .ok()
                .and_then(|c| c.reply().ok())
            {
                self.root_pm = pm;
                self.pm_size = (g.width, g.height);
            }
        }
    }

    pub(super) fn desk_wallpaper_changed(&mut self) {
        if self.desk.is_none() {
            return;
        }
        self.desk_read_wallpaper();
        self.dirty_desk = true;
    }

    /// The wallpaper pixels of a rectangle, or None when they are unknown.
    fn desk_backdrop(&self, x: i32, y: i32, w: i32, h: i32) -> Option<Vec<u32>> {
        if self.root_pm == 0 || x < 0 || y < 0 || w <= 0 || h <= 0 {
            return None;
        }
        if x + w > self.pm_size.0 as i32 || y + h > self.pm_size.1 as i32 {
            return None;
        }
        let r = self
            .conn
            .get_image(
                ImageFormat::Z_PIXMAP,
                self.root_pm,
                x as i16,
                y as i16,
                w as u16,
                h as u16,
                !0u32,
            )
            .ok()?
            .reply()
            .ok()?;
        let n = (w * h) as usize;
        if r.data.len() < n * 4 {
            return None;
        }
        let lsb = self.fmt.lsb;
        Some(
            r.data
                .chunks_exact(4)
                .take(n)
                .map(|c| {
                    let b = [c[0], c[1], c[2], c[3]];
                    let v = if lsb {
                        u32::from_le_bytes(b)
                    } else {
                        u32::from_be_bytes(b)
                    };
                    v & 0x00FF_FFFF
                })
                .collect(),
        )
    }

    // --------------------------------------------------------
    // Drawing
    // --------------------------------------------------------

    fn desk_draw_cell(&mut self, i: usize) {
        let d = match self.desk.take() {
            Some(d) => d,
            None => return,
        };
        if i < d.items.len() {
            let (x, y, w, h) = d.cell_rect(i);
            let bg = self.desk_backdrop(x, y, w, h);
            let cv = d.render_cell(i, bg, &mut self.text, &self.theme);
            xfmt::upload_at(
                &self.conn,
                d.win,
                d.gc,
                x as i16,
                y as i16,
                w as usize,
                h as usize,
                &cv.buf,
                self.fmt,
            );
        }
        self.desk = Some(d);
    }

    fn desk_clear_rect(&self, x: i32, y: i32, w: i32, h: i32) {
        if let Some(d) = self.desk.as_ref() {
            let _ = self
                .conn
                .clear_area(false, d.win, x as i16, y as i16, w as u16, h as u16);
        }
    }

    pub(super) fn desk_redraw_all(&mut self) {
        let (win, n) = match self.desk.as_ref() {
            Some(d) => (d.win, d.items.len()),
            None => return,
        };
        let _ = self.conn.clear_area(false, win, 0, 0, 0, 0);
        for i in 0..n {
            self.desk_draw_cell(i);
        }
        let _ = self.conn.flush();
    }

    pub(super) fn desk_expose(&mut self, x: i32, y: i32, w: i32, h: i32) {
        let hits: Vec<usize> = match self.desk.as_ref() {
            Some(d) => (0..d.items.len())
                .filter(|&i| {
                    let (cx, cy, cw, ch) = d.cell_rect(i);
                    cx < x + w && cx + cw > x && cy < y + h && cy + ch > y
                })
                .collect(),
            None => return,
        };
        for i in hits {
            self.desk_draw_cell(i);
        }
    }

    // --------------------------------------------------------
    // Contents
    // --------------------------------------------------------

    pub(super) fn desk_rescan(&mut self) {
        self.files_rescan();
        if let Some(mut d) = self.desk.take() {
            d.rescan(&self.cfg.terminal);
            self.desk = Some(d);
            self.dirty_desk = true;
        }
    }

    /// The screen size changed: new area, new grid.
    pub(super) fn desk_resize(&mut self) {
        let (top, bottom) = self.desk_limits();
        let (sw, sh) = (self.sw, self.sh);
        if let Some(mut d) = self.desk.take() {
            let _ = self.conn.configure_window(
                d.win,
                &ConfigureWindowAux::new()
                    .x(0)
                    .y(0)
                    .width(sw as u32)
                    .height(sh as u32),
            );
            d.set_area(sw as i32, top, bottom);
            d.rescan(&self.cfg.terminal);
            self.desk = Some(d);
        }
        self.desk_read_wallpaper();
        self.dirty_desk = true;
    }

    /// "Add to desktop": copy a .desktop file into the desktop folder.
    pub(super) fn desk_add_shortcut(&mut self, src: &str) {
        let dir = match self.desk.as_ref() {
            Some(d) => d.dir.clone(),
            None => {
                klog!("[Panel] desktop icons are disabled (desktop_icons = false)");
                return;
            }
        };
        match deskfs::add_shortcut(src, &dir) {
            Ok(p) => klog!("[Panel] desktop shortcut created: {}", p),
            Err(e) => klog!("[Panel] cannot add {} to the desktop: {}", src, e),
        }
        self.desk_rescan();
    }

    /// "Remove from desktop": only .desktop shortcuts inside the desktop folder.
    pub(super) fn desk_remove(&mut self, path: &str) {
        let dir = match self.desk.as_ref() {
            Some(d) => d.dir.clone(),
            None => return,
        };
        let prefix = format!("{}/", dir.trim_end_matches('/'));
        let ok = path.ends_with(".desktop") && path.starts_with(&prefix) && !path.contains("/../");
        if !ok {
            klog!("[Panel] not removing {}: not a shortcut of the desktop", path);
            return;
        }
        if let Err(e) = std::fs::remove_file(path) {
            klog!("[Panel] cannot remove {}: {}", path, e);
        }
        self.desk_rescan();
    }

    // --------------------------------------------------------
    // Mouse
    // --------------------------------------------------------

    pub(super) fn desk_motion(&mut self, x: i32, y: i32) {
        let (old, new) = match self.desk.as_mut() {
            Some(d) => {
                let n = d.item_at(x, y);
                if n == d.hover {
                    return;
                }
                let o = d.hover;
                d.hover = n;
                (o, n)
            }
            None => return,
        };
        if let Some(o) = old {
            self.desk_draw_cell(o);
        }
        if let Some(n) = new {
            self.desk_draw_cell(n);
        }
    }

    pub(super) fn desk_leave(&mut self) {
        let old = match self.desk.as_mut() {
            Some(d) => d.hover.take(),
            None => return,
        };
        if let Some(o) = old {
            self.desk_draw_cell(o);
        }
    }

    fn desk_select(&mut self, sel: Option<usize>) {
        let old = match self.desk.as_mut() {
            Some(d) => {
                if d.sel == sel {
                    return;
                }
                let o = d.sel;
                d.sel = sel;
                o
            }
            None => return,
        };
        if let Some(o) = old {
            self.desk_draw_cell(o);
        }
        if let Some(n) = sel {
            self.desk_draw_cell(n);
        }
    }

    fn desk_open(&mut self, i: usize) {
        let act = self
            .desk
            .as_ref()
            .and_then(|d| d.items.get(i))
            .map(|it| open_act(&self.cfg, it));
        if let Some(Act::Run(argv, cwd)) = act {
            apps::spawn(&argv, cwd.as_deref());
        }
    }

    /// Right-click menu: of an icon, or of the empty desktop.
    fn desk_menu(&self, hit: Option<usize>) -> Vec<MItem> {
        let d = match self.desk.as_ref() {
            Some(d) => d,
            None => return Vec::new(),
        };
        match hit {
            Some(i) => {
                let it = &d.items[i];
                let mut v = vec![MItem::item("Open", open_act(&self.cfg, it))];
                if matches!(it.kind, Kind::Launcher(_)) {
                    if self.cfg.top {
                        v.push(MItem::item("Pin to panel", Act::Pin(it.path.clone())));
                    }
                    v.push(MItem::sep());
                    v.push(MItem::item(
                        "Remove from desktop",
                        Act::DeskRemove(it.path.clone()),
                    ));
                } else {
                    let p = it.path.clone();
                    v.push(MItem::sep());
                    v.push(MItem::item("Cut", Act::File(FileOp::Cut(p.clone()))));
                    v.push(MItem::item("Copy", Act::File(FileOp::Copy(p.clone()))));
                    v.push(MItem::sep());
                    v.push(MItem::item("Rename", Act::File(FileOp::Rename(p.clone()))));
                    v.push(MItem::item("Move to Trash", Act::File(FileOp::Trash(p))));
                }
                v
            }
            None => {
                let mut v = vec![
                    MItem::item("New Folder", Act::File(FileOp::NewFolder(d.dir.clone()))),
                    MItem::item("New Text File", Act::File(FileOp::NewFile(d.dir.clone()))),
                    MItem::sep(),
                ];
                if self.clip.is_some() {
                    v.push(MItem::item("Paste", Act::File(FileOp::Paste(d.dir.clone()))));
                    v.push(MItem::sep());
                }
                v.push(MItem::item(
                    "Open terminal here",
                    Act::Run(util::split_args(&self.cfg.terminal), Some(d.dir.clone())),
                ));
                v.push(MItem::item("Refresh", Act::DeskRefresh));
                v.push(MItem::sep());
                v.push(MItem::sub("Wallpaper", menus::wallpaper_menu()));
                v
            }
        }
    }

    pub(super) fn desk_press(&mut self, x: i32, y: i32, button: u8) {
        let hit = match self.desk.as_ref() {
            Some(d) => d.item_at(x, y),
            None => return,
        };
        match button {
            1 => {
                self.desk_select(hit);
                let i = match hit {
                    Some(i) => i,
                    None => {
                        if let Some(d) = self.desk.as_mut() {
                            d.last_click = None;
                            d.press = None;
                        }
                        return;
                    }
                };
                let dbl = match self.desk.as_ref().and_then(|d| d.last_click) {
                    Some((j, t)) => j == i && t.elapsed() < Duration::from_millis(500),
                    None => false,
                };
                if let Some(d) = self.desk.as_mut() {
                    if dbl {
                        d.last_click = None;
                        d.press = None;
                    } else {
                        d.last_click = Some((i, Instant::now()));
                        d.press = Some((i, x, y));
                    }
                }
                if dbl {
                    self.desk_open(i);
                }
            }
            3 => {
                self.desk_select(hit);
                let items = self.desk_menu(hit);
                self.popup_open(items, 0, x, y, Place::Down);
            }
            4 | 5 => self.cycle_desktop(button == 4),
            _ => {}
        }
    }

    /// Button released: when the icon was dragged to a free cell, move it there.
    pub(super) fn desk_release(&mut self, x: i32, y: i32, button: u8) {
        if button != 1 {
            return;
        }
        let threshold = (8.0 * self.scale) as i32;
        let moved = match self.desk.as_mut() {
            Some(d) => {
                let (i, px, py) = match d.press.take() {
                    Some(p) => p,
                    None => return,
                };
                if (x - px).abs() + (y - py).abs() < threshold {
                    return;
                }
                d.last_click = None;
                let (c, r) = match d.cell_at(x, y) {
                    Some(c) => c,
                    None => return,
                };
                if d.items[i].col == c && d.items[i].row == r {
                    return;
                }
                if d.item_in_cell(c, r).is_some() {
                    return; // taken
                }
                let old = d.cell_rect(i);
                d.items[i].col = c;
                d.items[i].row = r;
                d.save_positions();
                (i, old)
            }
            None => return,
        };
        let (i, (ox, oy, ow, oh)) = moved;
        self.desk_clear_rect(ox, oy, ow, oh);
        self.desk_draw_cell(i);
        let _ = self.conn.flush();
    }
}
