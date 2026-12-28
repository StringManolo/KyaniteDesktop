//! Desktop icons: the model (items, grid, selection) and how one icon cell is
//! drawn. The X window and the mouse handling live in `panel/desk.rs`.

use std::path::Path;
use std::time::Instant;

use crate::apps;
use crate::deskfs;
use crate::draw::{Canvas, Text};
use crate::icons::Icons;
use crate::logo::Logo;
use crate::theme::Theme;

pub enum Kind {
    /// A `.desktop` launcher; the command line is ready to run.
    Launcher(Vec<String>),
    Dir,
    File,
}

pub struct Item {
    pub label: String,
    /// File name inside the desktop folder (also the key of its position).
    pub file: String,
    pub path: String,
    pub kind: Kind,
    pub icon: Logo,
    pub col: i32,
    pub row: i32,
}

/// Size of an icon cell (shared by the desktop and the file manager).
#[derive(Clone, Copy)]
pub struct CellStyle {
    pub w: i32,
    pub h: i32,
    pub icon_px: i32,
    pub pad: i32,
    pub line_h: i32,
}

impl CellStyle {
    pub fn new(scale: f32) -> CellStyle {
        let s = |v: f32| (v * scale).round() as i32;
        CellStyle {
            w: s(84.0).max(48),
            h: s(88.0).max(48),
            icon_px: s(40.0).max(16),
            pad: s(4.0).max(1),
            line_h: s(14.0).max(8),
        }
    }
}

/// The items of a folder: launchers (.desktop files), folders and files.
pub fn scan_items(
    dir: &str,
    hidden: bool,
    terminal: &str,
    icons: &mut Icons,
    px: usize,
) -> Vec<Item> {
    let mut items: Vec<Item> = Vec::new();
    for e in deskfs::list(dir, hidden) {
        let (label, kind, icon) = if e.is_dir {
            (e.file.clone(), Kind::Dir, icons.folder(px))
        } else if e.file.ends_with(".desktop") {
            match apps::parse(Path::new(&e.path)) {
                Some(a) => {
                    let icon = icons.app(&a.icon, &a.name, px);
                    (a.name.clone(), Kind::Launcher(a.command(terminal)), icon)
                }
                None => continue,
            }
        } else {
            (e.file.clone(), Kind::File, icons.file(px))
        };
        items.push(Item {
            label,
            file: e.file,
            path: e.path,
            kind,
            icon,
            col: 0,
            row: 0,
        });
    }
    items
}

/// Draw one icon cell (icon + label, selection / hover marks) at (ox, oy).
/// `shadow`: colour of a 1 px label shadow (for labels over a wallpaper).
#[allow(clippy::too_many_arguments)]
pub fn draw_cell(
    cv: &mut Canvas,
    ox: i32,
    oy: i32,
    st: &CellStyle,
    it: &Item,
    selected: bool,
    hover: bool,
    text: &mut Text,
    accent: u32,
    hover_color: u32,
    fg: u32,
    shadow: Option<u32>,
) {
    let (w, h) = (st.w, st.h);
    if selected {
        tint(cv, ox + 1, oy + 1, w - 2, h - 2, accent, 90);
        cv.border(ox + 1, oy + 1, w - 2, h - 2, accent);
    } else if hover {
        tint(cv, ox + 1, oy + 1, w - 2, h - 2, hover_color, 40);
    }
    let ix = ox + (w - it.icon.w as i32) / 2;
    let iy = oy + st.pad + (st.icon_px - it.icon.h as i32) / 2;
    it.icon.blit(cv, ix, iy);

    let max_w = w - 2 * st.pad;
    let mut ly = oy + st.pad + st.icon_px + st.pad;
    for line in wrap2(text, &it.label, max_w) {
        let tw = text.measure(&line);
        let x = ox + ((w - tw) / 2).max(0);
        let base = text.baseline(ly, st.line_h);
        // an outline all round, so the label reads on light wallpapers too
        if let Some(sc) = shadow {
            for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1), (1, 1)] {
                text.draw(cv, x + dx, base + dy, &line, sc);
            }
        }
        text.draw(cv, x, base, &line, fg);
        ly += st.line_h;
    }
}

pub struct Desk {
    pub win: u32,
    pub gc: u32,
    pub dir: String,
    pub items: Vec<Item>,
    pub sel: Option<usize>,
    pub hover: Option<usize>,
    pub last_click: Option<(usize, Instant)>,
    /// Item under the pointer at button press, with the press position.
    pub press: Option<(usize, i32, i32)>,
    pub st: CellStyle,
    pub cell_w: i32,
    pub cell_h: i32,
    pub icon_px: i32,
    pub margin: i32,
    pub x0: i32,
    pub y0: i32,
    pub cols: i32,
    pub rows: i32,
    pub pos_file: String,
    icons: Icons,
}

impl Desk {
    pub fn new(win: u32, gc: u32, dir: String, scale: f32) -> Desk {
        let s = |v: f32| (v * scale).round() as i32;
        let st = CellStyle::new(scale);
        Desk {
            win,
            gc,
            dir,
            items: Vec::new(),
            sel: None,
            hover: None,
            last_click: None,
            press: None,
            st,
            cell_w: st.w,
            cell_h: st.h,
            icon_px: st.icon_px,
            margin: s(10.0),
            x0: 0,
            y0: 0,
            cols: 1,
            rows: 1,
            pos_file: format!("{}/desktop-icons", crate::util::config_dir()),
            icons: Icons::new(),
        }
    }

