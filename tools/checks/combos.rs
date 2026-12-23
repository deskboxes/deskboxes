// Optional, debug-only check (`tools/checks/combos.py`): combinations of the settings that can get
// in each other's way, on made-up desktops, each looked at with the code the desktop itself uses:
// where things are, what a click there is on, and what is drawn. Nothing is put on a screen.
use super::*;
use std::collections::BTreeMap;

struct Rnd(u64);

impl Rnd {
    fn n(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }
    fn on(&mut self) -> bool {
        self.n(2) == 0
    }
    fn of<T: Clone>(&mut self, v: &[T]) -> T {
        v[self.n(v.len())].clone()
    }
}

const NAMES: [&str; 14] = [
    "a.txt", "Report.docx", "Bardzo długa nazwa pliku ze zdjęciami z wakacji nad morzem 2026.jpg", "Folder", "ŻÓŁĆ.pdf", "Steam",
    "W", "New Text Document (2).txt", "Averyveryverylongwordwithoutanyspacesinitatall.zip", "😀🎄 party.png", "Budget 2026", "i", "Notes - Copy.md", "العربية.txt",
];

impl App {
    /// Combination number `seed`; what is wrong with it.
    fn combo(&mut self, seed: u64, base: &Settings) -> Vec<(&'static str, String)> {
        let mut r = Rnd(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut s = base.clone();
        // ------------------------------------------------ the settings
        s.look.title_bar = r.of(&[TitleBarStyle::Band, TitleBarStyle::Solid, TitleBarStyle::Clear]);
        s.look.align = r.of(&["left", "center"]).into();
        s.look.title_size = r.of(&[10.0, 13.0, 17.0, 24.0]);
        s.look.radius = r.of(&[0.0, 8.0, 20.0]);
        s.look.title_weight = r.of(&["", "bold", "light"]).into();
        s.look.titles_on_hover = r.on();
        s.look.scroll_on_hover = r.on();
        s.look.title_buttons = r.on();
        s.look.buttons_always = r.on();
        s.look.outline = r.of(&["", "none", "accent", "white"]).into();
        s.look.outline_w = r.of(&[0.5, 1.0, 4.0]);
        s.tabs.style = r.of(&["pills", "underline", "segments"]).into();
        s.rollup.edges = r.on();
        s.icons.tint = r.of(&["", "box", "#75F08A"]).into();
        s.icons.tint_strength = r.of(&[0.1, 0.5, 1.0]);
        s.icons.blend = r.on();
        s.icons.blend_strength = r.of(&[0.2, 1.0]);
        s.icons.blend_boxes = r.on();
        s.icons.desktop = r.on();
        s.icons.full_on_hover = r.on();
        s.icons.full_when_active = r.on();
        s.select.color = r.of(&["", "accent", "box", "#FF7B72"]).into();
        s.select.outline = r.of(&["none", "selected", "always"]).into();
        s.select.outline_w = r.of(&[0.5, 4.0]);
        s.select.anim = r.of(&["none", "fade", "grow"]).into();
        s.select.radius = r.of(&[0.0, 8.0, 20.0]);
        s.az.letter_bar = r.on();
        s.az.letter_tags = r.on();
        s.lock_all = r.n(6) == 0;
        s.privacy.on = r.n(4) == 0;
        s.privacy.names = r.on();
        s.privacy.titles = r.on();
        s.search.field = r.on();
        s.search.collapsed = r.on();
        s.search.results = r.on();
        s.search.hide = r.on();
        s.search.position = r.of(&["top", "bottom"]).into();
        s.search.at = r.on().then(|| [r.of(&[0.0, 0.3, 1.0]), r.of(&[0.0, 0.5, 1.0])]);
        s.search.width = r.of(&[0.0, 200.0, 900.0]);
        s.pages.enabled = r.on();
        s.default_style.opacity = r.of(&[0.0, 0.2, 0.6, 1.0]);
        s.default_style.blur = r.of(&[0.0, 60.0]);
        self.settings = s;
        self.light = r.on();
        self.lang = r.of(&[Lang::En, Lang::Pl]);
        // ------------------------------------------------ the screen
        let (w, h) = r.of(&[(1280u32, 720u32), (1920, 1080), (2560, 1440), (1080, 1920)]);
        self.scale = r.of(&[1.0, 1.25, 1.5, 2.0]);
        self.size_dip = (w as f32 / self.scale, h as f32 / self.scale);
        let bar = 48.0;
        self.work = match r.n(3) {
            0 => Rect::new(0.0, bar, self.size_dip.0, self.size_dip.1 - bar),
            _ => Rect::new(0.0, 0.0, self.size_dip.0, self.size_dip.1 - bar),
        };
        self.icon_dip = r.of(&[16.0, 32.0, 48.0]);
        self.icon_px = (self.icon_dip * self.scale).round() as u32;
        self.grid = Grid::new(self.work, self.icon_dip.max(32.0) + 28.0, self.icon_dip + 52.0);
        // ------------------------------------------------ what is on it
        self.items.clear();
        let n = r.of(&[0, 5, 40, 120]);
        for i in 0..n {
            let name = NAMES[i % NAMES.len()].to_string();
            let folder = name == "Folder";
            let key = ItemKey(format!("f:{i}").into());
            let ext = name.rsplit_once('.').map(|(_, e)| e.to_string()).unwrap_or_default();
            self.items.insert(key.clone(), Item { key, parsing_name: format!(r"C:\d\{i}\{name}"), display_name: name, kind: if folder { ItemKind::Folder } else { ItemKind::File }, ext, size: 1 << (i % 40), modified: 133_000_000_000_000_000, attrs: 0, source: Source::User, icon: 0, link: String::new() });
        }
        let keys: Vec<ItemKey> = { let mut v: Vec<_> = self.items.keys().cloned().collect(); v.sort(); v };
        let mut l = MonitorLayout::default();
        for i in 0..r.n(5) {
            let (bw, bh) = (r.of(&[120.0, 220.0, 380.0, 640.0]), r.of(&[90.0, 200.0, 420.0]));
            let at = Pt { x: r.n(self.work.w as usize) as f32, y: r.n(self.work.h as usize) as f32 + self.work.y };
            let mut rect = Rect::new(at.x, at.y, bw, bh).clamp_into(&self.work);
            match r.n(4) {
                0 => rect.y = self.work.y,
                1 => rect.y = self.work.bottom() - rect.h,
                _ => {}
            }
            let mut style = self.settings.default_style.clone();
            if r.on() {
                style.color = Some(r.of(&[Rgba { r: 250, g: 230, b: 90, a: 255 }, Rgba { r: 10, g: 10, b: 40, a: 255 }, Rgba { r: 128, g: 128, b: 128, a: 255 }]));
                style.opacity = r.of(&[0.0, 0.3, 1.0]);
            }
            let id = layout::create_box(&mut l, rect, r.of(&["Apps", "W", "A box with quite a long title for its width", "Zażółć"]), style.clone());
            for _ in 0..r.of(&[0, 0, 1, 2, 5]) {
                layout::add_tab(&mut l, id, r.of(&["Work", "Another tab with a long name", "3"]), style.clone());
            }
            if let Some(b) = l.boxes.iter_mut().find(|b| b.id == id) {
                let (view, size) = crate::views::preset(r.of(&["xl", "large", "medium", "small", "list", "details", "tiles", "covers", "desktop"])).unwrap();
                b.view = view.into();
                b.icon_size = size;
                b.az = r.n(3) == 0;
                b.active_tab = r.n(b.tabs.len());
                b.tint = r.of(&["", "off", "box", "#C9A8FF"]).into();
                b.set_blending(r.of(&["", "on", "off"]));
            }
            let mine: Vec<ItemKey> = keys.iter().enumerate().filter(|(k, _)| k % 6 == i).map(|(_, k)| k.clone()).collect();
            let tab = l.boxes.last().map_or(0, |b| b.active_tab);
            layout::reconcile(&mut l, &keys, &self.grid);
            layout::move_to_tab(&mut l, &mine, id, tab, None);
        }
        for (i, kind) in ["clock", "notes", "calendar", "todo", "system"].iter().enumerate() {
            if r.n(4) == 0 {
                let mut w = Widget { id: 900 + i as u32, kind: (*kind).into(), size: r.of(&["s", "m", "l"]).into(), ..Default::default() };
                let (ww, wh) = crate::widgets::dims(&w);
                w.rect = Rect::new(r.n(self.work.w as usize) as f32, r.n(self.work.h as usize) as f32, ww, wh).clamp_into(&self.work);
                if r.on() { l.widgets.push(w) } else { l.sidebar.widgets.push(w) }
            }
        }
        l.sidebar.on = r.on();
        l.sidebar.left = r.on();
        l.sidebar.pinned = r.on();
        self.layout = l;
        // ------------------------------------------------ as the app does after such changes
        self.labels.clear();
        self.label_widths.clear();
        self.clear_label_bmps_all();
        self.views.forget_texts();
        self.views.forget_icons();
        self.scroll.clear();
        self.open_t.clear();
        self.shown_cache.borrow_mut().clear();
        self.items_gen += 1;
        self.layout_gen += 1;
        self.apply_look();
        self.sync_roll();
        layout::reconcile(&mut self.layout, &keys, &self.grid);
        self.side_make_room_here();
        layout::evict_from_boxes(&mut self.layout, &self.grid);
        self.revealed = if r.on() { self.layout.boxes.iter().map(|b| b.id).collect() } else { vec![] };
        for b in &self.layout.boxes {
            let open = if !self.rolls_up(b) || self.revealed.contains(&b.id) { 1.0 } else { 0.0 };
            self.open_t.insert(b.id, open);
        }
        self.sel = Selection::default();
        let query = r.of(&["", "", "a", "zzzz"]);
        self.search.open = !query.is_empty();
        self.search.focused = self.search.open;
        self.search.ed = TextEdit::new(query);
        self.update_search();
        self.sync_search_hide();
        self.search.settle();
        // (Long enough ago for everything to have come to rest.)
        let then = Instant::now() - std::time::Duration::from_secs(5);
        (self.search.open_t, self.search.panel_t, self.search.hide_t, self.search.hover_t) = (then, then, then, then);
        self.search.dim_t = self.search.dim_t.map(|_| then);
        if let Some(k) = keys.get(r.n(keys.len())) {
            self.sel.select_only(k);
            self.hover = r.on().then(|| k.clone());
        }
        self.look_at(&mut r)
    }

    /// What is wrong with the desktop as it is now.
    fn look_at(&mut self, r: &mut Rnd) -> Vec<(&'static str, String)> {
        let mut bad: Vec<(&'static str, String)> = vec![];
        let screen = Rect::new(0.0, 0.0, self.size_dip.0, self.size_dip.1);
        let fits = |a: Rect, b: Rect, by: f32| a.x >= b.x - by && a.y >= b.y - by && a.right() <= b.right() + by && a.bottom() <= b.bottom() + by;
        let sane = |a: Rect| [a.x, a.y, a.w, a.h].iter().all(|v| v.is_finite()) && a.w >= 0.0 && a.h >= 0.0;
        // Boxes: their title, tabs and buttons.
        for b in &self.layout.boxes {
            let (shown, hl) = (self.shown_rect(b), self.header_layout(b));
            if !sane(shown) || shown.h < header_h() - 0.5 {
                bad.push(("a box is not tall enough for its title", format!("{shown:?}")));
            }
            let head = Rect::new(shown.x, shown.y, shown.w, header_h());
            for (i, t) in hl.tabs.iter().enumerate() {
                if !sane(*t) || !fits(*t, head, 1.0) {
                    bad.push(("a title or tab sticks out of its box", format!("tab {i} {t:?} of {} in {head:?}", hl.tabs.len())));
                }
                if hl.tabs.get(i + 1).is_some_and(|n| n.x < t.right() - 0.5) {
                    bad.push(("tabs overlap", format!("{t:?} {:?}", hl.tabs[i + 1])));
                }
                if b.tabs.len() > 1 && self.settings.look.buttons_always && self.fully_open(b) {
                    for x in self.title_btn_rects(b).into_iter().flatten().chain([hl.add]) {
                        if t.right() > x.x + 1.0 && t.x < x.right() - 1.0 {
                            bad.push(("a tab lies under a title button", format!("{t:?} {x:?} in {head:?}")));
                        }
                    }
                }
            }
            let c = App::content_rect(b);
            let max = self.max_scroll(b);
            if !sane(c) || !max.is_finite() || max < 0.0 {
                bad.push(("a box's content has no sane size", format!("{c:?} {max}")));
            }
        }
        // Icons: in their cells, and what a click on their picture is on.
        let view = self.cells_in_view();
        for (k, cell, bx) in &view {
            let m = self.metrics_of(*bx);
            let (icon, label) = self.item_parts(k, *cell, false, &m);
            if !sane(icon) || !sane(label) || !fits(icon, *cell, 1.0) {
                bad.push(("an icon is outside its cell", format!("{icon:?} {cell:?} {:?}", m.view)));
            }
            if label.x < cell.x - 2.0 || label.right() > cell.right() + 2.0 || (!m.row() && label.y < icon.y) {
                bad.push(("a name is outside its cell", format!("{label:?} {cell:?} {:?}", m.view)));
            }
            let p = Pt { x: icon.x + icon.w / 2.0, y: icon.y + icon.h / 2.0 };
            let in_box = bx.and_then(|id| self.box_by_id(id));
            let over = in_box.map(App::content_rect);
            if in_box.is_some_and(|b| self.search_box_gone(b) > 0.5) {
                continue;
            }
            // (The search field, its list and the sidebar are in front.)
            if self.on_pill(p) || self.panel_at(p) || self.side_covers(p) || self.search_hides(k) || !screen.contains(p) || over.is_some_and(|c| !c.contains(p)) {
                continue;
            }
            // (Boxes may lie on each other: then the one on top has it.)
            let top = self.layout.boxes.iter().rev().filter(|b| self.shown_rect(b).inflate(EDGE / 2.0).contains(p)).map(|b| b.id).collect::<Vec<_>>();
            if top.len() > bx.is_some() as usize {
                let kept_clear = self.layout.boxes.iter().filter(|b| !self.rolls_up(b)).any(|b| b.rect.intersects(&cell.inflate(-4.0)));
                if bx.is_none() && kept_clear && self.grid_room() {
                    bad.push(("a loose icon lies under a box", format!("{cell:?} under {top:?}, {:?}", self.layout.boxes.iter().map(|b| b.rect).collect::<Vec<_>>())));
                }
                continue;
            }
            match self.hit_test(p) {
                Hit::Item { key, in_box } if key == *k && in_box == *bx => {}
                // (Cut off at its box's edge: the edge is there to resize the box.)
                Hit::Edge { id, .. } if Some(id) == *bx => {}
                // (On a full desktop two can share a cell.)
                Hit::Item { key, in_box: None } if self.layout.loose.get(&key) == self.layout.loose.get(k) => {}
                other => bad.push(("a click on an icon is on something else", format!("{k:?} at {p:?} in {bx:?}: {other:?}; cell {cell:?}, grid {:?}, hit {:?}, tucked {}, loose {:?}", self.layout.loose.get(k), self.hit_rect(k, *cell, &m), self.is_tucked(None), self.layout.loose.len()))),
            }
            if !self.names_private() {
                match self.rename_spot(k) {
                    Some(((x, _, w), _)) if x - self.origin_px.x >= -1 && x - self.origin_px.x + w <= (self.size_dip.0 * self.scale) as i32 + 2 => {}
                    s => {
                        let part = over.is_some_and(|c| label.y < c.y - 2.0 || label.y > c.bottom() - 8.0);
                        if !part {
                            bad.push(("no place for the name field", format!("{s:?} {cell:?} on {:?}", self.size_dip)));
                        }
                    }
                }
            }
        }
        // The search field and its list, the sidebar.
        if self.settings.search.field || self.search.open {
            let p = self.pill_rect();
            if !sane(p) || !fits(p, screen, 1.0) {
                bad.push(("the search field is off the screen", format!("{p:?} on {:?}", self.size_dip)));
            }
        }
        if let Some(p) = self.panel_layout() {
            if !sane(p.frame) || !fits(p.frame, screen, 1.0) {
                bad.push(("the search results are off the screen", format!("{:?} on {:?}", p.frame, self.size_dip)));
            }
            let parts: Vec<Rect> = p.chips.iter().map(|c| c.2).chain([p.toggle, p.list, p.make, p.mv, p.cancel].into_iter().flatten()).collect();
            for (i, c) in parts.iter().enumerate() {
                if !fits(*c, p.frame, 1.0) {
                    bad.push(("a part of the search results sticks out of them", format!("{c:?} {:?} {:?}", p.frame, self.lang)));
                }
                if let Some(o) = parts[i + 1..].iter().find(|o| o.inflate(-1.0).intersects(&c.inflate(-1.0))) {
                    bad.push(("parts of the search results overlap", format!("{c:?} {o:?} {:?}", self.lang)));
                }
            }
        }
        if let Some(k) = self.side_keep_out() {
            for (key, c) in &self.layout.loose {
                let cell = self.grid.cell_rect(*c);
                if cell.inflate(-4.0).intersects(&k) && self.grid_room() {
                    bad.push(("a loose icon lies under the sidebar", format!("{key:?} {cell:?} {k:?}")));
                }
            }
        }
        // All of it drawn (into a list), and nothing drawn at no place.
        self.prepare();
        let (rdc, (w, h)) = (self.gpu.rdc.clone(), self.size_dip);
        match deskboxes_render::List::new(&rdc, w, h, |dc| self.paint_frame(dc)) {
            Err(e) => bad.push(("it could not be drawn", e.to_string())),
            Ok(list) => {
                if list.reach(0).iter().any(|q| ![q.left, q.top, q.right, q.bottom].iter().all(|v| v.is_finite())) {
                    bad.push(("something is drawn at no place", String::new()));
                }
            }
        }
        // Text on the boxes: against what is behind it, wallpaper and all.
        for b in &self.layout.boxes {
            let look = self.box_look(b);
            let at = Pt { x: b.rect.x + b.rect.w * 0.5, y: b.rect.y + header_h() * 0.5 };
            let wall = self.wall_color_at(at);
            let lum = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
            let mix = |a: f32, b: f32| lum(a + (b - a) * look.a);
            let l = 0.2126 * mix(wall.r, look.r) + 0.7152 * mix(wall.g, look.g) + 0.0722 * mix(wall.b, look.b);
            let contrast = if self.box_is_light(b) { (l + 0.05) / 0.05 } else { 1.05 / (l + 0.05) };
            // (Blended into the wallpaper, the box is not its color and its texts are the wallpaper's.)
            if contrast < 3.0 && !self.settings.icons.blend && b.blending() != "on" {
                bad.push(("a box's text is hard to read", format!("{contrast:.1}:1, look {look:?}, wall {wall:?}, light {}, opacity {}, color {:?}", self.box_is_light(b), b.style.opacity, App::box_color(b))));
            }
        }
        let _ = r;
        bad
    }

    /// Whether any cell of the desktop is free: an icon in the way has somewhere to go.
    fn grid_room(&self) -> bool {
        layout::nearest_free(&self.layout, &self.grid, Cell { col: 0, row: 0 }, &self.layout.loose.values().copied().collect()).is_some()
    }

    /// Combinations `from`..`to`: what is wrong, how often, and the first combination each shows in.
    pub fn check_combos(&mut self, dir: &std::path::Path) {
        let ask: Value = std::fs::read(dir.join("combos.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let (from, to) = (ask["from"].as_u64().unwrap_or(0), ask["to"].as_u64().unwrap_or(100));
        let until = Instant::now() + std::time::Duration::from_secs(ask["seconds"].as_u64().unwrap_or(50));
        let base = self.settings.clone();
        let mut found: BTreeMap<&'static str, (u64, u64, String)> = BTreeMap::new();
        let mut done = 0u64;
        let mut mem: Vec<u32> = vec![];
        let keep = ask["keep"].as_str().unwrap_or("").to_string();
        for seed in from..to {
            if Instant::now() > until {
                break;
            }
            let mut said = BTreeSet::new();
            // (A crash is told with its combination; what comes after it is not looked at.)
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.combo(seed, &base)));
            let crashed = r.is_err();
            for (what, how) in r.unwrap_or_else(|_| vec![("IT CRASHED", "see the log".into())]) {
                let e = found.entry(what).or_insert((0, seed, how));
                if said.insert(what) {
                    e.0 += 1;
                }
            }
            // (No messages are handled meanwhile: the pictures the workers answer with would pile up.)
            if keep != "events" {
                drop(crate::events::take());
            }
            if keep != "gpu" && done % 64 == 0 {
                self.gpu.trim();
            }
            if done % 500 == 0 {
                mem.push(mem_mb().0 as u32);
            }
            done += 1;
            if crashed {
                log::error!("combination {seed} crashed");
                break;
            }
        }
        let v: Vec<Value> = found.iter().map(|(k, (n, seed, how))| json!({ "what": k, "in": n, "first": seed, "how": how })).collect();
        let _ = std::fs::write(dir.join("combos-found.json"), serde_json::to_vec_pretty(&json!({ "done": done, "found": v, "mb": mem })).unwrap_or_default());
        self.settings = base;
    }
}
