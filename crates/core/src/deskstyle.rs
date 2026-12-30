//! The style of everything on the desktop (Settings › Desktop style): the usual one, or "Glass". Boxes, widgets, the
//! search field, the menus and the selected icons each have it or not.

use crate::menulook::MenuLook;
use crate::select::{BandSettings, SelectSettings};
use crate::model::{BoxLook, BoxModel, BoxStyle, LookSettings, MonitorLayout, Settings, Surface, Widget, WidgetDefaults, LOOK_PRESETS};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// What has a style.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    Boxes,
    Widgets,
    Search,
    Menus,
    /// How selected icons are marked.
    Icons,
}

pub const PARTS: [(Part, &str); 5] = [(Part::Boxes, "boxes"), (Part::Widgets, "widgets"), (Part::Search, "search"), (Part::Menus, "menus"), (Part::Icons, "icons")];

/// The corners of boxes and widgets in the style "Glass".
pub const GLASS_RADIUS: f32 = 22.0;

/// How the parts looked before they became glass: that comes back with the usual style.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BeforeGlass {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub boxes: Option<(LookSettings, BoxStyle, String)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub widgets: Option<(Option<WidgetDefaults>, bool)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub search: Option<BTreeMap<String, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub menus: Option<MenuLook>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icons: Option<(SelectSettings, BandSettings)>,
}

impl Settings {
    pub fn is_glass(&self, part: Part) -> bool {
        match part {
            Part::Boxes => self.default_style.surface() == Surface::Liquid && self.tabs.style == "glass",
            Part::Widgets => self.widget_theme == "glass",
            Part::Search => self.search.look("style") == "glass",
            Part::Menus => self.menu.glass,
            Part::Icons => self.select.apart(),
        }
    }

    /// `part` in the style "Glass", or as it was before (without that: as it comes).
    pub fn set_glass(&mut self, part: Part, on: bool) {
        if on == self.is_glass(part) {
            return;
        }
        let new = Settings::default();
        match part {
            Part::Boxes if on => {
                // (Half of it was glass already: that is no look to go back to.)
                if self.default_style.surface() != Surface::Liquid && self.tabs.style != "glass" {
                    self.before_glass.boxes = Some((self.look.clone(), self.default_style.clone(), self.tabs.style.clone()));
                }
                if let Some(p) = LOOK_PRESETS.iter().find(|p| p.id == "liquid") {
                    self.apply_box_preset(p);
                }
                self.tabs.style = "glass".into();
            }
            Part::Boxes => {
                let (look, style, tabs) = self.before_glass.boxes.take().unwrap_or((new.look, new.default_style, new.tabs.style));
                (self.look, self.default_style, self.tabs.style) = (look, style, tabs);
            }
            Part::Widgets if on => {
                self.before_glass.widgets = Some((self.widget_defaults.clone(), self.widget_match_boxes));
                let mut style = self.widget_style().clone();
                style.clear = None;
                self.widget_defaults = Some(WidgetDefaults { style, radius: GLASS_RADIUS, surface: Surface::Liquid.name().into() });
                (self.widget_match_boxes, self.widget_theme) = (false, "glass".into());
            }
            Part::Widgets => {
                let (defaults, matched) = self.before_glass.widgets.take().unwrap_or((new.widget_defaults, new.widget_match_boxes));
                (self.widget_defaults, self.widget_match_boxes, self.widget_theme) = (defaults, matched, String::new());
            }
            Part::Search if on => {
                self.before_glass.search = Some(self.search.look.clone());
                for k in ["clear", "opacity", "blur", "radius", "outline", "outlineW", "outlineColor", "shadow", "rest"] {
                    self.search.look.remove(k);
                }
                self.search.look.insert("style".into(), "glass".into());
                self.search.look.insert("material".into(), Surface::Liquid.name().into());
            }
            Part::Search => {
                self.search.look = self.before_glass.search.take().unwrap_or_default();
                // (Its older look is a choice on its own page: "Default" is Windows'.)
                self.search.look.remove("style");
            }
            Part::Icons if on => {
                self.before_glass.icons = Some((self.select.clone(), self.band.clone()));
                (self.select, self.band) = (SelectSettings::of("glass"), BandSettings::glass());
            }
            Part::Icons => (self.select, self.band) = self.before_glass.icons.take().unwrap_or((new.select, new.band)),
            Part::Menus if on => {
                self.before_glass.menus = Some(self.menu.clone());
                self.menu.apply("design", &"liquid".into());
            }
            Part::Menus => {
                // (Its colors are a choice of their own: the ones of now stay.)
                let now = std::mem::take(&mut self.menu);
                self.menu = MenuLook { palette: now.palette, accent: now.accent, dark_flavor: now.dark_flavor, colors: now.colors, instant_open: now.instant_open, ..self.before_glass.menus.take().unwrap_or_default() };
            }
        }
    }

