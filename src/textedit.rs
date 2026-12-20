//! A one-line text field model (for the rename / new folder prompt): the text,
//! a cursor and the keys that edit it. Only `std`.

pub const KS_BACKSPACE: u32 = 0xff08;
pub const KS_TAB: u32 = 0xff09;
pub const KS_RETURN: u32 = 0xff0d;
pub const KS_ESCAPE: u32 = 0xff1b;
pub const KS_HOME: u32 = 0xff50;
pub const KS_LEFT: u32 = 0xff51;
pub const KS_UP: u32 = 0xff52;
pub const KS_RIGHT: u32 = 0xff53;
pub const KS_DOWN: u32 = 0xff54;
pub const KS_END: u32 = 0xff57;
pub const KS_KP_ENTER: u32 = 0xff8d;
pub const KS_F2: u32 = 0xffbf;
pub const KS_F5: u32 = 0xffc2;
pub const KS_DELETE: u32 = 0xffff;

/// The character a keysym types, if any (Latin-1 and Unicode keysyms).
pub fn keysym_char(sym: u32) -> Option<char> {
    match sym {
        0x20..=0x7e | 0xa0..=0xff => char::from_u32(sym),
        0x0100_0100..=0x0110_ffff => char::from_u32(sym - 0x0100_0000),
        _ => None,
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Edit {
    Changed,
    Enter,
    Escape,
    Nothing,
}

pub struct TextEdit {
    pub text: String,
    /// Cursor position in characters.
    pub cur: usize,
}

impl TextEdit {
    pub fn new(s: &str) -> TextEdit {
        TextEdit {
            text: s.to_string(),
            cur: s.chars().count(),
        }
    }

    fn len(&self) -> usize {
        self.text.chars().count()
    }

    fn byte_at(&self, ci: usize) -> usize {
        self.text
            .char_indices()
            .nth(ci)
            .map(|(b, _)| b)
            .unwrap_or(self.text.len())
    }

    /// The text before the cursor (to place the caret on screen).
    pub fn before_cursor(&self) -> &str {
        &self.text[..self.byte_at(self.cur)]
    }

    pub fn key(&mut self, sym: u32, ctrl: bool) -> Edit {
        match sym {
            KS_RETURN | KS_KP_ENTER => return Edit::Enter,
            KS_ESCAPE => return Edit::Escape,
            KS_BACKSPACE => {
                if self.cur == 0 {
                    return Edit::Nothing;
                }
                let (a, b) = (self.byte_at(self.cur - 1), self.byte_at(self.cur));
                self.text.replace_range(a..b, "");
                self.cur -= 1;
                return Edit::Changed;
            }
            KS_DELETE => {
                if self.cur >= self.len() {
                    return Edit::Nothing;
                }
                let (a, b) = (self.byte_at(self.cur), self.byte_at(self.cur + 1));
                self.text.replace_range(a..b, "");
                return Edit::Changed;
            }
            KS_LEFT => {
                self.cur = self.cur.saturating_sub(1);
                return Edit::Changed;
            }
            KS_RIGHT => {
                self.cur = (self.cur + 1).min(self.len());
                return Edit::Changed;
            }
            KS_HOME => {
                self.cur = 0;
                return Edit::Changed;
            }
            KS_END => {
                self.cur = self.len();
                return Edit::Changed;
            }
            _ => {}
        }
        if ctrl {
            match keysym_char(sym) {
                Some('a') | Some('A') => self.cur = 0,
                Some('e') | Some('E') => self.cur = self.len(),
                Some('u') | Some('U') => {
                    let b = self.byte_at(self.cur);
                    self.text.replace_range(..b, "");
                    self.cur = 0;
                }
                _ => return Edit::Nothing,
            }
            return Edit::Changed;
        }
        match keysym_char(sym) {
            Some(c) => {
                let b = self.byte_at(self.cur);
                self.text.insert(b, c);
                self.cur += 1;
                Edit::Changed
            }
            None => Edit::Nothing,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typ(e: &mut TextEdit, s: &str) {
        for c in s.chars() {
            e.key(c as u32, false);
        }
    }

    #[test]
    fn typing_and_cursor() {
        let mut e = TextEdit::new("ab");
        typ(&mut e, "cd");
        assert_eq!(e.text, "abcd");
        e.key(KS_LEFT, false);
        e.key(KS_LEFT, false);
        typ(&mut e, "X");
        assert_eq!(e.text, "abXcd");
        assert_eq!(e.before_cursor(), "abX");
        e.key(KS_HOME, false);
        assert_eq!(e.key(KS_BACKSPACE, false), Edit::Nothing);
        e.key(KS_DELETE, false);
        assert_eq!(e.text, "bXcd");
        e.key(KS_END, false);
        e.key(KS_BACKSPACE, false);
        assert_eq!(e.text, "bXc");
    }

    #[test]
    fn unicode_is_by_characters() {
        let mut e = TextEdit::new("");
        e.key(0xf1, false); // ñ (Latin-1 keysym)
        e.key(0x0100_20ac, false); // € (Unicode keysym)
        typ(&mut e, "z");
        assert_eq!(e.text, "ñ€z");
        e.key(KS_LEFT, false);
        e.key(KS_BACKSPACE, false);
        assert_eq!(e.text, "ñz");
        assert_eq!(e.before_cursor(), "ñ");
    }

    #[test]
    fn enter_escape_and_ctrl() {
        let mut e = TextEdit::new("hello world");
        assert_eq!(e.key(KS_RETURN, false), Edit::Enter);
        assert_eq!(e.key(KS_ESCAPE, false), Edit::Escape);
        e.key('a' as u32, true);
        assert_eq!(e.cur, 0);
        e.key('e' as u32, true);
        assert_eq!(e.cur, 11);
        e.key(KS_LEFT, false);
        e.key('u' as u32, true);
        assert_eq!(e.text, "d");
        assert_eq!(e.key('q' as u32, true), Edit::Nothing);
        assert_eq!(e.key(0xffe1, false), Edit::Nothing); // Shift_L
    }
}
