//! The Store's colour themes. Each one mirrors a keyboard theme: the same
//! colours, the line above the keys and the emblem of the space bar.
//!
//! Which one is used comes from `theme = ...` in desktop.conf. KyaniteAndroid
//! writes that line; on a PC it is edited by hand. Names are matched loosely
//! ("Illas Cíes", "cies" and "illas-cies" are the same theme) and anything
//! unknown gets Security Dojo.

use crate::draw::Canvas;
use crate::logo::{self, Logo};

/// The small emblem at the end of the search box.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mark {
    Kyanite,
    Roof,
    Enso,
    Diamond,
    Wave,
    Flag,
    Moon,
    Star,
    Fleur,
}

#[derive(Clone, Copy)]
pub struct Skin {
    pub id: &'static str,
    pub bg: u32,
    pub card: u32,
    /// Pill buttons and tracks.
    pub field: u32,
    pub fg: u32,
    pub dim: u32,
    /// Selected category, progress, the button that matters.
    pub accent: u32,
    pub on_accent: u32,
    /// Coloured text on `bg`, `card` or `field`.
    pub link: u32,
    pub error: u32,
    /// Line along the top of the window.
    pub line: Option<u32>,
    pub mark: Mark,
    pub mark_color: u32,
}

/// The theme of a new install, and of any name nobody knows.
pub const DEFAULT: &str = "securitydojo";