    /// How frosted the glass is, from clear (0) to as frosted as it gets (1): of the first part that is glass.
    pub fn glass_frost(&self) -> f32 {
        let usual = Surface::Liquid.usual_clear();
        1.0 - match PARTS.iter().find(|(p, _)| self.is_glass(*p)).map(|(p, _)| *p) {
            Some(Part::Boxes) => self.default_style.clear.unwrap_or(usual),
            Some(Part::Widgets) => self.widget_style().clear.unwrap_or(usual),
            Some(Part::Search) => self.search.look_num("clear", usual, 0.0, 1.0),
            Some(Part::Menus) => self.menu.clear,
            Some(Part::Icons) | None => usual,
        }
    }

    /// The same frost for every part that is glass.
    pub fn set_glass_frost(&mut self, frost: f32) {
        let usual = Surface::Liquid.usual_clear();
        let clear = 1.0 - frost.clamp(0.0, 1.0);
        let own = Some(clear).filter(|c| (c - usual).abs() > 0.004);
        for part in PARTS.iter().map(|(p, _)| *p).filter(|p| self.is_glass(*p)).collect::<Vec<_>>() {
            match part {
                Part::Boxes => self.default_style.clear = own,
                Part::Widgets => {
                    if let Some(d) = self.widget_defaults.as_mut() {
                        d.style.clear = own;
                    }
                }
                Part::Search => {
                    match own {
                        Some(c) => self.search.look.insert("clear".into(), c.to_string()),
                        None => self.search.look.remove("clear"),
                    };
                }
                Part::Menus => self.menu.clear = clear,
                Part::Icons => {}
            }
        }
    }
}

/// The boxes of `l` that have a look of their own go along: all but their colors, letters and title is as for the
/// others again.
pub fn boxes_glass(l: &mut MonitorLayout, on: bool, usual: &BoxStyle) {
    let one = |b: &mut BoxModel| {
        for s in b.all_settings_mut() {
            if on != (s.style.surface() == Surface::Liquid) {
                s.style = BoxStyle { color: s.style.color, title_color: s.style.title_color, tab_accent: s.style.tab_accent, ..usual.clone() };
            }
            let (align, title_size, title_font, title_weight) = (s.look.align.take(), s.look.title_size.take(), s.look.title_font.take(), s.look.title_weight.take());
            s.look = BoxLook { align, title_size, title_font, title_weight, compact: s.look.compact, title_buttons: s.look.title_buttons, buttons_always: s.look.buttons_always, titles_hover: s.look.titles_hover, scroll_hover: s.look.scroll_hover, tab_fill: s.look.tab_fill, ..Default::default() };
        }
    };
    l.boxes.iter_mut().for_each(one);
    l.parked.values_mut().for_each(|p| std::sync::Arc::make_mut(p).boxes.iter_mut().for_each(one));
}

