//! The built-in file manager: model, layout and drawing. The X window, the
//! events and the operations live in `panel/files.rs`.

use std::time::Instant;

use crate::desk::{draw_cell, scan_items, CellStyle, Item};
use crate::draw::{Canvas, Text};
use crate::icons::Icons;
use crate::theme::Theme;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tb {
    Back,
    Up,
    Home,
    Desktop,
    Trash,
}

pub struct Files {
    pub win: u32,
    pub gc: u32,
    pub w: i32,
    pub h: i32,
    pub dir: String,
    pub hidden: bool,
    pub items: Vec<Item>,
    pub sel: Option<usize>,
    pub hover: Option<usize>,
    pub scroll: i32,
    /// Folders to go back to (most recent last).
    pub back: Vec<String>,
    pub st: CellStyle,
    pub icons: Icons,
    pub tb_h: i32,
    pub btns: Vec<(i32, i32, Tb)>,
    pub tb_hover: Option<Tb>,
    pub last_click: Option<(usize, Instant)>,
    pub cv: Canvas,
}

impl Files {
    pub fn new(win: u32, gc: u32, dir: String, scale: f32, w: i32, h: i32) -> Files {
        Files {
            win,
            gc,
            w,
            h,
            dir,
            hidden: false,
            items: Vec::new(),
            sel: None,
            hover: None,
            scroll: 0,
            back: Vec::new(),
            st: CellStyle::new(scale),
            icons: Icons::new(),
            tb_h: ((32.0 * scale).round() as i32).max(20),
            btns: Vec::new(),
            tb_hover: None,
            last_click: None,
            cv: Canvas::new(w.max(1) as usize, h.max(1) as usize),
        }
    }

    pub fn resize(&mut self, w: i32, h: i32) {
        self.w = w.max(1);
        self.h = h.max(1);
        self.cv = Canvas::new(self.w as usize, self.h as usize);
        self.clamp_scroll();
    }

    fn margin(&self) -> i32 {
        self.st.pad * 2
    }

    pub fn cols(&self) -> i32 {
        ((self.w - 2 * self.margin()) / self.st.w).max(1)
    }

    fn rows(&self) -> i32 {
        let c = self.cols();
        (self.items.len() as i32 + c - 1) / c
    }

    fn max_scroll(&self) -> i32 {
        (self.rows() * self.st.h + self.margin() - (self.h - self.tb_h)).max(0)
    }

    pub fn clamp_scroll(&mut self) {
        self.scroll = self.scroll.clamp(0, self.max_scroll());
    }

    pub fn scroll_by(&mut self, d: i32) {
        self.scroll += d;
        self.clamp_scroll();
    }

    /// Top-left corner of the cell of item `i` in window coordinates.
    pub fn cell_xy(&self, i: usize) -> (i32, i32) {
        let c = self.cols();
        let (col, row) = (i as i32 % c, i as i32 / c);
        (
            self.margin() + col * self.st.w,
            self.tb_h + self.margin() / 2 + row * self.st.h - self.scroll,
        )
    }

    pub fn item_at(&self, x: i32, y: i32) -> Option<usize> {
        if y < self.tb_h || x < self.margin() {
            return None;
        }
        let c = self.cols();
        let col = (x - self.margin()) / self.st.w;
        if col >= c {
            return None;
        }
        let row = (y - self.tb_h - self.margin() / 2 + self.scroll) / self.st.h;
        if y - self.tb_h - self.margin() / 2 + self.scroll < 0 {
            return None;
        }
        let i = (row * c + col) as usize;
        if i < self.items.len() {
            Some(i)
        } else {
            None
        }
    }

    pub fn tb_at(&self, x: i32, y: i32) -> Option<Tb> {
        if y >= self.tb_h {
            return None;
        }
        self.btns
            .iter()
            .find(|(bx, bw, _)| x >= *bx && x < *bx + *bw)
            .map(|(_, _, t)| *t)
    }

