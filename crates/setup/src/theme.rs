//! Colors: the WinUI 3 (Fluent) theme resources the settings window uses, in light and dark, and
//! the Windows accent color (Settings › Personalization › Colors), so setup looks like the rest of
//! Deskboxes and like Windows Settings.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct C {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl C {
    pub const fn rgba(r: u8, g: u8, b: u8, a: f32) -> C {
        C { r: r as f32 / 255.0, g: g as f32 / 255.0, b: b as f32 / 255.0, a }
    }
    pub const fn white(a: f32) -> C {
        C::rgba(255, 255, 255, a)
    }
    pub const fn black(a: f32) -> C {
        C::rgba(0, 0, 0, a)
    }
    pub fn with_a(self, a: f32) -> C {
        C { a, ..self }
    }
    pub fn mul_a(self, k: f32) -> C {
        C { a: self.a * k, ..self }
    }
    /// Straight-alpha mix of two colors (for hover transitions).
    pub fn lerp(self, o: C, t: f32) -> C {
        let t = t.clamp(0.0, 1.0);
        C { r: self.r + (o.r - self.r) * t, g: self.g + (o.g - self.g) * t, b: self.b + (o.b - self.b) * t, a: self.a + (o.a - self.a) * t }
    }
}

#[derive(Clone, Debug)]
pub struct Theme {
    pub contrast: bool,
    pub dark: bool,
    /// Solid background when Mica is not available (Mica's own fallback color).
    pub base: C,
    pub text1: C,
    pub text2: C,
    pub text3: C,
    pub text_disabled: C,
    pub control: C,
    pub control_hover: C,
    pub control_pressed: C,
    pub control_disabled: C,
    pub control_stroke: C,
    /// The stronger edge of a button's elevation border (bottom in light, top in dark).
    pub control_stroke_edge: C,
    pub card: C,
    pub card_stroke: C,
    pub layer_alt: C,
    pub subtle_hover: C,
    pub subtle_pressed: C,
    pub strong: C,
    pub alt2: C,
    pub alt3: C,
    pub alt4: C,
    pub accent: C,
    pub accent_hover: C,
    pub accent_pressed: C,
    pub accent_disabled: C,
    pub accent_light1: C,
    pub accent_dark1: C,
    pub on_accent: C,
    pub on_accent_pressed: C,
    pub on_accent_disabled: C,
    pub on_accent_stroke_top: C,
    pub on_accent_stroke_bottom: C,
    pub focus_outer: C,
    pub focus_inner: C,
    pub critical: C,
    pub critical_dark: C,
}