/// The same for its widgets: they have the style and the corners of all, and a material of their own only where they
/// have a color of their own.
pub fn widgets_glass(l: &mut MonitorLayout, on: bool) {
    let one = |w: &mut Widget| {
        w.opts.remove("theme");
        w.opts.remove("radius");
        if w.opt("bg") == "glass" {
            if w.opt("color").is_empty() {
                for k in ["bg", "material", "clear", "opacity", "blur"] {
                    w.opts.remove(k);
                }
            } else {
                w.opts.insert("material".into(), if on { Surface::Liquid } else { Surface::Mica }.name().into());
                w.opts.remove("clear");
            }
        }
    };
    l.widgets.iter_mut().for_each(one);
    l.sidebar.widgets.iter_mut().for_each(one);
    l.parked.values_mut().for_each(|p| std::sync::Arc::make_mut(p).widgets.iter_mut().for_each(one));
    if l.sidebar.look.get("bg").is_some_and(|b| b == "glass") {
        for k in ["bg", "color", "opacity", "blur", "radius"] {
            l.sidebar.look.remove(k);
        }
    }
}

/// Widget `w` in a style of its own: "glass", "windows", or "" as all of them.
pub fn widget_own(w: &mut Widget, style: &str, all_glass: bool) {
    for k in ["theme", "radius", "clear"] {
        w.opts.remove(k);
    }
    // (What it is made of goes along, where that is not the user's own color.)
    let colored = w.opt("bg") == "glass" && !w.opt("color").is_empty();
    let glass = match style {
        "glass" => true,
        "windows" => false,
        _ => all_glass,
    };
    if ["glass", "windows"].contains(&style) {
        w.opts.insert("theme".into(), style.into());
    }
    let own = glass != all_glass;
    if own {
        w.opts.insert("radius".into(), if glass { GLASS_RADIUS } else { 8.0 }.to_string());
    }
    if w.opt("bg") == "none" {
        return;
    }
    if own || colored {
        w.opts.insert("bg".into(), "glass".into());
        w.opts.insert("material".into(), if glass { Surface::Liquid } else { Surface::Mica }.name().into());
    } else if w.opt("bg") == "glass" {
        for k in ["bg", "material", "opacity", "blur"] {
            w.opts.remove(k);
        }
    }
}

