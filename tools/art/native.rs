// Optional, debug-only Settings illustration fixture. Exercise the same drawing
// paths as the desktop, without capturing a screen or changing Explorer.
use super::*;
use crate::textedit::TextEdit;
use std::path::Path;
use std::time::Duration;

impl App {
    pub fn render_art(&mut self, dir: &Path) -> Result<(), Box<dyn std::error::Error>> {
        let data: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join("frames.json"))?)?;
        self.layout.loose.clear();
        self.items.clear();
        self.scale = 2.0;
        self.size_dip = (640., 360.);
        self.work = Rect::new(0., 0., 640., 360.);
        self.origin_px.x = self.mon.left;
        self.origin_px.y = self.mon.top;
        self.mon.right = self.mon.left + 1280;
        self.mon.bottom = self.mon.top + 720;
        self.light = data["light"] == true;
        self.wall_live = false;
        self.wall_unread = false;
        self.settings.icons.full_on_hover = false;
        self.settings.icons.full_when_active = false;
        self.settings.privacy.names = true;
        for (i, (name, path)) in data["icons"].as_object().unwrap().iter().enumerate() {
            let icon = 100000 + i as u32;
            let key = ItemKey(name.clone().into());
            self.bitmaps.insert(
                icon,
                self.gpu.load_image_scaled(path.as_str().unwrap(), 1.)?.0,
            );
            self.items.insert(
                key.clone(),
                Item {
                    key,
                    display_name: data["names"][name].as_str().unwrap_or(name).to_string(),
                    kind: ItemKind::File,
                    parsing_name: name.clone(),
                    ext: String::new(),
                    size: 0,
                    modified: 0,
                    attrs: 0,
                    source: Source::Fixture,
                    icon,
                    link: String::new(),
                },
            );
        }
        self.items_gen += 1;
        let mut last = "";
        let mut zoomed = 1.0;
        let mut targets = Vec::new();
        for (i, f) in data["frames"].as_array().unwrap().iter().enumerate() {
            // A scene with room to spare is drawn larger ("zoom"): its rectangles are on a canvas
            // that much smaller than 640 x 360.
            let zoom = f["zoom"].as_f64().unwrap_or(1.0) as f32;
            let (cw, ch) = (640. / zoom, 360. / zoom);
            self.scale = 2.0 * zoom;
            self.size_dip = (cw, ch);
            self.work = Rect::new(0., 0., cw, ch);
            if zoom != zoomed {
                self.backdrops.clear();
                self.liquid.forget();
                *self.wall_grid.get_mut() = None;
                // (The labels' shadows are pictures at the scale they were made for.)
                self.labels.clear();
                self.clear_label_bmps_all();
                zoomed = zoom;
            }
            let path = f["wall"].as_str().unwrap();
            if path != last {
                let (bmp, sz) = self.gpu.load_image_scaled(path, 1.)?;
                let bg = rgba(0, 0, 0, 1.);
                self.wall =
                    Some(
                        self.gpu
                            .blurred_wallpaper(Some((&bmp, sz)), bg, 2, 1280, 720, 1, 0.)?,
                    );
                self.wall_src = Some((Some((bmp, sz)), bg, 2, 1280, 720));
                self.backdrops.clear();
                self.liquid.forget();
                *self.wall_grid.get_mut() = None;
                last = path;
            }
            self.layout.boxes = serde_json::from_value(f["boxes"].clone())?;
            self.layout.widgets = serde_json::from_value(f["widgets"].clone())?;
            // ("side": a sidebar, always visible, with its look and its widgets.)
            self.layout.sidebar = deskboxes_core::model::Sidebar { on: f["side"].is_object(), pinned: true, ..Default::default() };
            if f["side"].is_object() {
                self.layout.sidebar.look = serde_json::from_value(f["side"]["look"].clone())?;
                self.layout.sidebar.widgets = serde_json::from_value(f["side"]["widgets"].clone())?;
                self.side_relayout();
            }
            self.layout_gen += 1;
            self.art_widgets(f)?;
            // A look's picture: the box in that look, as a new one comes out.
            if let Some(id) = f["preset"].as_str() {
                let p = deskboxes_core::model::LOOK_PRESETS.iter().find(|p| p.id == id).ok_or("no such look")?;
                self.settings.apply_box_preset(p);
                self.settings.tabs.style = f["tab_style"].as_str().unwrap_or("windows").into();
                for b in &mut self.layout.boxes {
                    b.style = self.settings.default_style.clone();
                }
                self.apply_look();
                self.backdrops.clear();
                self.liquid.forget();
                crate::app::set_art_accent(f["accent"].as_u64().unwrap_or(0x60CDFF) as u32);
            }
            // The desktop style: all of it glass, or as it comes.
            if let Some(on) = f["glass"].as_bool() {
                for (part, _) in deskboxes_core::deskstyle::PARTS {
                    self.settings.set_glass(part, on);
                }
                for b in &mut self.layout.boxes {
                    b.style = self.settings.default_style.clone();
                }
                self.apply_look();
                self.backdrops.clear();
                self.liquid.forget();
                crate::app::set_art_accent(f["accent"].as_u64().unwrap_or(0x60CDFF) as u32);
            }
            self.grid.cell_w = 80.;
            self.grid.cell_h = 94.;
            self.icon_dip = 48.;
            self.icon_px = (96. * zoom).round() as _;
            self.settings.icons.blend = f["blend"] == true;
            self.settings.icons.blend_boxes = f["icons_only"] != true;
            self.settings.privacy.on = f["privacy"] == true;
            self.hover_hdr = f["tab_hover"]
                .as_u64()
                .map(|n| (201, Some(n as usize), false));
            self.folder_back_hover = (f["back_hover"] == true).then_some(201);
            self.hover = f["item_hover"].as_str().map(|name| ItemKey(name.into()));
            self.sel.clear();
            // (Someone uses the desktop: the label of a selected name has its color.)
            self.blend_motion.focused = true;
            if let Some(name) = f["item_selected"].as_str() {
                // (Lit at once: no frames before this one.)
                self.settings.select.anim = "none".into();
                self.sel.select_only(&ItemKey(name.into()));
            }
            self.az_at = None;
            self.az_ind = None;
            self.open_t.clear();
            self.scroll.clear();
            if let Some(to) = f["jump"].as_str() {
                // Both the click coordinates and the scroll distance come
                // from the live index, including its dividers and end clamp.
                let b = &self.layout.boxes[0];
                let sections = self.az_sections(b).ok_or("missing A-Z sections")?;
                let y = |letter: &str| -> Result<f32, &'static str> {
                    let s = sections
                        .iter()
                        .find(|s| Some(s.letter) == letter.chars().next())
                        .ok_or("letter absent")?;
                    Ok(s.y.min(self.max_scroll(b)))
                };
                let from = y(f["from"].as_str().ok_or("no starting letter")?)?;
                let t = f["progress"].as_f64().unwrap_or(1.0) as f32;
                self.scroll.insert(201, from + (y(to)? - from) * t);
                self.az_at = Some((201, to.chars().next().unwrap()));
            }
            self.settings.icons.blend_strength = f["strength"].as_f64().unwrap_or(0.8) as f32;
            // (tools/checks/options.py: icons beside the boxes, the pointer, and settings as the
            // Settings window sends them, put back after this frame.)
            self.layout.loose = if f["loose"].is_object() { serde_json::from_value(f["loose"].clone())? } else { Default::default() };
            let away = Pt { x: -1.0, y: -1.0 };
            self.blend_pointer(f["pointer"].as_array().map_or(away, |p| Pt { x: p[0].as_f64().unwrap_or(0.) as f32, y: p[1].as_f64().unwrap_or(0.) as f32 }));
            let kept = f["set"].is_array().then(|| self.settings.clone());
            for s in f["set"].as_array().into_iter().flatten() {
                self.apply_setting(&serde_json::json!({ "scope": s[0], "key": s[1], "value": s[2], "box": s[3] }));
            }
            if f["item_selected"].is_string() {
                self.settings.select.anim = "none".into();
            }
            if let Some(t) = f["open"].as_f64() {
                let t = t as f32;
                self.open_t.insert(201, crate::pace::Spring::resting(t * t * (3.0 - 2.0 * t)));
            }
            self.ensure_backdrops();
            let query = f["query"].as_str().unwrap_or("");
            self.settings.search.field = f["query"].is_string();
            self.search.open = !query.is_empty() || f["focus"] == true;
            self.search.hover_x = f["clear_hover"] == true;
            self.search.hover = self.search.hover_x || f["field_hover"] == true;
            self.search.hover_t = Instant::now() - Duration::from_secs(2);
            self.search.focused = self.search.open;
            self.search.ed = TextEdit::new(query);
            self.search.open_t = Instant::now() - Duration::from_secs(2);
            self.update_search();
            self.search.panel_t = self.search.open_t;
            self.search.dim_t = (!query.is_empty()).then_some(self.search.open_t);
            for (k, cell, bx) in self.cells_in_view() {
                self.prep_label(&k, cell, bx);
            }
            // The animations target the same rectangles used for input.
            // Report DIPs, with the pointer hotspot at the origin of its path.
            let mut marks = std::collections::BTreeMap::new();
            if self.settings.search.field {
                marks.insert("field".to_string(), self.pill_rect());
                if !query.is_empty() {
                    marks.insert("clear".to_string(), self.pill_clear_rect());
                }
            }
            for b in &self.layout.boxes {
                marks.insert(format!("box{}", b.id), self.shown_rect(b));
                marks.insert(format!("title{}", b.id), self.title_area(b));
                for (n, tab) in self.header_layout(b).tabs.into_iter().enumerate() {
                    marks.insert(format!("tab{}-{n}", b.id), tab);
                }
                for (c, _, rect) in self.az_letters(b) {
                    marks.insert(format!("letter{c}"), rect);
                }
                if let Some(rect) = self.folder_back_rect(b) {
                    marks.insert("back".to_string(), rect);
                }
            }
            for (k, cell, bx) in self.cells_in_view() {
                let (icon, _) = self.item_parts(&k, cell, false, &self.metrics_of(bx));
                marks.insert(format!("icon{}", k.0), icon);
            }
            for widget in &self.layout.widgets {
                marks.insert(widget.kind.clone(), self.widget_rect(widget));
            }
            for r in marks.values_mut() {
                *r = Rect::new(r.x * zoom, r.y * zoom, r.w * zoom, r.h * zoom);
            }
            targets.push(marks);
            self.make_shadows();
            self.art_over(&f["over"]);
            let mut failed = None;
            let list = r::List::new(&self.gpu.rdc, cw, ch, |dc| {
                self.paint(dc)?;
                // (The Space preview's window alone: the script puts it over the desktop.)
                if f["peek"].is_object() {
                    failed = self.art_peek(dc, &f["peek"]).err();
                }
                Ok(())
            })?;
            if let Some(e) = failed {
                return Err(e);
            }
            self.art_over(&serde_json::Value::Null);
            let pixels = list.pixels(&self.gpu, self.scale, 1280, 720)?;
            std::fs::write(dir.join(format!("{i}.bgra")), pixels)?;
            if let Some(s) = kept {
                self.settings = s;
                self.apply_look();
            }
        }
        std::fs::write(dir.join("targets.json"), serde_json::to_vec(&targets)?)?;
        Ok(())
    }

    /// What lies over the desktop for a moment, by its name ("undo", "page", "edge", ...);
    /// null: none of it.
    fn art_over(&mut self, v: &serde_json::Value) {
        (self.undo_bar, self.pages.pill, self.pages.edge, self.tip, self.btn_tip) = (None, None, None, None, None);
        (self.drag, self.ole_fallback) = (Drag::None, false);
        let at = Pt { x: v["x"].as_f64().unwrap_or(300.) as f32, y: v["y"].as_f64().unwrap_or(120.) as f32 };
        match v["show"].as_str().unwrap_or("") {
            "undo" => self.art_undo("box", v["hot"] == true),
            "page" => {
                self.pages.tf = self.gpu.text_format_weight("Segoe UI Variable Text", 14.0, 600).ok();
                for id in 1..v["pages"].as_u64().unwrap_or(4) as u32 {
                    self.layout.parked.insert(1000 + id, Default::default());
                }
                let then = Instant::now() - Duration::from_secs(2);
                self.pages.pill = Some(crate::pages::Pill { t0: then, a0: 1.0, out: None, hover: false, name_from: None, dot_from: None });
            }
            "edge" => self.pages.edge = Some((1.0, Instant::now() - Duration::from_millis(v["ms"].as_u64().unwrap_or(400)))),
            "tab" => self.drag = Drag::Tab { id: 201, tab: 1, start: Pt { x: 60., y: 30. }, cur: at },
            "target" => self.drag = Drag::MoveBox { id: 201, start: at, orig: Rect::default(), cur: at },
            "drag" => {
                self.ole_fallback = true;
                self.drag = Drag::Items { keys: vec![ItemKey("Report".into()), ItemKey("Budget".into())], start: Pt { x: at.x - 60., y: at.y - 40. }, cur: at };
            }
            "band" => self.drag = Drag::Rubber { start: Pt { x: 380., y: 40. }, cur: at, base: Default::default(), ctrl: false, scope: None },
            _ => {}
        }
    }
}
