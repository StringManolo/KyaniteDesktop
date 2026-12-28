//! Colour themes. Colours are 0xRRGGBB.

use crate::store::skin::Skin;

#[derive(Clone, Copy)]
pub struct Theme {
    // Top bar
    pub top_a: u32,
    pub top_b: u32,
    pub top_line: u32,
    pub top_fg: u32,
    pub top_hover_a: u32,
    pub top_hover_b: u32,
    pub top_hover_fg: u32,
    pub accent: u32,
    // Bottom bar
    pub bot_a: u32,
    pub bot_b: u32,
    pub bot_line: u32,
    pub bot_fg: u32,
    pub bot_fg_dim: u32,
    // Buttons (taskbar and pager)
    pub btn_hover_a: u32,
    pub btn_hover_b: u32,
    pub btn_active_a: u32,
    pub btn_active_b: u32,
    pub btn_border: u32,
    // Popup menus
    pub menu_bg: u32,
    pub menu_fg: u32,
    pub menu_border: u32,
    pub menu_sep: u32,
    pub menu_hi_a: u32,
    pub menu_hi_b: u32,
    pub menu_hi_fg: u32,
}

impl Theme {
    pub fn by_name(name: &str) -> Theme {
        let skin = Skin::by_name(name);
        match skin.id {
            "kyanite" => Theme::kyanite(),
            "dojo" => Theme::dojo(),
            _ => Theme::from_skin(&skin),
        }
    }

    /// Panels and menus in the colours of the Store theme of the same name.
    fn from_skin(s: &Skin) -> Theme {
        let line = s.line.unwrap_or(s.field);
        let low = mix(s.card, s.bg, 0.6);
        Theme {
            top_a: s.card,
            top_b: low,
            top_line: line,
            top_fg: s.fg,
            top_hover_a: s.field,
            top_hover_b: mix(s.field, s.bg, 0.3),
            top_hover_fg: s.fg,
            accent: s.accent,
            bot_a: s.card,
            bot_b: low,
            bot_line: line,
            bot_fg: s.fg,
            bot_fg_dim: s.dim,
            btn_hover_a: s.field,
            btn_hover_b: mix(s.field, s.card, 0.4),
            btn_active_a: mix(s.card, s.accent, 0.36),
            btn_active_b: mix(s.card, s.accent, 0.2),
            btn_border: s.accent,
            menu_bg: s.card,
            menu_fg: s.fg,
            menu_border: line,
            menu_sep: s.field,
            menu_hi_a: s.accent,
            menu_hi_b: mix(s.accent, s.bg, 0.15),
            menu_hi_fg: s.on_accent,
        }
    }

    /// Web Security Dojo / Ubuntu 10.04 look: dark top bar, light bottom bar.
    pub fn dojo() -> Theme {
        Theme {
            top_a: 0x403F3B,
            top_b: 0x2B2A27,
            top_line: 0x1A1918,
            top_fg: 0xE6E2DA,
            top_hover_a: 0x5A5750,
            top_hover_b: 0x42403B,
            top_hover_fg: 0xFFFFFF,
            accent: 0xF07746,
            bot_a: 0xD8D4CD,
            bot_b: 0xBDB9B1,
            bot_line: 0xEFECE7,
            bot_fg: 0x2B2A27,
            bot_fg_dim: 0x6C6962,
            btn_hover_a: 0xE9E6E1,
            btn_hover_b: 0xD3CFC8,
            btn_active_a: 0xA9A59D,
            btn_active_b: 0xC7C3BB,
            btn_border: 0x8C8880,
            menu_bg: 0x2F2E2B,
            menu_fg: 0xE6E2DA,
            menu_border: 0x1A1918,
            menu_sep: 0x4A4842,
            menu_hi_a: 0xE8703A,
            menu_hi_b: 0xC9582A,
            menu_hi_fg: 0xFFFFFF,
        }
    }

    /// The original Kyanite palette (blue/cyan on navy).
    pub fn kyanite() -> Theme {
        Theme {
            top_a: 0x263746,
            top_b: 0x17232D,
            top_line: 0x0E161C,
            top_fg: 0xE8F7FA,
            top_hover_a: 0x176F82,
            top_hover_b: 0x125867,
            top_hover_fg: 0xFFFFFF,
            accent: 0x55D6E8,
            bot_a: 0x202B35,
            bot_b: 0x17232D,
            bot_line: 0x303942,
            bot_fg: 0xE8F7FA,
            bot_fg_dim: 0x8795A0,
            btn_hover_a: 0x2C3C49,
            btn_hover_b: 0x233140,
            btn_active_a: 0x176F82,
            btn_active_b: 0x208C9C,
            btn_border: 0x36C5D8,
            menu_bg: 0x202B35,
            menu_fg: 0xE0EAF0,
            menu_border: 0x263746,
            menu_sep: 0x303942,
            menu_hi_a: 0x176F82,
            menu_hi_b: 0x125867,
            menu_hi_fg: 0xFFFFFF,
        }
    }
}

fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |sh: u32| {
        let (x, y) = (((a >> sh) & 0xFF) as f32, ((b >> sh) & 0xFF) as f32);
        ((x + (y - x) * t).round() as u32) << sh
    };
    ch(16) | ch(8) | ch(0)
}