/// Weather widget `w` in one of its looks: "glass", a realistic sky ("real"), that for some weathers ("each"), Microsoft's
/// card ("windows"), or "" as all widgets. What it is made of stays, but where it becomes glass or no longer is.
pub fn weather_own(w: &mut Widget, look: &str, all_glass: bool) {
    let of = |theme: &str| theme == "glass" || theme.is_empty() && all_glass;
    let theme = match look {
        "real" | "each" | "windows" => "windows",
        "glass" => "glass",
        _ => "",
    };
    if of(w.opt("theme")) != of(theme) {
        widget_own(w, theme, all_glass);
    } else if theme.is_empty() {
        w.opts.remove("theme");
    } else {
        w.opts.insert("theme".into(), theme.into());
    }
    match look {
        "real" | "each" => drop(w.opts.insert("look".into(), look.into())),
        // (Glass has no such looks: the one it had is there again after it.)
        "glass" => {}
        _ => drop(w.opts.remove("look")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_weather_has_one_look() {
        let mut w = Widget { kind: "weather".into(), ..Default::default() };
        let is = |w: &Widget| (w.opt("theme").to_string(), w.opt("look").to_string(), w.opt("material").to_string());
        weather_own(&mut w, "real", false);
        assert_eq!(is(&w), ("windows".into(), "real".into(), "".into()));
        weather_own(&mut w, "glass", false);
        assert_eq!(is(&w), ("glass".into(), "real".into(), "liquid".into()));
        weather_own(&mut w, "windows", false);
        assert_eq!(is(&w), ("windows".into(), "".into(), "".into()));
        // (The user's own background stays when only the sky changes.)
        w.opts.insert("bg".into(), "glass".into());
        w.opts.insert("material".into(), "acrylic".into());
        weather_own(&mut w, "each", false);
        assert_eq!(is(&w), ("windows".into(), "each".into(), "acrylic".into()));
        // Where all widgets are glass, a realistic one has to be told not to be.
        let mut w = Widget { kind: "weather".into(), ..Default::default() };
        weather_own(&mut w, "real", true);
        assert_eq!((w.opt("theme"), w.opt("look")), ("windows", "real"));
        weather_own(&mut w, "", true);
        assert_eq!((w.opt("theme"), w.opt("look")), ("", ""));
    }

    #[test]
    fn glass_and_back_is_what_it_was() {
        let mut s = Settings::default();
        s.look.radius = 4.0;
        s.search.look.insert("size".into(), "l".into());
        s.menu.item_height = 40.0;
        s.widget_match_boxes = true;
        let was = s.clone();
        for (p, _) in PARTS {
            assert!(!s.is_glass(p), "{p:?}");
            s.set_glass(p, true);
            assert!(s.is_glass(p), "{p:?}");
            s.set_glass(p, true);
        }
        assert_eq!((s.search.look("size"), s.look.radius, s.widget_radius()), ("l", GLASS_RADIUS, GLASS_RADIUS));
        // (Kept over a restart.)
        s = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        for (p, _) in PARTS {
            s.set_glass(p, false);
            assert!(!s.is_glass(p), "{p:?}");
        }
        assert_eq!(s, was);
    }

    #[test]
    fn one_slider_for_all_of_it() {
        let mut s = Settings::default();
        assert!((s.glass_frost() - (1.0 - Surface::Liquid.usual_clear())).abs() < 0.001);
        s.set_glass(Part::Search, true);
        s.set_glass(Part::Menus, true);
        s.set_glass_frost(0.9);
        assert!((s.glass_frost() - 0.9).abs() < 0.001 && (s.menu.clear - 0.1).abs() < 0.001);
        assert_eq!(s.default_style.clear, None);
    }

    #[test]
    fn boxes_and_widgets_of_their_own_go_along() {
        let mut s = Settings::default();
        let mut l = MonitorLayout::default();
        let id = crate::layout::create_box(&mut l, crate::Rect::new(0.0, 0.0, 200.0, 200.0), "One", s.default_style.clone());
        let red = Some(crate::model::Rgba { r: 200, g: 30, b: 30, a: 255 });
        let b = l.boxes.iter_mut().find(|b| b.id == id).unwrap();
        b.base.style.color = red;
        b.base.look.radius = Some(2.0);
        b.base.look.title_size = Some(16.0);
        let w = |bg: &str, color: &str| Widget { opts: [("bg", bg), ("color", color), ("radius", "3")].map(|(k, v)| (k.to_string(), v.to_string())).into(), ..Default::default() };
        l.widgets = vec![w("glass", ""), w("glass", "#102030"), w("none", "")];
        s.set_glass(Part::Boxes, true);
        s.set_glass(Part::Widgets, true);
        boxes_glass(&mut l, true, &s.default_style);
        widgets_glass(&mut l, true);
        let b = &l.boxes[0].base;
        assert_eq!((b.style.surface(), b.style.color, b.look.radius, b.look.title_size), (Surface::Liquid, red, None, Some(16.0)));
        assert_eq!(l.widgets.iter().map(|w| (w.opt("bg"), w.opt("material"), w.opt("radius"))).collect::<Vec<_>>(), [("", "", ""), ("glass", "liquid", ""), ("none", "", "")]);
        // One of them as Windows' again, and back.
        widget_own(&mut l.widgets[0], "windows", true);
        assert_eq!((l.widgets[0].opt("theme"), l.widgets[0].opt("material")), ("windows", "mica"));
        widget_own(&mut l.widgets[0], "", true);
        assert_eq!((l.widgets[0].opt("theme"), l.widgets[0].opt("bg"), l.widgets[0].opt("radius")), ("", "", ""));
    }
}