#[rustfmt::skip]
pub const SKINS: [Skin; 24] = [
    Skin { id: "dojo", bg: 0x2B2A26, card: 0x37372F, field: 0x4A4944, fg: 0xFFFFFF, dim: 0xB4B1A9,
           accent: 0xEAE6DD, on_accent: 0x2B2A26, link: 0xEAE6DD, error: 0xFF9C8A,
           line: Some(0x6D6C67), mark: Mark::Roof, mark_color: 0x88857E },
    Skin { id: "kyanite", bg: 0x2B2A26, card: 0x37372F, field: 0x4A4944, fg: 0xFFFFFF, dim: 0xB4B1A9,
           accent: 0x5886B7, on_accent: 0xFFFFFF, link: 0xBFD9F2, error: 0xFF9C8A,
           line: Some(0x5886B7), mark: Mark::Kyanite, mark_color: 0x5886B7 },
    Skin { id: "panel", bg: 0x2B2A26, card: 0x37372F, field: 0x4A4944, fg: 0xFFFFFF, dim: 0xB4B1A9,
           accent: 0x64B0FE, on_accent: 0x10202F, link: 0x8CC5FF, error: 0xFF9C8A,
           line: None, mark: Mark::Kyanite, mark_color: 0x77756E },
    Skin { id: "samurai", bg: 0x070707, card: 0x131313, field: 0x262626, fg: 0xF3F3F3, dim: 0x9C9C9C,
           accent: 0x4E95FF, on_accent: 0x050A14, link: 0x6FA9FF, error: 0xFF7B6E,
           line: Some(0x3A3A3A), mark: Mark::Kyanite, mark_color: 0x6A6660 },
    Skin { id: "washi", bg: 0xE2DCCC, card: 0xFEFDF8, field: 0xD2CBB9, fg: 0x202328, dim: 0x66625A,
           accent: 0x374A6A, on_accent: 0xFFFFFF, link: 0x2C3F60, error: 0xA93226,
           line: None, mark: Mark::Enso, mark_color: 0x61646D },
    Skin { id: "sargadelos", bg: 0xEEF1F6, card: 0xFFFFFF, field: 0xD5DDEA, fg: 0x142A59, dim: 0x55658A,
           accent: 0x244A93, on_accent: 0xFFFFFF, link: 0x244A93, error: 0xB3261E,
           line: Some(0x244A93), mark: Mark::Diamond, mark_color: 0x5375B4 },
    Skin { id: "cies", bg: 0xE8E0CD, card: 0xFEFAEF, field: 0xD6E6E3, fg: 0x1A3C3E, dim: 0x55706F,
           accent: 0x116E73, on_accent: 0xFFFFFF, link: 0x0F6267, error: 0xA93226,
           line: None, mark: Mark::Wave, mark_color: 0x4D9496 },
    Skin { id: "bandeira", bg: 0xE6F3FB, card: 0xFFFFFF, field: 0xCAE4F3, fg: 0x0F3248, dim: 0x51707F,
           accent: 0x1E6792, on_accent: 0xFFFFFF, link: 0x1E6792, error: 0xB3261E,
           line: Some(0x58B0DE), mark: Mark::Flag, mark_color: 0x29A7E2 },
    Skin { id: "meigas", bg: 0x130C1C, card: 0x1D1628, field: 0x2A2038, fg: 0xF3ECFC, dim: 0xA597BB,
           accent: 0x72B7FC, on_accent: 0x0B1526, link: 0x8FC6FF, error: 0xFF8FA0,
           line: None, mark: Mark::Moon, mark_color: 0xABA0C2 },
    Skin { id: "securitydojo", bg: 0x1C1C1C, card: 0x2A2A2A, field: 0x3A3A3A, fg: 0xF1F1EE, dim: 0xA5A5A1,
           accent: 0xE8842A, on_accent: 0x111111, link: 0xF2A35C, error: 0xFF9C8A,
           line: None, mark: Mark::Roof, mark_color: 0x8A8884 },
    Skin { id: "lagoa", bg: 0xECE9D8, card: 0xFFFFFF, field: 0xD6D2C2, fg: 0x10245A, dim: 0x545C70,
           accent: 0x0A5BE0, on_accent: 0xFFFFFF, link: 0x0A4BC0, error: 0xB3261E,
           line: None, mark: Mark::Wave, mark_color: 0x0A5BE0 },
    Skin { id: "cristal", bg: 0x0B1A2C, card: 0x15304A, field: 0x22425F, fg: 0xEAF6FF, dim: 0x8FB0C8,
           accent: 0x35D69A, on_accent: 0x04121C, link: 0x6FE8BA, error: 0xFF9C8A,
           line: None, mark: Mark::Diamond, mark_color: 0x35D69A },
    Skin { id: "fluido", bg: 0xF3F4FA, card: 0xFFFFFF, field: 0xE2E5F2, fg: 0x1B2040, dim: 0x5C6280,
           accent: 0x3D4FC0, on_accent: 0xFFFFFF, link: 0x3343A8, error: 0xB3261E,
           line: None, mark: Mark::Enso, mark_color: 0x3D4FC0 },
    Skin { id: "mareira", bg: 0x211733, card: 0x31244A, field: 0x44335F, fg: 0xFDEEF0, dim: 0xB7A3C4,
           accent: 0xF58A6B, on_accent: 0x24101A, link: 0xFFAB93, error: 0xFF9C8A,
           line: None, mark: Mark::Wave, mark_color: 0xF58A6B },
    Skin { id: "pergameo", bg: 0xD5DAE0, card: 0xECE9DF, field: 0xC3C8D0, fg: 0x1C2230, dim: 0x505866,
           accent: 0x4A5F86, on_accent: 0xFFFFFF, link: 0x34486E, error: 0xB3261E,
           line: None, mark: Mark::Diamond, mark_color: 0x4A5F86 },
    Skin { id: "toxo", bg: 0x1D1220, card: 0x2E1E30, field: 0x422C45, fg: 0xFBEEDE, dim: 0xB39CAE,
           accent: 0xF2B81E, on_accent: 0x231400, link: 0xFFD05A, error: 0xFF9C8A,
           line: None, mark: Mark::Enso, mark_color: 0xF2B81E },
    Skin { id: "brote", bg: 0xF7F3E4, card: 0xFFFDF5, field: 0xE6E4CC, fg: 0x2C3420, dim: 0x646A50,
           accent: 0x5F7A32, on_accent: 0xFFFFFF, link: 0x4A6224, error: 0xB3261E,
           line: None, mark: Mark::Enso, mark_color: 0x5F7A32 },
    Skin { id: "nacre", bg: 0x141530, card: 0x232548, field: 0x34376A, fg: 0xF2F0FF, dim: 0xA5A3CC,
           accent: 0x7FE0D6, on_accent: 0x0A1A2A, link: 0x9CEFE6, error: 0xFF9C8A,
           line: None, mark: Mark::Enso, mark_color: 0x7FE0D6 },
    Skin { id: "faro", bg: 0x0C1626, card: 0x172840, field: 0x243A58, fg: 0xF3EAD9, dim: 0x94A6C0,
           accent: 0xF5C46A, on_accent: 0x201400, link: 0xFFD68C, error: 0xFF9C8A,
           line: None, mark: Mark::Star, mark_color: 0xF5C46A },
    Skin { id: "ardora", bg: 0x051019, card: 0x0D2231, field: 0x163447, fg: 0xE4FBF8, dim: 0x7EA9B0,
           accent: 0x35E0DC, on_accent: 0x021416, link: 0x6CF0EC, error: 0xFF9C8A,
           line: None, mark: Mark::Wave, mark_color: 0x35E0DC },
    Skin { id: "beirado", bg: 0x15161B, card: 0x23252D, field: 0x343741, fg: 0xF4EFE8, dim: 0x9C9AA2,
           accent: 0xF0A24E, on_accent: 0x1F1000, link: 0xFFBA74, error: 0xFF9C8A,
           line: None, mark: Mark::Enso, mark_color: 0xF0A24E },
    Skin { id: "constela", bg: 0x0B1228, card: 0x172243, field: 0x243260, fg: 0xEEF0F8, dim: 0x98A4C8,
           accent: 0x6CF2A8, on_accent: 0x04180E, link: 0x8CF6BC, error: 0xFF9C8A,
           line: None, mark: Mark::Star, mark_color: 0x6CF2A8 },
    Skin { id: "caballeros", bg: 0x0E0E0F, card: 0x1D1D1F, field: 0x303033, fg: 0xE6E6E4, dim: 0x98989A,
           accent: 0xE86820, on_accent: 0x140600, link: 0xFF8C4A, error: 0xFF9C8A,
           line: None, mark: Mark::Fleur, mark_color: 0x9A9A9C },
    Skin { id: "mago", bg: 0x0C0B0E, card: 0x1B181F, field: 0x2C2832, fg: 0xF3E8C8, dim: 0xA89E80,
           accent: 0xC99A3C, on_accent: 0x180F00, link: 0xE0B55C, error: 0xFF9C8A,
           line: None, mark: Mark::Moon, mark_color: 0xC99A3C },
];

