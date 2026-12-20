//! A small modal dialog asking for a name (rename, new folder, new file).
//! Override-redirect window in the middle of the screen with a keyboard grab.

use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;

use super::Panel;
use crate::draw::Canvas;
use crate::fileops;
use crate::textedit::{Edit, TextEdit};
use crate::xfmt;

pub(super) enum PromptKind {
    Rename(String),
    NewFolder(String),
    NewFile(String),
}

pub(super) struct Prompt {
    pub win: u32,
    gc: u32,
    w: i32,
    h: i32,
    title: String,
    kind: PromptKind,
    edit: TextEdit,
    err: String,
    cv: Canvas,
    ok: (i32, i32, i32, i32),
    cancel: (i32, i32, i32, i32),
}

fn inside(r: (i32, i32, i32, i32), x: i32, y: i32) -> bool {
    x >= r.0 && x < r.0 + r.2 && y >= r.1 && y < r.1 + r.3
}

impl Panel {
    pub(super) fn prompt_open(&mut self, kind: PromptKind, title: &str, initial: &str) {
        self.close_menus();
        self.prompt_close();
        let win = match self.conn.generate_id() {
            Ok(v) => v,
            Err(_) => return,
        };
        let gc = match self.conn.generate_id() {
            Ok(v) => v,
            Err(_) => return,
        };
        let s = self.scale;
        let w = (380.0 * s).round() as i32;
        let h = (136.0 * s).round() as i32;
        let (x, y) = ((self.sw as i32 - w) / 2, (self.sh as i32 - h) / 3);
        let aux = CreateWindowAux::new()
            .override_redirect(1u32)
            .background_pixel(self.theme.menu_bg)
            .event_mask(EventMask::EXPOSURE | EventMask::BUTTON_PRESS | EventMask::KEY_PRESS);
        let _ = self.conn.create_window(
            0,
            win,
            self.root,
            x as i16,
            y as i16,
            w as u16,
            h as u16,
            0,
            WindowClass::INPUT_OUTPUT,
            0,
            &aux,
        );
        let _ = self.conn.create_gc(gc, win, &CreateGCAux::new());
        let _ = self.conn.map_window(win);
        let _ = self
            .conn
            .grab_keyboard(false, win, 0u32, GrabMode::ASYNC, GrabMode::ASYNC);
        self.prompt = Some(Prompt {
            win,
            gc,
            w,
            h,
            title: title.to_string(),
            kind,
            edit: TextEdit::new(initial),
            err: String::new(),
            cv: Canvas::new(w as usize, h as usize),
            ok: (0, 0, 0, 0),
            cancel: (0, 0, 0, 0),
        });
        let _ = self.conn.flush();
        self.prompt_redraw();
    }

    pub(super) fn prompt_close(&mut self) {
        if let Some(p) = self.prompt.take() {
            let _ = self.conn.ungrab_keyboard(0u32);
            let _ = self.conn.destroy_window(p.win);
            let _ = self.conn.free_gc(p.gc);
            let _ = self.conn.flush();
        }
    }

