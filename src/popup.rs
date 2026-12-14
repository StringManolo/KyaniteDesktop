//! Popup menu window model: layout, scrolling, hit testing and drawing.
//! (The X window itself is created by the panel.)

use crate::draw::{Canvas, Text};
use crate::menus::MItem;
use crate::theme::Theme;

pub struct Row {
    pub idx: usize,
    pub y: i32,
    pub h: i32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PopHit {
    Item(usize),
    ScrollUp,
    ScrollDown,
    Nothing,
}

pub struct Popup {
    pub win: u32,
    pub gc: u32,
    pub x: i32,
    pub y: i32,
    pub w: u16,
    pub h: u16,
    pub items: Vec<MItem>,
    pub hover: Option<usize>,
    pub sub_row: Option<usize>, // item whose submenu is open
    pub scroll: usize,
    pub rows: Vec<Row>,
    pub up: bool,
    pub down: bool,
    pub row_h: i32,
    pub sep_h: i32,
    pub pad: i32,
    pub cv: Canvas,
}

impl Popup {
    pub fn new(items: Vec<MItem>, text: &mut Text, scale: f32, max_h: i32) -> Popup {
        let row_h = (24.0 * scale).round().max(16.0) as i32;
        let sep_h = (7.0 * scale).round().max(4.0) as i32;
        let pad = (10.0 * scale).round() as i32;
        let arrow_w = text.measure("▸") + pad;
        let mut w = (120.0 * scale).round() as i32;
        for it in &items {
            if !it.sep {
                w = w.max(text.measure(&it.label) + 2 * pad + arrow_w);
            }
        }
        let total: i32 = items
            .iter()
            .map(|i| if i.sep { sep_h } else { row_h })
            .sum();
        let limit = max_h.max(row_h * 3);
        let h = total.min(limit).max(row_h);
        let mut p = Popup {
            win: 0,
            gc: 0,
            x: 0,
            y: 0,
            w: w as u16,
            h: h as u16,
            items,
            hover: None,
            sub_row: None,
            scroll: 0,
            rows: Vec::new(),
            up: false,
            down: false,
            row_h,
            sep_h,
            pad,
            cv: Canvas::new(w as usize, h as usize),
        };
        p.relayout();
        p
    }

    fn item_h(&self, i: usize) -> i32 {
        if self.items[i].sep {
            self.sep_h
        } else {
            self.row_h
        }
    }

    pub fn relayout(&mut self) {
        let total: i32 = (0..self.items.len()).map(|i| self.item_h(i)).sum();
        let h = self.h as i32;
        let scrollable = total > h;
        let budget = if scrollable { h - 2 * self.row_h } else { h };
        if self.scroll >= self.items.len() {
            self.scroll = 0;
        }
        self.rows.clear();
        let mut y = if scrollable { self.row_h } else { 0 };
        let mut used = 0;
        let mut i = self.scroll;
        while i < self.items.len() {
            let ih = self.item_h(i);
            if used + ih > budget {
                break;
            }
            self.rows.push(Row { idx: i, y, h: ih });
            y += ih;
            used += ih;
            i += 1;
        }
        self.up = scrollable && self.scroll > 0;
        self.down = scrollable && i < self.items.len();
    }

    pub fn scroll_by(&mut self, delta: i32) {
        if delta < 0 && self.up {
            self.scroll -= 1;
        } else if delta > 0 && self.down {
            self.scroll += 1;
        }
        self.relayout();
    }

    pub fn hit(&self, y: i32) -> PopHit {
        if self.up && y < self.row_h {
            return PopHit::ScrollUp;
        }
        if self.down && y >= self.h as i32 - self.row_h {
            return PopHit::ScrollDown;
        }
        for r in &self.rows {
            if y >= r.y && y < r.y + r.h {
                return if self.items[r.idx].sep {
                    PopHit::Nothing
                } else {
                    PopHit::Item(r.idx)
                };
            }
        }
        PopHit::Nothing
    }

    /// y (relative to the popup) of an item row, if visible.
    pub fn row_y(&self, idx: usize) -> Option<i32> {
        self.rows.iter().find(|r| r.idx == idx).map(|r| r.y)
    }

    pub fn draw(&mut self, th: &Theme, text: &mut Text) {
        let w = self.w as i32;
        let h = self.h as i32;
        let pad = self.pad;
        self.cv.rect(0, 0, w, h, th.menu_bg);
        self.cv.border(0, 0, w, h, th.menu_border);

        let arrow_w = text.measure("▸") + pad;
        for r in 0..self.rows.len() {
            let (idx, y, rh) = (self.rows[r].idx, self.rows[r].y, self.rows[r].h);
            let it = &self.items[idx];
            if it.sep {
                self.cv.rect(pad, y + rh / 2, w - 2 * pad, 1, th.menu_sep);
                continue;
            }
            let hov = self.hover == Some(idx) || self.sub_row == Some(idx);
            if hov {
                self.cv.vgrad(2, y, w - 4, rh, th.menu_hi_a, th.menu_hi_b);
            }
            let col = if hov { th.menu_hi_fg } else { th.menu_fg };
            let base = text.baseline(y, rh);
            let label = text.fit(&it.label, w - 2 * pad - arrow_w);
            text.draw(&mut self.cv, pad, base, &label, col);
            if !it.sub.is_empty() {
                let aw = text.measure("▸");
                text.draw(&mut self.cv, w - pad - aw, base, "▸", col);
            }
        }
        if self.up {
            let aw = text.measure("▲");
            let base = text.baseline(0, self.row_h);
            text.draw(&mut self.cv, (w - aw) / 2, base, "▲", th.menu_fg);
        }
        if self.down {
            let aw = text.measure("▼");
            let base = text.baseline(h - self.row_h, self.row_h);
            text.draw(&mut self.cv, (w - aw) / 2, base, "▼", th.menu_fg);
        }
    }
}
