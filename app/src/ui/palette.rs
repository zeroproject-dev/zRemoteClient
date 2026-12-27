use iced::{Color, color};
pub struct Palette {
    pub bg: Color,
    pub side: Color,
    pub panel: Color,
    pub raised: Color,
    pub selected: Color,
    pub text: Color,
    pub muted: Color,
    pub line: Color,
    pub edge: Color,
    pub link: Color,
    pub cta: Color,
    pub focus: Color,
    pub ok: Color,
    pub warn: Color,
    pub err: Color,
    pub accent_hover: Color,
    pub accent_pressed: Color,
    pub selected_hover: Color,
    pub selection: Color,
    pub scrim: Color,
}
const DARK: Palette = Palette {
    bg: color!(0x09090c),
    side: color!(0x111015),
    panel: color!(0x18161f),
    raised: color!(0x211d2b),
    selected: color!(0x2a1d42),
    text: color!(0xf2eff7),
    muted: color!(0xb4abbf),
    line: color!(0x2e2938),
    edge: color!(0x3c3549),
    link: color!(0xd9c8ff),
    cta: color!(0x6d36cc),
    focus: color!(0xa78bfa),
    ok: color!(0x44d69b),
    warn: color!(0xffc778),
    err: color!(0xff858b),
    accent_hover: color!(0x793ed9),
    accent_pressed: color!(0x5926ae),
    selected_hover: color!(0x403358),
    selection: color!(0x55417d),
    scrim: Color::from_rgba(0., 0., 0., 0.5),
};
const LIGHT: Palette = Palette {
    bg: color!(0xf7f8fb),
    side: color!(0xeff1f6),
    panel: color!(0xffffff),
    raised: color!(0xe3e6ee),
    selected: color!(0xe7defb),
    text: color!(0x191925),
    muted: color!(0x525667),
    line: color!(0xd8dce6),
    edge: color!(0xa7aebf),
    link: color!(0x50229c),
    cta: color!(0x6331bd),
    focus: color!(0x6231b9),
    ok: color!(0x006b49),
    warn: color!(0x855000),
    err: color!(0xaa2639),
    accent_hover: color!(0x5724aa),
    accent_pressed: color!(0x441e88),
    selected_hover: color!(0xdacbf9),
    selection: color!(0xd4c4fa),
    scrim: Color::from_rgba(0.08, 0.09, 0.16, 0.34),
};
pub fn colors() -> &'static Palette {
    if crate::locale::light() {
        &LIGHT
    } else {
        &DARK
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn luminance(color: Color) -> f32 {
        let [r, g, b, _] = color.into_linear();
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }
    fn contrast(a: Color, b: Color) -> f32 {
        let (x, y) = (luminance(a), luminance(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }
    #[test]
    fn text_contrast_on_both_themes() {
        for p in [&DARK, &LIGHT] {
            for bg in [p.bg, p.side, p.panel, p.raised, p.selected] {
                for fg in [p.text, p.muted, p.link, p.ok, p.warn, p.err, p.focus] {
                    assert!(contrast(fg, bg) >= 4.5, "{fg:?} on {bg:?}");
                }
            }
            for bg in [p.cta, p.accent_hover, p.accent_pressed] {
                assert!(contrast(Color::WHITE, bg) >= 4.5);
            }
        }
    }
}