impl Skin {
    pub fn by_name(name: &str) -> Skin {
        // the old dojo may be written in kanji or kana
        if name.contains("道場") || name.contains("どうじょう") {
            return SKINS[0];
        }
        // lower case, no accents, letters only
        let plain: String = name
            .to_lowercase()
            .chars()
            .map(|c| match c {
                'á' => 'a',
                'é' => 'e',
                'í' => 'i',
                'ó' => 'o',
                'ú' => 'u',
                c => c,
            })
            .filter(|c| c.is_ascii_alphabetic())
            .collect();
        // the longest id wins, so "securitydojo" is not taken for "dojo"
        let found = SKINS.iter().filter(|s| plain.contains(s.id)).max_by_key(|s| s.id.len());
        *found.unwrap_or_else(|| SKINS.iter().find(|s| s.id == DEFAULT).unwrap_or(&SKINS[0]))
    }

    /// Light themes darken what is under the pointer, dark ones lighten it.
    pub fn hovered(&self, c: u32) -> u32 {
        let light = (self.bg & 0xFF00) > 0x8000;
        super::mix(c, if light { 0x000000 } else { 0xFFFFFF }, 0.1)
    }

    /// The K of the logo in this theme's colour, for the themes that show it.
    pub fn emblem(&self, height: usize) -> Option<Logo> {
        match self.mark {
            Mark::Kyanite => logo::load(height).map(|l| l.painted(self.mark_color)),
            _ => None,
        }
    }

