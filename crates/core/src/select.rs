//! How icons pointed at and selected are marked (Settings › Look › Selection).

use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

/// The strengths a gray mark has in the classic look; other strengths scale from these.
pub const BASE_HOVER: f32 = 0.12;
pub const BASE_STRENGTH: f32 = 0.25;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SelectSettings {
    /// "" = one mark around an icon and its name, "apart" = a shade behind the icon and its name on a label.
    pub shape: String,
    /// Color of a selected icon's mark: "" = gray, "accent", "box" (the box's color) or "#RRGGBB".
    pub color: String,
    /// Color while pointing at an icon: "same" = the selected color, else as `color`.
    pub hover_color: String,
    /// Corner radius in DIPs.
    pub radius: f32,
    /// How strong the mark is while pointing at an icon, 0..1.
    pub hover: f32,
    /// How strong the mark of a selected icon is, 0..1.
    pub strength: f32,
    /// "none", "selected" or "always" (pointing too).
    pub outline: String,
    /// Outline width in DIPs.
    pub outline_w: f32,
    /// "none", "fade" or "grow" (fade, and the icon pointed at grows a little).
    pub anim: String,
    /// The icon a drag would land on takes this style too (else Explorer's accent square).
    pub drop: bool,
    /// Pointing at a selected icon brightens its mark.
    pub brighten: bool,
}

/// A style preset.
pub struct SelectPreset {
    pub id: &'static str,
    pub shape: &'static str,
    pub color: &'static str,
    pub hover_color: &'static str,
    pub radius: f32,
    pub hover: f32,
    pub strength: f32,
    pub outline: &'static str,
    pub outline_w: f32,
    pub anim: &'static str,
    pub drop: bool,
    pub brighten: bool,
}

/// The presets, in the order the settings window shows them. "classic" is Explorer's look.
pub const SELECT_PRESETS: &[SelectPreset] = &[
    SelectPreset { id: "classic", shape: "", color: "", hover_color: "same", radius: 0.0, hover: BASE_HOVER, strength: BASE_STRENGTH, outline: "selected", outline_w: 1.0, anim: "none", drop: false, brighten: false },
    SelectPreset { id: "modern", shape: "", color: "", hover_color: "same", radius: 8.0, hover: BASE_HOVER, strength: BASE_STRENGTH, outline: "none", outline_w: 1.0, anim: "fade", drop: true, brighten: true },
    SelectPreset { id: "accent", shape: "", color: "accent", hover_color: "same", radius: 8.0, hover: 0.28, strength: 0.55, outline: "selected", outline_w: 1.0, anim: "fade", drop: true, brighten: true },
    SelectPreset { id: "outline", shape: "", color: "accent", hover_color: "same", radius: 8.0, hover: 0.04, strength: 0.12, outline: "always", outline_w: 1.5, anim: "fade", drop: true, brighten: true },
    SelectPreset { id: "frame", shape: "", color: "accent", hover_color: "", radius: 4.0, hover: 0.06, strength: 0.06, outline: "selected", outline_w: 2.0, anim: "fade", drop: true, brighten: true },
    SelectPreset { id: "lift", shape: "", color: "accent", hover_color: "", radius: 12.0, hover: 0.10, strength: 0.40, outline: "none", outline_w: 1.0, anim: "grow", drop: true, brighten: true },
    SelectPreset { id: "glass", shape: "apart", color: "accent", hover_color: "", radius: 5.0, hover: 0.0, strength: 0.30, outline: "selected", outline_w: 1.0, anim: "none", drop: true, brighten: false },
];

impl From<&SelectPreset> for SelectSettings {
    fn from(p: &SelectPreset) -> Self {
        SelectSettings {
            shape: p.shape.into(),
            color: p.color.into(),
            hover_color: p.hover_color.into(),
            radius: p.radius,
            hover: p.hover,
            strength: p.strength,
            outline: p.outline.into(),
            outline_w: p.outline_w,
            anim: p.anim.into(),
            drop: p.drop,
            brighten: p.brighten,
        }
    }
}

impl Default for SelectSettings {
    fn default() -> Self {
        SelectSettings::from(&SELECT_PRESETS[1])
    }
}

