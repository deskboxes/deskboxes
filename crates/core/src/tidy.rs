//! Files as they may be found: damaged, edited by hand, from another PC or another version. What
//! Deskboxes itself never writes is put right as they are read, so that a bad value costs no more
//! than itself (not every setting, the whole layout, or a start that crashes each time).

use crate::model::*;
use serde::{Deserialize, Deserializer};
use std::collections::HashSet;

/// A number: `null` (how JSON has "not a number" and infinity) and one too big for its type are 0.
pub(crate) fn number<'de, D: Deserializer<'de>>(d: D) -> Result<f32, D::Error> {
    number_or(d, 0.0)
}

pub(crate) fn number_or<'de, D: Deserializer<'de>>(d: D, or: f32) -> Result<f32, D::Error> {
    Ok(Option::<f32>::deserialize(d)?.filter(|v| v.is_finite()).unwrap_or(or))
}

/// A share (0 to 1), if there is one.
pub(crate) fn share<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f32>, D::Error> {
    Ok(Option::<f32>::deserialize(d)?.filter(|v| v.is_finite()).map(|v| v.clamp(0.0, 1.0)))
}

/// The settings in a file's contents, and whether all of it could be read: a part that cannot be
/// (another type than this version has there) is left at its defaults, the others are kept.
pub fn settings(b: &[u8]) -> Option<(Settings, bool)> {
    let (mut s, whole) = match serde_json::from_slice::<Settings>(b) {
        Ok(s) => (s, true),
        Err(_) => {
            let serde_json::Value::Object(mut parts) = serde_json::from_slice(b).ok()? else { return None };
            parts.retain(|k, v| serde_json::from_value::<Settings>(serde_json::json!({ k: v })).is_ok());
            (serde_json::from_value(parts.into()).ok()?, false)
        }
    };
    s.tidy();
    // (Until 0.2.0 beta 9 only the search field had this, among its looks.)
    if s.search.look.remove("snap").is_some_and(|v| v == "off") {
        s.extras.snap = false;
    }
    Some((s, whole))
}

/// `v` within `lo`–`hi`; `or` when it is no number.
fn within(v: &mut f32, lo: f32, hi: f32, or: f32) {
    *v = if v.is_nan() { or } else { v.clamp(lo, hi) };
}

impl BoxStyle {
    fn tidy(&mut self) {
        within(&mut self.opacity, 0.0, 1.0, 0.6);
        within(&mut self.blur, 0.0, 200.0, 60.0);
    }
}

impl Settings {
    /// Every number within what Settings lets it be set to. (Windows makes no text of size 0: the
    /// app would not start.)
    fn tidy(&mut self) {
        let d = Settings::default();
        self.default_style.tidy();
        within(&mut self.look.band, 0.0, 1.0, d.look.band);
        within(&mut self.look.title_size, 9.0, 24.0, d.look.title_size);
        within(&mut self.look.radius, 0.0, crate::model::BOX_RADIUS_MAX, d.look.radius);
        within(&mut self.look.outline_w, 0.5, 4.0, d.look.outline_w);
        within(&mut self.icons.tint_strength, 0.0, 1.0, d.icons.tint_strength);
        within(&mut self.icons.blend_strength, 0.0, 1.0, d.icons.blend_strength);
        within(&mut self.select.radius, 0.0, 20.0, d.select.radius);
        within(&mut self.select.hover, 0.0, 1.0, d.select.hover);
        within(&mut self.select.strength, 0.0, 1.0, d.select.strength);
        within(&mut self.select.outline_w, 0.5, 4.0, d.select.outline_w);
        within(&mut self.band.radius, 0.0, 20.0, d.band.radius);
        within(&mut self.band.strength, 0.0, 1.0, d.band.strength);
        within(&mut self.search.width, 0.0, 10_000.0, 0.0);
        self.search.at = self.search.at.filter(|at| at.iter().all(|v| v.is_finite()));
        within(&mut self.window.outline, 0.0, 4.0, 0.0);
        self.menu.tidy();
        if let Some(w) = &mut self.widget_defaults {
            w.style.tidy();
            within(&mut w.radius, 0.0, 40.0, d.look.radius);
        }
    }
}

impl crate::menulook::MenuLook {
    fn tidy(&mut self) {
        let d = crate::menulook::MenuLook::default();
        within(&mut self.radius, 0.0, 24.0, d.radius);
        within(&mut self.item_radius, 0.0, 20.0, d.item_radius);
        within(&mut self.border, 0.0, 4.0, d.border);
        within(&mut self.item_height, 22.0, 48.0, d.item_height);
        within(&mut self.padding, 0.0, 12.0, d.padding);
        within(&mut self.font_size, 10.0, 22.0, d.font_size);
        within(&mut self.opacity, 0.2, 1.0, d.opacity);
        within(&mut self.clear, 0.0, 1.0, d.clear);
    }
}