    /// Scroll so that item `i` is fully visible.
    pub fn ensure_visible(&mut self, i: usize) {
        let (_, y) = self.cell_xy(i);
        if y < self.tb_h {
            self.scroll -= self.tb_h - y;
        } else if y + self.st.h > self.h {
            self.scroll += y + self.st.h - self.h;
        }
        self.clamp_scroll();
    }

    pub fn rescan(&mut self, terminal: &str) {
        let keep = self
            .sel
            .and_then(|i| self.items.get(i))
            .map(|it| it.file.clone());
        let px = self.st.icon_px as usize;
        self.items = scan_items(&self.dir, self.hidden, terminal, &mut self.icons, px);
        self.sel = keep.and_then(|f| self.items.iter().position(|i| i.file == f));
        self.hover = None;
        self.last_click = None;
        self.clamp_scroll();
    }

    pub fn render(&mut self, th: &Theme, text: &mut Text, in_trash: bool) {
        let (w, h) = (self.w, self.h);
        let st = self.st;
        self.cv.rect(0, 0, w, h, th.menu_bg);

        for i in 0..self.items.len() {
            let (x, y) = self.cell_xy(i);
            if y + st.h <= self.tb_h || y >= h {
                continue;
            }
            draw_cell(
                &mut self.cv,
                x,
                y,
                &st,
                &self.items[i],
                self.sel == Some(i),
                self.hover == Some(i),
                text,
                th.accent,
                th.menu_fg,
                th.menu_fg,
                None,
            );
        }
        if self.items.is_empty() {
            let msg = if in_trash {
                "The trash is empty"
            } else {
                "This folder is empty"
            };
            let tw = text.measure(msg);
            let base = text.baseline(self.tb_h + st.line_h * 2, st.line_h);
            text.draw(&mut self.cv, (w - tw) / 2, base, msg, th.menu_sep);
        }

        // Scroll bar.
        let max = self.max_scroll();
        if max > 0 {
            let view = h - self.tb_h;
            let total = view + max;
            let bar_h = (view * view / total).max(16);
            let bar_y = self.tb_h + (view - bar_h) * self.scroll / max;
            self.cv.rect(w - 4, bar_y, 3, bar_h, th.menu_border);
        }

        // Toolbar.
        let pad = st.pad * 2;
        let m = (st.pad).max(2);
        self.cv.vgrad(0, 0, w, self.tb_h, th.top_a, th.top_b);
        self.cv.rect(0, self.tb_h - 1, w, 1, th.top_line);
        let bh = self.tb_h - 2 * m - 1;
        let base = text.baseline(m, bh);
        self.btns.clear();
        let mut x = pad;
        let labels = [
            ("Back", Tb::Back),
            ("Up", Tb::Up),
            ("Home", Tb::Home),
            ("Desktop", Tb::Desktop),
            ("Trash", Tb::Trash),
        ];
        for (label, tb) in labels {
            let bw = text.measure(label) + 2 * pad;
            let enabled = tb != Tb::Back || !self.back.is_empty();
            let hov = enabled && self.tb_hover == Some(tb);
            if hov {
                self.cv.vgrad(x, m, bw, bh, th.top_hover_a, th.top_hover_b);
                self.cv.border(x, m, bw, bh, th.btn_border);
            }
            let col = if !enabled {
                th.menu_sep
            } else if hov {
                th.top_hover_fg
            } else {
                th.top_fg
            };
            text.draw(&mut self.cv, x + pad, base, label, col);
            self.btns.push((x, bw, tb));
            x += bw + st.pad;
        }
        let avail = w - x - 2 * pad;
        if avail > 20 {
            let label = if in_trash {
                "Trash".to_string()
            } else {
                self.dir.clone()
            };
            let s = text.fit(&label, avail);
            text.draw(&mut self.cv, x + pad, base, &s, th.accent);
        }
    }
}