impl SelectSettings {
    /// The preset these settings are, if any. (The outline's width counts only where one shows.)
    pub fn preset(&self) -> Option<&'static str> {
        let near = |a: f32, b: f32| (a - b).abs() < 0.005;
        SELECT_PRESETS
            .iter()
            .find(|p| {
                p.shape == self.shape
                    && p.color == self.color
                    && p.hover_color == self.hover_color
                    && near(p.radius, self.radius)
                    && near(p.hover, self.hover)
                    && near(p.strength, self.strength)
                    && p.outline == self.outline
                    && (p.outline == "none" || near(p.outline_w, self.outline_w))
                    && p.anim == self.anim
                    && p.drop == self.drop
                    && p.brighten == self.brighten
            })
            .map(|p| p.id)
    }

    /// An icon and its name are marked each by itself.
    pub fn apart(&self) -> bool {
        self.shape == "apart"
    }

    /// The preset `id`.
    pub fn of(id: &str) -> SelectSettings {
        SELECT_PRESETS.iter().find(|p| p.id == id).map_or_else(Default::default, Into::into)
    }

    pub fn animates(&self) -> bool {
        self.anim != "none"
    }

    /// The color while pointing ("same" resolved).
    pub fn hover_pick(&self) -> &str {
        if self.hover_color == "same" {
            &self.color
        } else {
            &self.hover_color
        }
    }
}

/// The rectangle dragged to select icons (its own, whatever the icons' style).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BandSettings {
    /// "same" = the selected icons' color, else as `SelectSettings::color`.
    pub color: String,
    /// How strong its fill is, 0..1.
    pub strength: f32,
    /// Corner radius in DIPs.
    pub radius: f32,
    /// A line around it.
    pub line: bool,
}

impl Default for BandSettings {
    fn default() -> Self {
        BandSettings { color: "accent".into(), strength: 0.30, radius: 2.0, line: true }
    }
}

impl BandSettings {
    /// The one that goes with the style Glass: a light haze with a thin line, and square.
    pub fn glass() -> BandSettings {
        BandSettings { color: String::new(), strength: 0.24, radius: 0.0, line: true }
    }
}

/// A mark fading in, s.
pub const FADE_IN_S: f32 = 0.083;
/// A mark fading out, s.
pub const FADE_OUT_S: f32 = 0.167;

/// A level (0..1) on its way to another; turned around midway, it goes on from where it is.
#[derive(Clone, Copy, Debug)]
pub struct Ramp {
    from: f32,
    to: f32,
    t0: Instant,
}

impl Ramp {
    pub fn at(v: f32, now: Instant) -> Ramp {
        Ramp { from: v, to: v, t0: now }
    }

    pub fn target(&self) -> f32 {
        self.to
    }

    fn secs(&self) -> f32 {
        if self.to > self.from {
            FADE_IN_S
        } else {
            FADE_OUT_S
        }
    }

    pub fn value(&self, now: Instant) -> f32 {
        let t = (now.saturating_duration_since(self.t0).as_secs_f32() / self.secs()).min(1.0);
        self.from + (self.to - self.from) * (1.0 - (1.0 - t).powi(3))
    }

    pub fn running(&self, now: Instant) -> bool {
        self.from != self.to && now.saturating_duration_since(self.t0) < Duration::from_secs_f32(self.secs())
    }

    /// Go to `to` (nothing, if that is where it is going).
    pub fn go(&mut self, to: f32, now: Instant) {
        if to != self.to {
            *self = Ramp { from: self.value(now), to, t0: now };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modern_is_the_default_for_old_files() {
        let s: SelectSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(s.preset(), Some("modern"));
        let all: crate::Settings = serde_json::from_str("{\"schema\":1}").unwrap();
        assert_eq!(all.select, s);
        assert_eq!((all.band.color.as_str(), all.band.radius), ("accent", 2.0));
    }

    #[test]
    fn every_preset_is_recognized() {
        for p in SELECT_PRESETS {
            let mut s = SelectSettings::from(p);
            let j = serde_json::to_string(&s).unwrap();
            assert_eq!(serde_json::from_str::<SelectSettings>(&j).unwrap().preset(), Some(p.id));
            s.color = "#123456".into();
            assert_eq!(s.preset(), None);
        }
    }

    #[test]
    fn pointing_follows_the_selected_color() {
        let mut s = SelectSettings { color: "accent".into(), ..Default::default() };
        assert_eq!(s.hover_pick(), "accent");
        s.hover_color = String::new();
        assert_eq!(s.hover_pick(), "");
    }

    #[test]
    fn a_ramp_fades_and_turns_around_without_a_jump() {
        let t = Instant::now();
        let after = |s: f32| t + Duration::from_secs_f32(s);
        let mut r = Ramp::at(0.0, t);
        assert!(!r.running(t));
        r.go(1.0, t);
        assert!(r.running(after(0.05)) && r.value(t) == 0.0);
        let mid = r.value(after(0.05));
        assert!(mid > 0.0 && mid < 1.0);
        r.go(0.0, after(0.05));
        assert!((r.value(after(0.05)) - mid).abs() < 1e-6);
        assert!(r.running(after(0.2)));
        assert_eq!(r.value(after(0.5)), 0.0);
        assert!(!r.running(after(0.5)));
        // Going where it already goes does not start over.
        let before = r;
        r.go(0.0, after(0.6));
        assert_eq!(r.t0, before.t0);
    }
}