impl MonitorLayout {
    /// An icon in one place, an id for one thing, a page for all that is on one.
    pub(crate) fn tidy(&mut self) {
        // The page shown has its boxes and icons in the layout itself: more kept under its id is
        // another page's.
        if let Some(c) = self.parked.remove(&self.page) {
            let id = crate::layout::alloc_id(self);
            self.parked.insert(id, c);
        }
        let mut listed = HashSet::new();
        self.pages.retain(|p| listed.insert(p.id));
        self.parked.retain(|id, c| listed.contains(id) || **c != PageContent::default());
        if !self.pages.is_empty() || !self.parked.is_empty() {
            let more: Vec<u32> = std::iter::once(self.page).chain(self.parked.keys().copied()).filter(|id| !listed.contains(id)).collect();
            self.pages.extend(more.into_iter().map(|id| PageMeta { id, ..Default::default() }));
        }
        for p in self.pages.iter().filter(|p| p.id != self.page) {
            self.parked.entry(p.id).or_default();
        }

        let (mut icons, mut ids, mut tab_ids) = (HashSet::new(), HashSet::new(), HashSet::new());
        let mut again: Vec<Again> = vec![];
        let mut page = |at: Option<u32>, boxes: &mut Vec<BoxModel>, loose: &mut std::collections::BTreeMap<ItemKey, crate::Cell>, widgets: &[Widget]| {
            boxes.retain(|b| !b.tabs.is_empty());
            for (i, b) in boxes.iter_mut().enumerate() {
                b.active_tab = b.active_tab.min(b.tabs.len() - 1);
                b.all_settings_mut().for_each(|s| s.style.tidy());
                if !ids.insert(b.id) {
                    again.push(Again::Box(at, i));
                }
                let folder = b.is_folder();
                for (n, t) in b.tabs.iter_mut().enumerate() {
                    if !tab_ids.insert(t.id) {
                        again.push(Again::Tab(at, i, n));
                    }
                    if !folder {
                        t.items.retain(|k| icons.insert(k.clone()));
                    }
                }
            }
            loose.retain(|k, _| icons.insert(k.clone()));
            again.extend(widgets.iter().enumerate().filter(|(_, w)| !ids.insert(w.id)).map(|(i, _)| Again::Widget(at, i)));
        };
        page(None, &mut self.boxes, &mut self.loose, &self.widgets);
        for (id, c) in &mut self.parked {
            let c = std::sync::Arc::make_mut(c);
            page(Some(*id), &mut c.boxes, &mut c.loose, &c.widgets);
        }
        let in_sidebar: Vec<usize> = self.sidebar.widgets.iter().enumerate().filter(|(_, w)| !ids.insert(w.id)).map(|(i, _)| i).collect();
        for i in in_sidebar {
            self.sidebar.widgets[i].id = crate::layout::alloc_id(self);
        }
        for a in again {
            let id = crate::layout::alloc_id(self);
            let (Again::Box(at, _) | Again::Tab(at, ..) | Again::Widget(at, _)) = a;
            let parked = at.and_then(|p| self.parked.get_mut(&p)).map(std::sync::Arc::make_mut);
            let (boxes, widgets) = match parked {
                Some(c) => (&mut c.boxes, &mut c.widgets),
                None => (&mut self.boxes, &mut self.widgets),
            };
            match a {
                Again::Box(_, i) => boxes[i].id = id,
                Again::Tab(_, i, n) => boxes[i].tabs[n].id = id,
                Again::Widget(_, i) => widgets[i].id = id,
            }
        }
    }
}

/// What has an id something before it has too: on which page (None: the one shown), and where.
#[derive(Clone, Copy)]
enum Again {
    Box(Option<u32>, usize),
    Tab(Option<u32>, usize, usize),
    Widget(Option<u32>, usize),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::MICA;
    use crate::persist::{layout_bytes, read_layout};
    use serde_json::json;

