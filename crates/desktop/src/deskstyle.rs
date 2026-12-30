//! Settings › Desktop style: boxes, widgets, the search field and the menus as usual, or all of it "Glass"
//! (`deskboxes_core::deskstyle` has what that is).

use crate::app::{App, SettingsUndo};
use deskboxes_core::deskstyle::{self, Part, PARTS};
use deskboxes_core::layout;
use deskboxes_core::model::Settings;
use serde_json::{json, Value};

/// The label of the change in the undo history.
pub const STEP: &str = "style";

impl App {
    pub fn desk_style_json(&self) -> Value {
        let mut v: serde_json::Map<String, Value> = PARTS.iter().map(|(p, name)| (name.to_string(), json!(self.settings.is_glass(*p)))).collect();
        v.insert("frost".into(), json!(self.settings.glass_frost()));
        v.insert("tone".into(), json!(self.settings.widget_tone));
        v.into()
    }

    /// A change on that page: "all" or a part to "glass" or "windows", or "frost" to a number.
    pub fn set_desk_style(&mut self, key: &str, val: &Value) {
        if key == "tone" {
            self.settings.widget_tone = val.as_str().filter(|v| matches!(*v, "dark" | "light" | "auto")).unwrap_or("").into();
            crate::app::set_look_metrics(&self.settings);
            self.style_shown();
            return;
        }
        if key == "frost" {
            let Some(v) = val.as_f64().filter(|v| v.is_finite()) else { return };
            let old = self.settings.default_style.clone();
            self.settings.set_glass_frost(v as f32);
            self.box_defaults_changed(old);
            self.style_shown();
            return;
        }
        let on = val.as_str() == Some("glass");
        let parts: Vec<Part> = PARTS.iter().filter(|(p, name)| (key == "all" || key == *name) && self.settings.is_glass(*p) != on).map(|(p, _)| *p).collect();
        if parts.is_empty() {
            return;
        }
        let before = self.settings.clone();
        for p in &parts {
            self.settings.set_glass(*p, on);
        }
        // Boxes and widgets with a look of their own go along, on every page, as one step.
        let (old, new) = (before.default_style.clone(), self.settings.default_style.clone());
        let was = self.layout.clone();
        self.change_layout(|l, _| {
            if parts.contains(&Part::Boxes) {
                layout::replace_default_style(l, &old, &new);
                deskstyle::boxes_glass(l, on, &new);
            }
            if parts.contains(&Part::Widgets) {
                deskstyle::widgets_glass(l, on);
            }
        });
        if self.layout != was {
            self.hist.label_last(STEP);
            self.style_steps = Some((Box::new(before.clone()), Box::new(self.settings.clone())));
        }
        log::info!("desktop style: {key} glass {on}");
        self.offer_settings_undo(SettingsUndo::Style(Box::new(before)));
        self.style_changed();
    }

    /// The looks of `s` again: a change of the style undone (or done again).
    pub fn style_from(&mut self, s: &Settings) {
        let now = &mut self.settings;
        (now.look, now.default_style, now.tabs.style) = (s.look.clone(), s.default_style.clone(), s.tabs.style.clone());
        (now.widget_defaults, now.widget_match_boxes, now.widget_theme) = (s.widget_defaults.clone(), s.widget_match_boxes, s.widget_theme.clone());
        (now.search.look, now.menu, now.before_glass) = (s.search.look.clone(), s.menu.clone(), s.before_glass.clone());
        (now.select, now.band) = (s.select.clone(), s.band.clone());
        self.style_changed();
    }

    fn style_changed(&mut self) {
        self.save_settings_soon();
        self.apply_look();
        self.style_shown();
        self.send_settings(false, None);
    }

    fn style_shown(&mut self) {
        self.widget_redraw();
        if self.multi_screen() {
            self.for_each_screen(|a| a.ensure_backdrops());
        } else {
            self.ensure_backdrops();
        }
        self.invalidate();
    }

    /// Widget `id` in a style of its own ("glass", "windows", "" as all of them).
    pub fn widget_own_style(&mut self, id: u32, style: &str) {
        let Some(mut w) = self.widget_by_id(id).cloned() else { return };
        let was = w.opts.clone();
        deskstyle::widget_own(&mut w, style, self.settings.is_glass(Part::Widgets));
        self.widget_new_opts(id, &was, &w);
    }

    /// Weather widget `id` in one of its looks ("" as all widgets, "windows", "real", "glass", "each").
    pub fn weather_own_style(&mut self, id: u32, style: &str) {
        let Some(mut w) = self.widget_by_id(id).cloned() else { return };
        let was = w.opts.clone();
        deskstyle::weather_own(&mut w, style, self.settings.is_glass(Part::Widgets));
        self.widget_new_opts(id, &was, &w);
    }

    fn widget_new_opts(&mut self, id: u32, was: &std::collections::BTreeMap<String, String>, w: &deskboxes_core::Widget) {
        let keys: std::collections::BTreeSet<&String> = was.keys().chain(w.opts.keys()).collect();
        let set: Vec<(&str, &str)> = keys.into_iter().map(|k| (k.as_str(), w.opt(k))).collect();
        self.widget_set_opts(id, &set);
        self.send_settings(false, None);
    }
}
