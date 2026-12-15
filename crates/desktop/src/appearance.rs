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

fn luminance(c: Color) -> f32 {
    let channel = |s: f32| if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) };
    0.2126 * channel(c.r) + 0.7152 * channel(c.g) + 0.0722 * channel(c.b)
}

pub fn ink(bg: Color) -> Color {
    if luminance(bg) > 0.179 { rgba(0, 0, 0, 1.0) } else { rgba(255, 255, 255, 1.0) }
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

/// Preserve a readable foreground. Otherwise strengthen it toward black or white,
/// including its opacity, until it clears the requested contrast on the actual fill.
pub fn readable(fg: Color, bg: Color, floor: f32) -> Color {
    let l = luminance(bg) + 0.05;
    let fits = |c: Color| {
        let v = luminance(mix(bg, c, c.a)) + 0.05;
        v.max(l) >= floor * v.min(l)
    };
    if fits(fg) {
        return fg;
    }
    let end = ink(bg);
    for i in 1..8 {
        let t = i as f32 / 8.0;
        let c = Color { a: fg.a + (1.0 - fg.a) * t, ..mix(fg, end, t) };
        if fits(c) {
            return c;
        }
    }
    end
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scheme_tint_keeps_transparent_and_solid_endpoints() {
        assert_eq!(glass_alpha(0.0), 0.0);
        assert_eq!(glass_alpha(1.0), 1.0);
        assert!(glass_alpha(0.92) > 0.99);
    }

    #[test]
    fn title_ink_survives_switching_to_an_opposite_tab() {
        for v in 0..=255 {
            let bg = rgba(v, v, v, 1.0);
            for fg in [rgba(76, 79, 105, 0.62), rgba(205, 214, 244, 0.6)] {
                let c = readable(fg, bg, 4.5);
                let a = luminance(mix(bg, c, c.a)) + 0.05;
                let b = luminance(bg) + 0.05;
                assert!(a.max(b) / a.min(b) >= 4.5);
            }
        }
    }
}
