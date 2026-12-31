//! The table of the second family of themes: which bars each one has, their
//! colours and sizes. Painted by panel/themes/modern.rs; layout.rs takes the
//! margins from here.

#[derive(Clone, Copy, PartialEq)]
pub enum Top { None, Panel, Menu, Status, Activities, Pills, Stars }
#[derive(Clone, Copy, PartialEq)]
pub enum Bottom { None, Tasks, Taskbar, Centered, Dock, BigDock, Ledge }
#[derive(Clone, Copy, PartialEq)]
pub enum Side { None, LeftDock, Rail, Runes, RightDock }

#[derive(Clone, Copy)]
pub struct Look {
    pub id: &'static str,
    pub top: Top,
    pub bottom: Bottom,
    pub side: Side,
    /// Bar colour, text on it and how opaque it is.
    pub bar: u32,
    pub fg: u32,
    pub alpha: u8,
}

const fn look(id: &'static str, top: Top, bottom: Bottom, side: Side, bar: u32, fg: u32, alpha: u8) -> Look {
    Look { id, top, bottom, side, bar, fg, alpha }
}

#[rustfmt::skip]
pub const LOOKS: [Look; 15] = [
    look("securitydojo", Top::Panel, Bottom::Tasks, Side::None, 0x3A3935, 0xE6E4DF, 255),
    look("lagoa", Top::None, Bottom::Taskbar, Side::None, 0x245EDB, 0xFFFFFF, 255),
    look("cristal", Top::None, Bottom::Taskbar, Side::None, 0x1D3550, 0xFFFFFF, 205),
    look("fluido", Top::None, Bottom::Centered, Side::None, 0xF3F3F3, 0x1A1A1A, 240),
    look("mareira", Top::Menu, Bottom::Dock, Side::None, 0xEEEAF4, 0x1D1D1F, 215),
    look("pergameo", Top::Menu, Bottom::None, Side::RightDock, 0xDDDDDD, 0x000000, 255),
    look("toxo", Top::Activities, Bottom::None, Side::LeftDock, 0x1D1D1D, 0xFFFFFF, 225),
    look("brote", Top::Status, Bottom::Dock, Side::None, 0xF4F8EC, 0x1F2A1A, 230),
    look("nacre", Top::Status, Bottom::Dock, Side::None, 0x2C2C44, 0xFFFFFF, 160),
    look("faro", Top::Pills, Bottom::None, Side::Rail, 0x0D1728, 0xEAF0FA, 225),
    look("ardora", Top::Pills, Bottom::BigDock, Side::None, 0x06121D, 0xE4FBF8, 225),
    look("beirado", Top::Status, Bottom::Ledge, Side::None, 0x15161B, 0xF4EFE8, 240),
    look("constela", Top::Stars, Bottom::None, Side::None, 0x08141C, 0xE6FFF2, 225),
    look("caballeros", Top::Panel, Bottom::Tasks, Side::None, 0x3A3935, 0xE6E4DF, 255),
    look("mago", Top::None, Bottom::None, Side::Runes, 0x141116, 0xF3E8C8, 225),
];

pub fn by_id(id: &str) -> Option<&'static Look> {
    LOOKS.iter().find(|l| l.id == id)
}

impl Look {
    /// Heights and widths in design pixels: top, bottom, left, right.
    pub fn sizes(&self) -> (f32, f32, f32, f32) {
        let top = match self.top {
            Top::None => 0.0,
            Top::Menu | Top::Activities => 30.0,
            Top::Status => 34.0,
            Top::Panel => 40.0,
            Top::Pills => 46.0,
            Top::Stars => 92.0,
        };
        let bottom = match self.bottom {
            Bottom::None => 0.0,
            Bottom::Tasks => 40.0,
            Bottom::Taskbar | Bottom::Centered => 44.0,
            Bottom::Ledge => 48.0,
            Bottom::Dock => 66.0,
            Bottom::BigDock => 74.0,
        };
        let (left, right) = match self.side {
            Side::None => (0.0, 0.0),
            Side::LeftDock => (58.0, 0.0),
            Side::Rail => (68.0, 0.0),
            Side::Runes => (84.0, 0.0),
            Side::RightDock => (0.0, 60.0),
        };
        (top, bottom, left, right)
    }
}
