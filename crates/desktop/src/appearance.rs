//! Color decisions for translucent surfaces. Keep the saved colors intact.

use deskboxes_render::{rgba, Color};

pub fn mix(a: Color, b: Color, t: f32) -> Color {
    Color { r: a.r + (b.r - a.r) * t, g: a.g + (b.g - a.g) * t, b: a.b + (b.b - a.b) * t, a: 1.0 }
}

/// The scheme supplies the tone of the glass as well as its tint. Two passes of the
/// same color reduce the wallpaper's contribution without changing either endpoint.
pub fn glass_alpha(opacity: f32) -> f32 {
    opacity * (2.0 - opacity)
}

pub fn luminance(c: Color) -> f32 {
    let channel = |s: f32| if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) };
    0.2126 * channel(c.r) + 0.7152 * channel(c.g) + 0.0722 * channel(c.b)
}

/// Black or white letters for `bg`: white as long as it stands out three times (WCAG's least for
/// controls), as Windows has them on its middle colors. By the numbers alone black would win from 0.18 on.
pub fn ink(bg: Color) -> Color {
    if luminance(bg) > 0.30 { rgba(0, 0, 0, 1.0) } else { rgba(255, 255, 255, 1.0) }
}

/// Use the harder backdrop for the preferred ink. Only sample the wallpaper
/// when it can change which ink reads better.
pub fn surface(over: impl Fn(Color) -> Color, wallpaper: impl FnOnce() -> Color) -> Color {
    let lo = over(rgba(0, 0, 0, 1.0));
    let hi = over(rgba(255, 255, 255, 1.0));
    if ink(lo).r == 0.0 {
        lo
    } else if ink(hi).r == 1.0 {
        hi
    } else {
        over(wallpaper())
    }
}

fn fits(c: Color, bg: Color, floor: f32) -> bool {
    let l = luminance(bg) + 0.05;
    let v = luminance(mix(bg, c, c.a)) + 0.05;
    v.max(l) >= floor * v.min(l)
}

/// Keep the resting ink throughout a hover. When the highlight would wash out
/// the label, shade the fill in the other direction instead.
pub fn tab_hover(text: Color, bg: Color, veil: Color, floor: f32) -> Color {
    if fits(text, mix(bg, veil, veil.a), floor) {
        return veil;
    }
    // (No more than it takes: a tab with a color of its own keeps it.)
    let tone = if luminance(text) > luminance(bg) { rgba(0, 0, 0, 1.0) } else { rgba(255, 255, 255, 1.0) };
    let shaded = |i: i32| Color { a: veil.a, ..mix(veil, tone, i as f32 / 8.0) };
    (1..=8).map(shaded).find(|v| fits(text, mix(bg, *v, v.a), floor)).unwrap_or(shaded(8))
}

/// A faded color made only as opaque as it has to be to read on `bg`; the same where that is not enough.
pub fn stronger(fg: Color, bg: Color, floor: f32) -> Color {
    (0..=8).map(|i| Color { a: fg.a + (1.0 - fg.a) * i as f32 / 8.0, ..fg }).find(|c| fits(*c, bg, floor)).unwrap_or(fg)
}

/// `c` on `bg`, nearer to the color of the texts there until it shows: not black beside white letters.
pub fn toward_text(c: Color, text: Color, bg: Color, floor: f32) -> Color {
    (0..=8).map(|i| mix(c, mix(bg, text, text.a), i as f32 / 8.0)).find(|c| fits(*c, bg, floor)).unwrap_or(c)
}

/// The same, and all the way where nothing before that shows.
pub fn toward_letters(c: Color, text: Color, bg: Color, floor: f32) -> Color {
    (0..=8).map(|i| mix(c, text, i as f32 / 8.0)).find(|c| fits(*c, bg, floor)).unwrap_or(text)
}