    #[test]
    fn the_search_fields_own_snapping_switch_becomes_everyones() {
        let read = |look: &str| settings(format!(r#"{{"search":{{"look":{{{look}"size":"l"}}}}}}"#).as_bytes()).unwrap().0;
        let s = read(r#""snap":"off","#);
        assert!(!s.extras.snap && !s.search.look.contains_key("snap") && s.search.look("size") == "l");
        // (Saved and read again: still off.)
        assert!(!settings(&serde_json::to_vec(&s).unwrap()).unwrap().0.extras.snap);
        assert!(read("").extras.snap);
    }


    fn read(monitor: serde_json::Value) -> MonitorLayout {
        let l = read_layout(json!({ "schema": 1, "topology": "t", "monitor": monitor }).to_string().as_bytes()).unwrap();
        assert_eq!(read_layout(&layout_bytes("t", &l)).as_ref(), Ok(&l));
        l
    }

    fn a_box(id: u32, tab: u32, items: &[&str]) -> serde_json::Value {
        json!({ "id": id, "rect": { "x": 1, "y": 2, "w": 300, "h": 200 }, "style": {}, "active_tab": 0, "tabs": [{ "id": tab, "title": "", "items": items }] })
    }

    #[test]
    fn a_bad_setting_costs_only_its_own_part() {
        let (s, whole) = settings(br#"{ "language": "pl", "look": { "title_size": "big" }, "band": { "radius": 5 }, "later": 1 }"#).unwrap();
        assert!(!whole);
        assert_eq!((s.language.as_str(), &s.look, s.band.radius), ("pl", &LookSettings::default(), 5.0));
        assert!(settings(b"3").is_none() && settings(b"{").is_none());
    }

    #[test]
    fn numbers_are_what_settings_would_let_them_be() {
        for (size, now) in [("0", 9.0), ("-3", 9.0), ("1e39", 24.0), ("14", 14.0)] {
            let (s, whole) = settings(format!(r#"{{ "look": {{ "title_size": {size} }} }}"#).as_bytes()).unwrap();
            assert_eq!((s.look.title_size, whole), (now, true));
        }
        // (The defaults and the presets are in range.)
        let mut s = Settings::default();
        s.tidy();
        assert_eq!(s, Settings::default());
        for d in crate::menulook::DESIGNS {
            let mut m = crate::menulook::MenuLook::default();
            m.set_design(d);
            let was = m.clone();
            m.tidy();
            assert_eq!(m, was);
        }
        for p in LOOK_PRESETS {
            s.apply_box_preset(p);
            let was = s.clone();
            s.tidy();
            assert_eq!(s, was);
        }
    }

    #[test]
    fn a_number_that_is_none_does_not_cost_the_layout() {
        let mut b = a_box(2, 3, &["k"]);
        b["rect"]["x"] = serde_json::Value::Null;
        b["style"] = json!({ "opacity": 1e39, "blur": null });
        let l = read(json!({ "boxes": [b], "loose": {} }));
        assert_eq!((l.boxes[0].rect.x, l.boxes[0].rect.w, l.boxes[0].style.opacity, l.boxes[0].style.blur), (0.0, 300.0, MICA.0, MICA.1));
    }

    #[test]
    fn an_icon_is_in_one_place() {
        let l = read(json!({ "boxes": [a_box(2, 3, &["a", "a", "b"]), a_box(4, 5, &["b", "c"])], "loose": { "c": { "col": 0, "row": 0 }, "d": { "col": 0, "row": 1 } }, "parked": { "9": { "loose": { "d": { "col": 0, "row": 0 }, "e": { "col": 0, "row": 0 } } } } }));
        let keys = |v: &[ItemKey]| v.iter().map(|k| k.as_str().to_string()).collect::<Vec<_>>();
        assert_eq!((keys(&l.boxes[0].tabs[0].items), keys(&l.boxes[1].tabs[0].items)), (vec!["a".to_string(), "b".into()], vec!["c".to_string()]));
        assert_eq!((l.loose.len(), l.parked[&9].loose.len()), (1, 1));
    }

    #[test]
    fn ids_are_one_things_only() {
        let widget = json!({ "id": 2, "kind": "clock" });
        let l = read(json!({ "next_id": 4294967295u32, "boxes": [a_box(2, 3, &["a"]), a_box(2, 3, &["b"])], "loose": {}, "widgets": [widget], "sidebar": { "widgets": [widget] } }));
        let mut ids = vec![l.boxes[0].id, l.boxes[1].id, l.widgets[0].id, l.sidebar.widgets[0].id];
        assert_eq!((ids[0], l.boxes[0].tabs[0].id), (2, 3));
        assert_ne!(l.boxes[1].tabs[0].id, 3);
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 4);
    }

    #[test]
    fn every_page_can_be_shown() {
        // Listed without content, listed twice, not listed, the page shown not listed.
        let l = read(json!({ "boxes": [], "loose": {}, "page": 7, "pages": [{ "id": 1 }, { "id": 1 }], "parked": { "5": { "boxes": [a_box(2, 3, &["a"])] }, "6": {}, "7": { "loose": { "b": { "col": 0, "row": 0 } } } } }));
        let ids = crate::pages::ids(&l);
        assert_eq!(ids.len(), 4);
        assert!(ids.contains(&7) && ids.contains(&5) && !ids.contains(&6));
        assert!(ids.iter().all(|id| *id == 7 || l.parked.contains_key(id)));
        assert_eq!(crate::pages::parked_keys(&l).len(), 2);
    }

    #[test]
    fn an_icon_in_a_folder_box_is_still_a_desktop_icon() {
        let mut b = a_box(2, 3, &["a"]);
        b["folder"] = r"C:\Docs".into();
        let mut l = read(json!({ "boxes": [], "loose": {}, "pages": [{ "id": 0 }, { "id": 5 }], "parked": { "5": { "boxes": [b] } } }));
        let g = crate::Grid::new(crate::Rect::new(0.0, 0.0, 800.0, 600.0), 75.0, 100.0);
        crate::layout::reconcile(&mut l, &[ItemKey("a".into())], &g);
        assert!(l.loose.contains_key(&ItemKey("a".into())));
    }

    #[test]
    fn what_is_no_layout_is_refused() {
        for b in [r#""widget""#, r#"["\u0041"]"#, "3", r#"{"monitor":"widget"}"#, r#"{"monitor":["widget"]}"#] {
            assert!(read_layout(b.as_bytes()).is_err(), "{b}");
        }
    }
}