/// Accent shades from Windows' AccentPalette registry value (light3, light2, light1, accent,
/// dark1, dark2, dark3 — the same palette UISettings reads, without loading the WinRT runtime).
/// Defaults: Windows' default blue.
fn accents() -> (C, C, C, C) {
    let pal = deskboxes_shell::reg::get_binary(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent", "AccentPalette")
        .filter(|p| p.len() >= 20);
    match pal {
        Some(p) => {
            let at = |i: usize| C::rgba(p[i], p[i + 1], p[i + 2], 1.0);
            (at(4), at(8), at(16), at(12))
        }
        None => (C::rgba(0x99, 0xEB, 0xFF, 1.0), C::rgba(0x4C, 0xC2, 0xFF, 1.0), C::rgba(0x00, 0x5F, 0xB8, 1.0), C::rgba(0x00, 0x78, 0xD4, 1.0)),
    }
}

impl Theme {
    // Keep the user's foreground/background pairs intact, including on
    // custom light contrast themes where highlighted text may be black.
    fn contrast(window: C, text: C, button: C, label: C, highlight: C, selected: C, disabled: C) -> Theme {
        Theme {
            contrast: true,
            dark: window.r * 0.213 + window.g * 0.715 + window.b * 0.072 < 0.5,
            base: window,
            text1: text,
            text2: text,
            text3: text,
            text_disabled: disabled,
            control: button,
            control_hover: highlight,
            control_pressed: highlight,
            control_disabled: window,
            control_stroke: label,
            control_stroke_edge: label,
            card: window,
            card_stroke: text,
            layer_alt: window,
            subtle_hover: highlight,
            subtle_pressed: highlight,
            strong: text,
            alt2: window,
            alt3: window,
            alt4: window,
            accent: highlight,
            accent_hover: highlight,
            accent_pressed: highlight,
            accent_disabled: window,
            accent_light1: highlight,
            accent_dark1: highlight,
            on_accent: selected,
            on_accent_pressed: selected,
            on_accent_disabled: disabled,
            on_accent_stroke_top: text,
            on_accent_stroke_bottom: text,
            focus_outer: text,
            focus_inner: window,
            critical: highlight,
            critical_dark: highlight,
        }
    }

    fn system_contrast() -> Option<Theme> {
        use windows::Win32::Graphics::Gdi::*;
        use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
        use windows::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS};
        let mut hc = HIGHCONTRASTW { cbSize: std::mem::size_of::<HIGHCONTRASTW>() as u32, ..Default::default() };
        unsafe {
            SystemParametersInfoW(SPI_GETHIGHCONTRAST, hc.cbSize, Some(&mut hc as *mut _ as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)).ok()?;
        }
        if !hc.dwFlags.contains(HCF_HIGHCONTRASTON) {
            return None;
        }
        let color = |index| {
            let [r, g, b, _] = unsafe { GetSysColor(index) }.to_le_bytes();
            C::rgba(r, g, b, 1.0)
        };
        Some(Self::contrast(color(COLOR_WINDOW), color(COLOR_WINDOWTEXT), color(COLOR_BTNFACE), color(COLOR_BTNTEXT),
                            color(COLOR_HIGHLIGHT), color(COLOR_HIGHLIGHTTEXT), color(COLOR_GRAYTEXT)))
    }

    pub fn current() -> Theme {
        if let Some(theme) = Self::system_contrast() {
            return theme;
        }
        // DBX_SETUP_THEME=light|dark: tests (screenshots of both themes without changing Windows).
        let dark = match std::env::var("DBX_SETUP_THEME").as_deref() {
            Ok("light") => false,
            Ok("dark") => true,
            _ => !deskboxes_shell::reg::apps_use_light_theme(),
        };
        let (light2, light1, dark1, _accent) = accents();
        if dark {
            Theme {
                contrast: false,
                dark,
                base: C::rgba(0x20, 0x20, 0x20, 1.0),
                text1: C::white(1.0),
                text2: C::white(0.786),
                text3: C::white(0.545),
                text_disabled: C::white(0.363),
                control: C::white(0.0605),
                control_hover: C::white(0.0837),
                control_pressed: C::white(0.0326),
                control_disabled: C::white(0.0419),
                control_stroke: C::white(0.0698),
                control_stroke_edge: C::white(0.093),
                card: C::white(0.0512),
                card_stroke: C::black(0.1),
                layer_alt: C::rgba(0x3A, 0x3A, 0x3A, 0.45),
                subtle_hover: C::white(0.0605),
                subtle_pressed: C::white(0.0419),
                strong: C::white(0.5442),
                alt2: C::black(0.1),
                alt3: C::white(0.0419),
                alt4: C::white(0.0698),
                accent: light2,
                accent_hover: light2.with_a(0.9),
                accent_pressed: light2.with_a(0.8),
                accent_disabled: C::white(0.1581),
                accent_light1: light1,
                accent_dark1: dark1,
                on_accent: C::black(1.0),
                on_accent_pressed: C::black(0.5),
                on_accent_disabled: C::white(0.5302),
                on_accent_stroke_top: C::white(0.08),
                on_accent_stroke_bottom: C::black(0.14),
                focus_outer: C::white(1.0),
                focus_inner: C::black(0.7),
                critical: C::rgba(0xFF, 0x99, 0xA4, 1.0),
                critical_dark: C::rgba(0xC4, 0x2B, 0x1C, 1.0),
            }
        } else {
            Theme {
                contrast: false,
                dark,
                base: C::rgba(0xF3, 0xF3, 0xF3, 1.0),
                text1: C::black(0.8956),
                text2: C::black(0.6063),
                text3: C::black(0.4458),
                text_disabled: C::black(0.3614),
                control: C::white(0.7),
                control_hover: C::rgba(0xF9, 0xF9, 0xF9, 0.5),
                control_pressed: C::rgba(0xF9, 0xF9, 0xF9, 0.3),
                control_disabled: C::rgba(0xF9, 0xF9, 0xF9, 0.3),
                control_stroke: C::black(0.0578),
                control_stroke_edge: C::black(0.1622),
                card: C::white(0.7),
                card_stroke: C::black(0.0578),
                layer_alt: C::white(0.7),
                subtle_hover: C::black(0.0373),
                subtle_pressed: C::black(0.0241),
                strong: C::black(0.4458),
                alt2: C::black(0.0241),
                alt3: C::black(0.0578),
                alt4: C::black(0.0924),
                accent: dark1,
                accent_hover: dark1.with_a(0.9),
                accent_pressed: dark1.with_a(0.8),
                accent_disabled: C::black(0.2169),
                accent_light1: light1,
                accent_dark1: dark1,
                on_accent: C::white(1.0),
                on_accent_pressed: C::white(0.7),
                on_accent_disabled: C::white(1.0),
                on_accent_stroke_top: C::white(0.08),
                on_accent_stroke_bottom: C::black(0.4),
                focus_outer: C::black(0.8956),
                focus_inner: C::white(0.7),
                critical: C::rgba(0xC4, 0x2B, 0x1C, 1.0),
                critical_dark: C::rgba(0x9E, 0x1C, 0x10, 1.0),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contrast_preserves_system_color_pairs_on_light_and_dark_backgrounds() {
        let highlight = C::rgba(255, 215, 0, 1.0);
        let selected = C::black(1.0);
        for (window, text) in [(C::white(1.0), C::black(1.0)), (C::black(1.0), C::white(1.0))] {
            let th = Theme::contrast(window, text, window, text, highlight, selected, text);
            assert!(th.contrast);
            assert_eq!(th.dark, window == C::black(1.0));
            assert_eq!((th.card, th.text2), (window, text));
            assert_eq!((th.accent, th.on_accent), (highlight, selected));
            assert_eq!((th.focus_outer, th.focus_inner), (text, window));
        }
    }
}