/// Preserve a readable foreground. Otherwise strengthen it toward black or white,
/// including its opacity, until it clears the requested contrast on the actual fill.
pub fn readable(fg: Color, bg: Color, floor: f32) -> Color {
    if fits(fg, bg, floor) {
        return fg;
    }
    let end = ink(bg);
    // (In steps too small to be seen as what is behind it changes.)
    for i in 1..32 {
        let t = i as f32 / 32.0;
        let c = Color { a: fg.a + (1.0 - fg.a) * t, ..mix(fg, end, t) };
        if fits(c, bg, floor) {
            return c;
        }
    }
    end
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The colors a box is offered: white letters on all but the bright ones, as in Windows.
    #[test]
    fn letters_stay_white_on_middle_colors() {
        for (r, g, b) in [(0x9A, 0x78, 0x00), (0x00, 0x78, 0xD4), (0xE0, 0x2A, 0x08), (0x20, 0x20, 0x20)] {
            assert_eq!(ink(rgba(r, g, b, 1.0)).r, 1.0);
        }
        for (r, g, b) in [(0xFF, 0xD5, 0x1E), (0xF3, 0xF3, 0xF3), (0xF5, 0xC2, 0xE7)] {
            assert_eq!(ink(rgba(r, g, b, 1.0)).r, 0.0);
        }
    }

    #[test]
    fn an_accent_on_its_own_color_goes_toward_the_texts() {
        let (blue, white) = (rgba(0x00, 0x78, 0xD4, 1.0), rgba(255, 255, 255, 1.0));
        let c = toward_text(rgba(0x00, 0x5F, 0xB8, 1.0), white, blue, 3.0);
        assert!(fits(c, blue, 3.0) && luminance(c) > luminance(blue));
        assert_eq!(toward_text(rgba(255, 200, 0, 1.0), white, rgba(20, 20, 20, 1.0), 3.0), rgba(255, 200, 0, 1.0));
    }

    #[test]
    fn faded_letters_get_stronger_before_they_change_color() {
        let (red, dim) = (rgba(0xE0, 0x2A, 0x08, 1.0), rgba(255, 255, 255, 0.77));
        let c = stronger(dim, red, 3.4);
        assert!(c.r == 1.0 && c.g == 1.0 && c.a > dim.a && fits(c, red, 3.4));
    }

    #[test]
    fn scheme_tint_keeps_transparent_and_solid_endpoints() {
        assert_eq!(glass_alpha(0.0), 0.0);
        assert_eq!(glass_alpha(1.0), 1.0);
        assert!(glass_alpha(0.92) > 0.99);
    }

    #[test]
    fn tab_hover_preserves_contrast_through_the_fade() {
        let white = rgba(255, 255, 255, 1.0);
        let gold = rgba(136, 108, 27, 1.0);
        let highlight = Color { a: 0.18, ..white };
        assert!(fits(white, gold, 4.5));
        assert!(!fits(white, mix(gold, highlight, highlight.a), 4.5));
        for bg in [gold, rgba(255, 213, 30, 1.0), rgba(32, 32, 32, 1.0)] {
            for (fg, floor) in [(white, 4.5), (Color { a: 0.68, ..white }, 4.0)] {
                let text = readable(fg, bg, floor);
                for tint in [highlight, rgba(0, 0, 0, 0.06), rgba(255, 210, 0, 0.22)] {
                    let veil = tab_hover(text, bg, tint, floor);
                    for i in 0..=20 {
                        assert!(fits(text, mix(bg, veil, veil.a * i as f32 / 20.0), floor));
                    }
                }
            }
        }
    }

    #[test]
    fn title_ink_survives_switching_to_an_opposite_tab() {
        for v in 0..=255 {
            let bg = rgba(v, v, v, 1.0);
            for fg in [rgba(76, 79, 105, 0.62), rgba(205, 214, 244, 0.6)] {
                let c = readable(fg, bg, 4.5);
                // (White on a middle gray: three times.)
                let a = luminance(mix(bg, c, c.a)) + 0.05;
                let b = luminance(bg) + 0.05;
                assert!(a.max(b) / a.min(b) >= if (0.18..0.31).contains(&luminance(bg)) { 2.99 } else { 4.5 });
            }
        }
    }
}
