//! How much of the screen the bars of each theme take. Shared by the panel
//! (desktop icons, menus, the store window) and by the Openbox configuration
//! (maximised windows stay clear of the bars).

/// One "design pixel" of the bar layouts on screen. At the default GUI size of
/// KyaniteAndroid (150 %) it is about one real pixel.
pub fn unit(scale: f32) -> f32 {
    (scale * 0.7).max(0.5)
}

/// Sizes of the bars, in design pixels.
pub mod size {
    pub const DOJO_W: f32 = 66.0;
    pub const KYANITE_H: f32 = 60.0;
    pub const PANEL_W: f32 = 178.0;
    pub const SAMURAI_TOP: f32 = 50.0;
    pub const SAMURAI_BOTTOM: f32 = 46.0;
    pub const CIES_W: f32 = 136.0;
    pub const CIES_BOTTOM: f32 = 66.0;
    pub const BANDEIRA_H: f32 = 48.0;
    pub const MEIGAS_TOP: f32 = 60.0;
    pub const MEIGAS_BOTTOM: f32 = 56.0;
    pub const SARGADELOS_H: f32 = 66.0;
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Margins {
    pub left: i32,
    pub right: i32,
    pub top: i32,
    pub bottom: i32,
}

/// The screen edges kept free for the bars of `theme`. `top` and `bottom` are
/// the two switches of the configuration; themes with a single bar show it when
/// either is on.
pub fn margins(theme: &str, top: bool, bottom: bool, scale: f32) -> Margins {
    let u = unit(scale);
    let px = |v: f32| (v * u).round() as i32;
    let any = top || bottom;
    let on = |b: bool, v: f32| if b { px(v) } else { 0 };
    let mut m = Margins::default();
    let id = crate::store::skin::Skin::by_name(theme).id;
    if let Some(look) = crate::looks::by_id(id) {
        let (t, b, left, right) = look.sizes();
        m.top = on(top, t);
        m.bottom = on(bottom, b);
        // side bars follow either switch
        m.left = on(any, left);
        m.right = on(any, right);
        return m;
    }
    match id {
        "kyanite" => m.bottom = on(any, size::KYANITE_H),
        "panel" => m.right = on(any, size::PANEL_W),
        "samurai" => {
            m.top = on(top, size::SAMURAI_TOP);
            m.bottom = on(bottom, size::SAMURAI_BOTTOM);
        }
        // no bar at all
        "washi" => {}
        "cies" => {
            m.right = on(top, size::CIES_W);
            m.bottom = on(bottom, size::CIES_BOTTOM);
        }
        "bandeira" => m.top = on(any, size::BANDEIRA_H),
        "meigas" => {
            m.top = on(top, size::MEIGAS_TOP);
            m.bottom = on(bottom, size::MEIGAS_BOTTOM);
        }
        "sargadelos" => m.bottom = on(any, size::SARGADELOS_H),
        _ => m.left = on(any, size::DOJO_W),
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_theme_has_its_own_edges() {
        let m = margins("dojo", true, true, 1.5);
        assert!(m.left > 0 && m.top == 0 && m.bottom == 0 && m.right == 0);
        assert!(margins("panel", true, true, 1.5).right > 0);
        assert_eq!(margins("washi", true, true, 1.5), Margins::default());
        // unknown themes are Security Dojo: a bar above and one below
        assert_eq!(margins("nope", true, true, 1.5), margins("securitydojo", true, true, 1.5));
        assert!(margins("nope", true, true, 1.5).top > 0);
        // both switches off: nothing kept
        assert_eq!(margins("meigas", false, false, 1.5), Margins::default());
        assert_eq!(margins("meigas", false, true, 1.5).top, 0);
    }
}