    /// The icons live between `top` and `bottom` (the bars) on a screen that is `sw` wide.
    pub fn set_area(&mut self, sw: i32, top: i32, bottom: i32) {
        self.x0 = self.margin;
        self.y0 = top + self.margin;
        self.cols = ((sw - 2 * self.margin) / self.cell_w).max(1);
        self.rows = ((bottom - top - 2 * self.margin) / self.cell_h).max(1);
    }

    /// Read the desktop folder again and place the icons.
    pub fn rescan(&mut self, terminal: &str) {
        let keep = self
            .sel
            .and_then(|i| self.items.get(i))
            .map(|it| it.file.clone());
        let px = self.icon_px as usize;
        let mut items = scan_items(&self.dir, false, terminal, &mut self.icons, px);
        let files: Vec<String> = items.iter().map(|i| i.file.clone()).collect();
        let saved = deskfs::load_positions(&self.pos_file);
        let cells = deskfs::layout(&files, &saved, self.cols, self.rows);
        for (it, (c, r)) in items.iter_mut().zip(cells) {
            it.col = c;
            it.row = r;
        }
        self.sel = keep.and_then(|f| items.iter().position(|i| i.file == f));
        self.hover = None;
        self.last_click = None;
        self.press = None;
        self.items = items;
    }

    /// Remember the position of every icon.
    pub fn save_positions(&self) {
        let v: Vec<(String, i32, i32)> = self
            .items
            .iter()
            .map(|i| (i.file.clone(), i.col, i.row))
            .collect();
        deskfs::save_positions(&self.pos_file, &v);
    }

    /// Pixel rectangle (x, y, w, h) of the cell of grid position (col, row).
    pub fn cell_xy(&self, col: i32, row: i32) -> (i32, i32, i32, i32) {
        (
            self.x0 + col * self.cell_w,
            self.y0 + row * self.cell_h,
            self.cell_w,
            self.cell_h,
        )
    }

    pub fn cell_rect(&self, i: usize) -> (i32, i32, i32, i32) {
        let it = &self.items[i];
        self.cell_xy(it.col, it.row)
    }

    pub fn item_at(&self, x: i32, y: i32) -> Option<usize> {
        (0..self.items.len()).find(|&i| {
            let (cx, cy, cw, ch) = self.cell_rect(i);
            x >= cx && x < cx + cw && y >= cy && y < cy + ch
        })
    }

    /// Grid cell under a point, if the point is inside the grid.
    pub fn cell_at(&self, x: i32, y: i32) -> Option<(i32, i32)> {
        let c = (x - self.x0).div_euclid(self.cell_w);
        let r = (y - self.y0).div_euclid(self.cell_h);
        if c >= 0 && c < self.cols && r >= 0 && r < self.rows {
            Some((c, r))
        } else {
            None
        }
    }

    pub fn item_in_cell(&self, col: i32, row: i32) -> Option<usize> {
        self.items.iter().position(|i| i.col == col && i.row == row)
    }

    /// Draw the cell of item `i` on top of `bg` (the wallpaper pixels behind
    /// it, `cell_w * cell_h` of them; black when unknown).
    pub fn render_cell(
        &self,
        i: usize,
        bg: Option<Vec<u32>>,
        text: &mut Text,
        th: &Theme,
    ) -> Canvas {
        let (w, h) = (self.cell_w, self.cell_h);
        let mut cv = Canvas::new(w as usize, h as usize);
        match bg {
            Some(b) if b.len() == cv.buf.len() => cv.buf.copy_from_slice(&b),
            _ => cv.rect(0, 0, w, h, 0x000000),
        }
        draw_cell(
            &mut cv,
            0,
            0,
            &self.st,
            &self.items[i],
            self.sel == Some(i),
            self.hover == Some(i),
            text,
            th.accent,
            0xFFFFFF,
            0xFFFFFF,
            Some(0x0B0E11),
        );
        cv
    }
}

/// Blend `color` over a rectangle with opacity `a` (0-255).
pub fn tint(cv: &mut Canvas, x: i32, y: i32, w: i32, h: i32, color: u32, a: u8) {
    for yy in y..y + h {
        for xx in x..x + w {
            cv.blend(xx, yy, color, a);
        }
    }
}

/// The label on at most two lines of `max_w` pixels: the first breaks at the
/// last space that fits, the second is cut with an ellipsis.
pub fn wrap2(text: &mut Text, s: &str, max_w: i32) -> Vec<String> {
    if text.measure(s) <= max_w {
        return vec![s.to_string()];
    }
    let chars: Vec<char> = s.chars().collect();
    let mut end = 0;
    let mut cur = String::new();
    for c in &chars {
        cur.push(*c);
        if text.measure(&cur) > max_w {
            break;
        }
        end += 1;
    }
    if end == 0 {
        end = 1;
    }
    let mut cut = end;
    if end < chars.len() {
        if let Some(p) = chars[..end].iter().rposition(|c| *c == ' ') {
            if p > 0 {
                cut = p;
            }
        }
    }
    let first: String = chars[..cut].iter().collect();
    let rest: String = chars[cut..].iter().collect();
    let rest = rest.trim_start().to_string();
    let mut lines = vec![first.trim_end().to_string()];
    if !rest.is_empty() {
        lines.push(text.fit(&rest, max_w));
    }
    lines
}