    pub(super) fn prompt_redraw(&mut self) {
        let mut p = match self.prompt.take() {
            Some(p) => p,
            None => return,
        };
        let th = &self.theme;
        let text = &mut self.text;
        let sc = self.scale;
        let pad = (10.0 * sc).round() as i32;
        let line = (22.0 * sc).round() as i32;
        let (w, h) = (p.w, p.h);

        p.cv.rect(0, 0, w, h, th.menu_bg);
        p.cv.border(0, 0, w, h, th.menu_border);
        let base = text.baseline(pad, line);
        text.draw(&mut p.cv, pad, base, &p.title, th.menu_fg);

        // Text field.
        let (fx, fy, fw, fh) = (pad, pad + line + pad / 2, w - 2 * pad, line + 6);
        p.cv.rect(fx, fy, fw, fh, th.top_a);
        let inner = fw - 2 * 6;
        let cur_x = text.measure(p.edit.before_cursor());
        let off = (cur_x - inner + 2).max(0);
        let tb = text.baseline(fy + 3, line);
        text.draw(&mut p.cv, fx + 6 - off, tb, &p.edit.text, th.menu_fg);
        // hide the overflow on the left and right of the field
        p.cv.rect(0, fy, fx + 3, fh, th.menu_bg);
        p.cv.rect(fx + fw - 3, fy, w - (fx + fw - 3), fh, th.menu_bg);
        p.cv.rect(fx + 6 + cur_x - off, fy + 4, 1, fh - 8, th.accent);
        p.cv.border(fx, fy, fw, fh, th.accent);

        if !p.err.is_empty() {
            let e = text.fit(&p.err, w - 2 * pad);
            let eb = text.baseline(fy + fh + 2, line - 4);
            text.draw(&mut p.cv, pad, eb, &e, 0xE06C75);
        }

        // Buttons.
        let bw = (84.0 * sc).round() as i32;
        let by = h - pad - line - 2;
        let bh = line + 2;
        p.cancel = (w - pad - bw, by, bw, bh);
        p.ok = (w - pad - 2 * bw - pad, by, bw, bh);
        for (r, label, primary) in [(p.ok, "OK", true), (p.cancel, "Cancel", false)] {
            if primary {
                p.cv.vgrad(r.0, r.1, r.2, r.3, th.btn_active_a, th.btn_active_b);
            } else {
                p.cv.vgrad(r.0, r.1, r.2, r.3, th.btn_hover_a, th.btn_hover_b);
            }
            p.cv.border(r.0, r.1, r.2, r.3, th.btn_border);
            let tw = text.measure(label);
            let lb = text.baseline(r.1, r.3);
            text.draw(&mut p.cv, r.0 + (r.2 - tw) / 2, lb, label, th.menu_fg);
        }

        xfmt::upload(
            &self.conn,
            p.win,
            p.gc,
            w as usize,
            h as usize,
            &p.cv.buf,
            self.fmt,
        );
        self.prompt = Some(p);
    }

    pub(super) fn prompt_key(&mut self, kc: u8, state: u16) {
        let sym = self.keysym(kc, state);
        let ctrl = state & 0x4 != 0;
        let r = match self.prompt.as_mut() {
            Some(p) => {
                let r = p.edit.key(sym, ctrl);
                if r == Edit::Changed {
                    p.err.clear();
                }
                r
            }
            None => return,
        };
        match r {
            Edit::Enter => self.prompt_accept(),
            Edit::Escape => self.prompt_close(),
            Edit::Changed => self.prompt_redraw(),
            Edit::Nothing => {}
        }
    }

    pub(super) fn prompt_press(&mut self, x: i32, y: i32) {
        let (ok, cancel) = match self.prompt.as_ref() {
            Some(p) => (inside(p.ok, x, y), inside(p.cancel, x, y)),
            None => return,
        };
        if ok {
            self.prompt_accept();
        } else if cancel {
            self.prompt_close();
        }
    }

    fn prompt_accept(&mut self) {
        let name = match self.prompt.as_ref() {
            Some(p) => p.edit.text.trim().to_string(),
            None => return,
        };
        if let Err(e) = fileops::valid_name(&name) {
            if let Some(p) = self.prompt.as_mut() {
                p.err = e;
            }
            self.prompt_redraw();
            return;
        }
        let p = match self.prompt.take() {
            Some(p) => p,
            None => return,
        };
        let _ = self.conn.ungrab_keyboard(0u32);
        let _ = self.conn.destroy_window(p.win);
        let _ = self.conn.free_gc(p.gc);
        let _ = self.conn.flush();
        match p.kind {
            PromptKind::Rename(path) => {
                self.file_job(move || fileops::rename(&path, &name).map(|_| ()))
            }
            PromptKind::NewFolder(dir) => {
                self.file_job(move || fileops::make_dir(&dir, &name).map(|_| ()))
            }
            PromptKind::NewFile(dir) => {
                self.file_job(move || fileops::make_file(&dir, &name).map(|_| ()))
            }
        }
    }
}
