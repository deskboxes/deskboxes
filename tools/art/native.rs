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
                    display_name: name.clone(),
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
        for (i, f) in data["frames"].as_array().unwrap().iter().enumerate() {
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
                *self.wall_grid.get_mut() = None;
                last = path;
            }
            self.layout.boxes = serde_json::from_value(f["boxes"].clone())?;
            self.layout.widgets = serde_json::from_value(f["widgets"].clone())?;
            self.layout_gen += 1;
            self.grid.cell_w = 80.;
            self.grid.cell_h = 94.;
            self.icon_dip = 48.;
            self.icon_px = 96;
            self.settings.icons.blend = f["blend"] == true;
            self.settings.icons.blend_boxes = f["icons_only"] != true;
            self.settings.privacy.on = f["privacy"] == true;
            self.open_t.clear();
            self.scroll.clear();
            if let Some(y) = f["scroll"].as_f64() {
                self.scroll.insert(201, y as f32);
            }
            self.settings.icons.blend_strength = f["strength"].as_f64().unwrap_or(0.8) as f32;
            if let Some(t) = f["open"].as_f64() {
                self.open_t.insert(201, t as f32);
            }
            self.ensure_backdrops();
            let query = f["query"].as_str().unwrap_or("");
            self.settings.search.field = f["query"].is_string();
            self.search.open = !query.is_empty();
            self.search.focused = self.search.open;
            self.search.ed = TextEdit::new(query);
            self.search.open_t = Instant::now() - Duration::from_secs(2);
            self.update_search();
            self.search.panel_t = self.search.open_t;
            self.search.dim_t = self.search.open.then_some(self.search.open_t);
            for (k, cell, bx) in self.cells_in_view() {
                self.prep_label(&k, cell, bx);
            }
            self.make_shadows();
            let list = r::List::new(&self.gpu.rdc, 640., 360., |dc| self.paint(dc))?;
            let pixels = list.pixels(&self.gpu, 2., 1280, 720)?;
            std::fs::write(dir.join(format!("{i}.bgra")), pixels)?;
        }
        Ok(())
    }
}