    /// Draw the line emblem centred on (cx, cy), `h` pixels tall. `back` is the
    /// colour behind it. Returns nothing for the K, which is a picture.
    pub fn draw_mark(&self, cv: &mut Canvas, cx: i32, cy: i32, h: i32, back: u32) {
        let c = self.mark_color;
        let (x, y, u) = (cx as f32, cy as f32, h as f32 / 2.0);
        let t = (h as f32 / 9.0).max(1.4);
        // a chain of strokes, in units of half the height from the centre
        let mut path = |pts: &[(f32, f32)], color: u32| {
            for p in pts.windows(2) {
                cv.line(x + p[0].0 * u, y + p[0].1 * u, x + p[1].0 * u, y + p[1].1 * u, t, color);
            }
        };
        match self.mark {
            Mark::Kyanite => {}
            Mark::Roof => {
                path(&[(-3.2, 0.5), (-2.0, 0.25), (-1.0, -0.15), (-0.4, -0.55), (0.4, -0.55), (1.0, -0.15), (2.0, 0.25), (3.2, 0.5)], c);
                path(&[(-0.45, -0.1), (-0.15, -0.4), (0.15, -0.1), (0.45, -0.4)], c);
            }
            Mark::Enso => {
                let arc: Vec<(f32, f32)> = (0..=24)
                    .map(|i| {
                        let a = (-35.0 + i as f32 * 12.5f32).to_radians();
                        (a.cos() * 0.85, a.sin() * 0.85)
                    })
                    .collect();
                path(&arc, c);
            }
            Mark::Diamond => {
                path(&[(0.0, -1.0), (1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)], c);
                path(&[(0.0, -0.4), (0.4, 0.0), (0.0, 0.4), (-0.4, 0.0), (0.0, -0.4)], c);
                path(&[(-1.9, 0.0), (-1.35, 0.0)], c);
                path(&[(1.35, 0.0), (1.9, 0.0)], c);
            }
            Mark::Wave => path(&[(-2.0, 0.5), (-1.3, 0.35), (-0.5, -0.65), (0.4, 0.4), (1.1, -0.1), (2.0, 0.5)], c),
            Mark::Flag => {
                let (w, fh) = ((h * 3 / 2).max(12), h.max(8));
                let (fx, fy) = (cx - w / 2, cy - fh / 2);
                cv.rect(fx - 1, fy - 1, w + 2, fh + 2, self.dim);
                cv.rect(fx, fy, w, fh, 0xFFFFFF);
                let band = w as f32 * 0.14;
                cv.round_with(fx, fy, w, fh, 0, |dx, dy| {
                    // the diagonal from the top left to the bottom right corner
                    let d = dx as f32 - (dy as f32 + 0.5) * w as f32 / fh as f32 + 0.5;
                    super::mix(0xFFFFFF, c, (band + 0.5 - d.abs()).clamp(0.0, 1.0))
                });
            }
            Mark::Star => {
                path(&[(0.0, -1.0), (0.22, -0.22), (1.0, 0.0), (0.22, 0.22), (0.0, 1.0), (-0.22, 0.22), (-1.0, 0.0), (-0.22, -0.22), (0.0, -1.0)], c);
            }
            Mark::Fleur => {
                path(&[(0.0, 1.0), (0.0, -0.4), (-0.3, -0.7), (0.0, -1.0), (0.3, -0.7), (0.0, -0.4)], c);
                path(&[(0.0, 0.35), (-0.5, -0.35), (-0.95, -0.1), (-0.7, 0.3)], c);
                path(&[(0.0, 0.35), (0.5, -0.35), (0.95, -0.1), (0.7, 0.3)], c);
                path(&[(-0.45, 0.4), (0.45, 0.4)], c);
            }
            Mark::Moon => {
                let r = u;
                cv.round_with(cx - h / 2, cy - h / 2, h, h, 0, |dx, dy| {
                    let at = |ox: f32, oy: f32| ((dx as f32 + 0.5 - ox).powi(2) + (dy as f32 + 0.5 - oy).powi(2)).sqrt();
                    let inside = (r + 0.5 - at(r, r)).clamp(0.0, 1.0);
                    let bite = (r * 0.85 + 0.5 - at(r * 1.55, r * 0.6)).clamp(0.0, 1.0);
                    super::mix(back, c, inside * (1.0 - bite))
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_matched_loosely_and_unknown_ones_get_dojo() {
        for (given, want) in [
            ("dojo", "dojo"),
            ("kyanite", "kyanite"),
            ("Samurái", "samurai"),
            ("Illas Cíes", "cies"),
            ("illas-cies", "cies"),
            ("Bandeira", "bandeira"),
            ("something-new", "securitydojo"),
            ("Security Dojo", "securitydojo"),
            ("security-dojo", "securitydojo"),
            ("道場", "dojo"),
            ("", "securitydojo"),
        ] {
            assert_eq!(Skin::by_name(given).id, want, "{}", given);
        }
        for s in SKINS {
            assert_eq!(Skin::by_name(s.id).id, s.id);
        }
    }
}
