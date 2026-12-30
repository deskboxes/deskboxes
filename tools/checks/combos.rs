// Optional, debug-only check (`tools/checks/combos.py`): combinations of the settings that can get
// in each other's way, on made-up desktops, each looked at with the code the desktop itself uses:
// where things are, what a click there is on, and what is drawn. Nothing is put on a screen.
use super::*;
use std::collections::BTreeMap;

struct Rnd(u64);

/// Frames made in parts that were compared (`parts_differ`).
static PARTS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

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
        s.look.title_bar = r.of(&[TitleBarStyle::Page, TitleBarStyle::Page, TitleBarStyle::Band, TitleBarStyle::Solid, TitleBarStyle::Clear]);
        s.look.align = r.of(&["left", "center"]).into();
        s.look.title_size = r.of(&[10.0, 12.0, 17.0, 24.0]);
        s.look.compact = r.on();
        s.look.radius = r.of(&[0.0, 8.0, 24.0]);
        s.look.title_weight = r.of(&["", "bold", "light"]).into();
        s.look.titles_on_hover = r.on();
        s.look.scroll_on_hover = r.on();
        s.look.title_buttons = r.on();
        s.look.buttons_always = r.on();
        s.look.outline = r.of(&["", "none", "accent", "white"]).into();
        s.look.outline_w = r.of(&[0.5, 1.0, 4.0]);
        s.tabs.style = r.of(&["windows", "underline", "glass"]).into();
        s.tabs.fill = r.on();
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
        // (Some of it glass, by its own switches.)
        for (part, _) in deskboxes_core::deskstyle::PARTS {
            s.set_glass(part, r.n(3) == 0);
        }
        s.set_glass_frost(r.of(&[0.0, 0.3, 0.5, 1.0]));
        if s.search.look("style").is_empty() && r.n(3) == 0 {
            s.search.look.insert("style".into(), "classic".into());
        }
        s.search.look.insert("size".into(), r.of(&["s", "m", "l"]).into());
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
                let (all, tabs) = (self.settings.look.clone(), self.settings.tabs.clone());
                for (key, values) in [
                    ("radius", vec![json!(0), json!(8), json!(24)]), ("outline", vec![json!(""), json!("none"), json!("accent"), json!("box"), json!("white")]), ("outlineW", vec![json!(0.5), json!(4)]),
                    ("titleBar", vec![json!("page"), json!("band"), json!("solid"), json!("clear")]), ("compact", vec![json!(true), json!(false)]), ("tabFill", vec![json!(true), json!(false)]), ("titleSize", vec![json!(10), json!(13), json!(22)]), ("titleFont", vec![json!(""), json!("Georgia")]), ("titleWeight", vec![json!("light"), json!("bold")]),
                    ("align", vec![json!("left"), json!("center")]), ("titleButtons", vec![json!(true), json!(false)]), ("buttonsAlways", vec![json!(true), json!(false)]), ("titlesHover", vec![json!(true), json!(false)]),
                    ("scrollHover", vec![json!(true), json!(false)]), ("tabStyle", vec![json!("windows"), json!("underline"), json!("glass")]),
                ] {
                    if r.of(&[true, false, false]) {
                        let i = r.of(&[0usize, 1, 2, 3, 4]) % values.len();
                        b.look.set(key, &values[i], &all, &tabs);
                    }
                }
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
            self.open_t.insert(b.id, crate::pace::Spring::resting(open));
        }
        self.sel = Selection::default();
        let query = r.of(&["", "", "a", "zzzz"]);
        self.search.open = !query.is_empty();
        self.search.focused = self.search.open;
        self.search.ed = TextEdit::new(query);
        self.update_search();
        self.sync_search_hide();
        self.at_rest();
        if let Some(k) = keys.get(r.n(keys.len())) {
            self.sel.select_only(k);
            self.hover = r.on().then(|| k.clone());
        }
        self.look_at(&mut r)
    }

    /// Everything that moves where it goes, as after a few seconds.
    fn at_rest(&mut self) {
        let then = Instant::now() - std::time::Duration::from_secs(5);
        self.search.settle();
        (self.search.open_t, self.search.panel_t, self.search.hide_t, self.search.hover_t) = (then, then, then, then);
        self.search.dim_t = self.search.dim_t.map(|_| then);
        (self.pages.anim, self.pages.other, self.pages.sliding) = (None, None, false);
        self.tucked.1 = then;
        self.size_glide = None;
        self.scroll_from.clear();
        self.glide.clear();
        self.box_glide.clear();
        self.moving.settle();
        self.rolled();
    }

    /// Boxes rolled up or down as far as they go.
    fn rolled(&mut self) {
        let open: Vec<(u32, bool)> = self.layout.boxes.iter().map(|b| (b.id, self.want_open(b))).collect();
        for (id, o) in open {
            self.open_t.insert(id, crate::pace::Spring::resting(if o { 1.0 } else { 0.0 }));
        }
    }

    /// The pointer goes somewhere: a frame in which only what it left and came to is made again,
    /// against all of it made again.
    fn parts_differ(&mut self, r: &mut Rnd) -> Option<String> {
        let (w, h) = self.size_dip;
        self.at_rest();
        (self.tip, self.tab_anim) = (None, None);
        for _ in 0..40 {
            self.draw();
            if !self.moved.any() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        let rdc = self.gpu.rdc.clone();
        // (Something going on by the clock, in the frame just made: that is not a part's doing.)
        let list = deskboxes_render::List::new(&rdc, w, h, |dc| self.paint_frame(dc)).ok()?;
        if let Some(first) = self.surf.as_ref()?.differs(&list).first() {
            return (!self.moved.any()).then(|| format!("drawn twice it differs, at {first:?}"));
        }
        for _ in 0..3 {
            let cells = self.cells_in_view();
            let p = match r.n(4) {
                0 => Pt { x: r.n(w as usize) as f32, y: r.n(h as usize) as f32 },
                _ if cells.is_empty() => return None,
                _ => {
                    let c = cells[r.n(cells.len())].1;
                    Pt { x: c.x + c.w / 2.0, y: c.y + c.h / 2.0 }
                }
            };
            let whole = self.stats.whole_lists;
            self.on_mouse_move(p);
            self.draw_requested();
            // (Made whole, or going on by the clock: nothing to compare.)
            let m = &self.moved;
            if self.stats.whole_lists != whole || m.other || m.undo_bar || !m.widgets.is_empty() || !self.appearing.is_empty() || !matches!(self.drag, Drag::None) {
                continue;
            }
            PARTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let rdc = self.gpu.rdc.clone();
            let list = deskboxes_render::List::new(&rdc, w, h, |dc| self.paint_frame(dc)).ok()?;
            let at = self.surf.as_ref()?.differs(&list);
            if let Some(first) = at.first() {
                return Some(format!("{} place(s), first {first:?}, the pointer at {p:?}", at.len()));
            }
        }
        None
    }

    /// Something done at random on the desktop, as with a hand on the mouse; what it was.
    fn do_something(&mut self, r: &mut Rnd, ids: &mut BTreeSet<String>) -> String {
        // Somewhere: anywhere, or on something.
        let (w, h) = self.size_dip;
        let mut spots: Vec<Pt> = vec![];
        let mid = |r: Rect| Pt { x: r.x + r.w / 2.0, y: r.y + r.h / 2.0 };
        for b in &self.layout.boxes {
            let s = self.shown_rect(b);
            spots.extend([mid(s), Pt { x: s.right() - 1.0, y: s.bottom() - 1.0 }, Pt { x: s.x + 6.0, y: s.y + 6.0 }]);
            spots.extend(self.header_layout(b).tabs.iter().map(|t| mid(*t)));
            spots.push(mid(self.header_add_rect(b)));
        }
        spots.extend(self.layout.widgets.iter().chain(&self.layout.sidebar.widgets).map(|w| mid(self.widget_rect(w))));
        let cells = self.cells_in_view();
        let place = |r: &mut Rnd| match r.n(3) {
            0 => Pt { x: r.n(w as usize) as f32, y: r.n(h as usize) as f32 },
            1 if !cells.is_empty() => mid(cells[r.n(cells.len())].1),
            _ if !spots.is_empty() => spots[r.n(spots.len())],
            _ => Pt { x: w / 2.0, y: h / 2.0 },
        };
        let (p, q) = (place(r), place(r));
        // (Nothing that opens, launches or asks Windows for something.)
        fn walk(v: &Value, out: &mut Vec<String>) {
            for e in v.as_array().into_iter().flatten() {
                if e["enabled"].as_bool() != Some(false) {
                    if let Some(id) = e["id"].as_str().filter(|_| e["children"].as_array().is_none_or(|c| c.is_empty())) {
                        out.push(id.to_string());
                    }
                    walk(&e["children"], out);
                }
            }
        }
        let quiet = |c: &String| {
            !["dbx.folderexplore", "dbx.fb", "dbx.turnoff", "dbx.disable", "dbx.restore", "dbx.save", "showdesktop", "paste", "dbx.w.taskmgr", "dbx.w.open", "dbx.w.folder:", "dbx.w.copynote"].iter().any(|n| c.starts_with(n))
        };
        let what = r.n(16);
        // (Keys, pages and undo reach the desktop only once nothing is being typed.)
        if matches!(what, 8 | 10..) {
            self.end_rename(true);
            self.widget_edit_close(true);
        }
        match what {
            0..=2 => {
                // A right-click, and something from the menu it brings.
                self.on_rbutton_down(p);
                self.on_rbutton_up(p);
                self.pages.menu_own = None;
                // (The sidebar's handle, the search and the page's name have menus of their own.)
                if self.side_menu_at(p) || self.on_pill(p) || self.page_pill_rect().is_some_and(|r| r.contains(p)) {
                    return "nothing".into();
                }
                let (hit, v) = match self.widget_menu_at(p) {
                    Some(id) => {
                        self.widget_menu(id, p);
                        (Hit::Empty, Value::from(self.pages.menu_own.take().unwrap_or_default()))
                    }
                    None => {
                        let hit = self.hit_test(p);
                        let v = self.menu_request(&hit, p, None)["extra"].clone();
                        (hit, v)
                    }
                };
                self.menu_replay = None;
                let mut all = vec![];
                walk(&v, &mut all);
                ids.extend(all.iter().map(|c| c.split(':').next().unwrap_or("").to_string()));
                all.retain(quiet);
                if all.is_empty() {
                    return "nothing".into();
                }
                let c = all[r.n(all.len())].clone();
                self.on_command(&c, Some(MenuCtx { at: p, hit: hit.clone(), new_rect: None }));
                format!("{c} on {hit:?}")
            }
            3..=5 => {
                // Something dragged there, on the way there for a while.
                self.on_lbutton_down(p, false);
                let mut to = p;
                for i in 1..=4 {
                    to = if i == 4 { q } else { Pt { x: p.x + (q.x - p.x) * i as f32 / 4.0, y: p.y + (q.y - p.y) * i as f32 / 4.0 } };
                    if let After::OleDrag(..) = self.on_mouse_move(to) {
                        if let Some((keys, start)) = self.own_drag.take() {
                            self.ole_fallback = true;
                            self.drag = Drag::Items { keys, start, cur: to };
                        }
                    }
                }
                let over = if r.n(8) == 0 {
                    self.cancel_drag();
                    ", called off"
                } else {
                    ""
                };
                self.on_lbutton_up(to);
                format!("dragged {p:?} to {to:?}{over}")
            }
            6 => {
                // A click (not on a search result: it opens it), a double click where nothing opens.
                if self.panel_at(p) {
                    return "nothing".into();
                }
                let twice = r.on() && !matches!(self.hit_test(p), Hit::Item { .. }) && self.widget_at(p).is_none();
                self.on_lbutton_down(p, false);
                self.on_lbutton_up(p);
                if twice {
                    self.on_lbutton_down(p, true);
                    self.on_lbutton_up(p);
                }
                format!("clicked {p:?} twice {twice}")
            }
            7 => {
                let (by, ctrl) = (r.of(&[120i16, -120, -360]), r.n(4) == 0);
                self.on_wheel(p, by, ctrl);
                format!("wheel {by} ctrl {ctrl} at {p:?}")
            }
            8 => {
                let k = r.of(&[VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN, VK_TAB, VK_HOME, VK_END, VK_ESCAPE, VK_F2, VK_DELETE, VK_BACK]);
                self.on_key(k);
                format!("key {:#x}", k.0)
            }
            9 => {
                // The name being typed, or a search.
                if self.rename.is_some() || self.box_edit.is_some() {
                    let keep = r.n(4) != 0;
                    if let Some(e) = self.box_edit.as_mut() {
                        e.ed = TextEdit::new(r.of(&["", "New name", "Another, very much longer name than there is room for"]));
                    }
                    self.end_rename(keep);
                    return format!("naming ended, kept {keep}");
                }
                if r.on() {
                    self.close_search();
                    return "search closed".into();
                }
                // (The whole desktop, or one box.)
                let ids: Vec<u32> = self.layout.boxes.iter().map(|b| b.id).collect();
                let scope = if ids.is_empty() || r.on() { None } else { Some(r.of(&ids)) };
                self.open_search(scope);
                let what = r.of(&["a", "zzzz", "", "file"]);
                self.search.ed = TextEdit::new(what);
                self.update_search();
                self.sync_search_hide();
                format!("search {what:?} in {scope:?}")
            }
            10 => {
                use deskboxes_core::pages as pg;
                let all = pg::ids(&self.layout);
                let id = all[r.n(all.len())];
                match r.n(5) {
                    0 if all.len() < 5 => {
                        self.change_layout(|l, _| {
                            pg::new_page(l, "A page", None);
                        });
                        "a page made".into()
                    }
                    1 if all.len() > 1 => {
                        self.delete_page(id);
                        format!("page {id} deleted")
                    }
                    2 => match self.layout.boxes.first().map(|b| b.id) {
                        Some(b) => {
                            self.change_layout(|l, g| {
                                pg::move_box_to_page(l, b, id, g);
                            });
                            format!("box {b} to page {id}")
                        }
                        None => "nothing".into(),
                    },
                    _ => {
                        self.go_page(id);
                        format!("page {id} shown")
                    }
                }
            }
            12 | 13 => {
                // Something changed in Settings meanwhile.
                let (scope, key, v) = r.of(&[
                    ("look", "titleBar", json!("clear")), ("look", "titleBar", json!("band")), ("look", "align", json!("left")), ("look", "titleSize", json!(24.0)), ("look", "titleSize", json!(9.0)),
                    ("look", "radius", json!(20.0)), ("look", "titlesHover", json!(true)), ("look", "titleButtons", json!(true)), ("look", "titleButtons", json!(false)), ("look", "buttonsAlways", json!(false)),
                    ("look", "outline", json!("white")), ("look", "outlineW", json!(4.0)), ("look", "reset", json!(null)), ("rollup", "edges", json!(true)), ("rollup", "edges", json!(false)), ("rollup", "reveal", json!("click")),
                    ("look", "titleBar", json!("page")), ("look", "compact", json!(true)), ("look", "compact", json!(false)), ("tabs", "fill", json!(true)), ("tabs", "fill", json!(false)), ("tabs", "style", json!("windows")), ("tabs", "style", json!("underline")), ("tabs", "hoverSwitch", json!(true)), ("tabs", "combine", json!(false)), ("tabs", "combine", json!(true)),
                    ("az", "letterBar", json!(true)), ("az", "letterBar", json!(false)), ("az", "letterTags", json!(true)), ("search", "field", json!(false)), ("search", "field", json!(true)), ("search", "position", json!("top")),
                    ("search", "collapsed", json!(true)), ("search", "width", json!(5000.0)), ("search", "width", json!(0.0)), ("search", "hide", json!(true)), ("search", "hide", json!(false)), ("search", "results", json!(false)),
                    ("icons", "blend", json!(true)), ("icons", "blend", json!(false)), ("icons", "desktop", json!(true)), ("icons", "tint", json!("box")), ("select", "outline", json!("always")), ("select", "radius", json!(20.0)), ("select", "shape", json!("apart")), ("select", "preset", json!("glass")), ("style", "icons", json!("glass")), ("style", "icons", json!("windows")),
                    ("extras", "smoothScroll", json!(false)), ("extras", "smoothScroll", json!(true)), ("default", "applyAll", json!(true)), ("extras", "snap", json!(false)), ("extras", "snap", json!(true)), ("extras", "rightClick", json!("press")), ("extras", "ctrlWheel", json!(true)), ("app", "undo", json!(null)),
                    ("widget", "matchBoxes", json!(true)), ("widget", "sidebar.on", json!(true)), ("widget", "sidebar.on", json!(false)), ("widget", "sidebar.left", json!(true)), ("widget", "sidebar.pinned", json!(true)),
                    ("widget", "sidebar.pinned", json!(false)), ("widget", "add", json!("clock")), ("widget", "add", json!("todo")), ("pages", "enabled", json!(true)),
                ]);
                self.apply_setting(&json!({ "scope": scope, "key": key, "value": v }));
                format!("setting {scope}.{key} = {v}")
            }
            14 => {
                // Something done from Box settings.
                let Some(id) = (!self.layout.boxes.is_empty()).then(|| self.layout.boxes[r.n(self.layout.boxes.len())].id) else { return "nothing".into() };
                let c = r.of(&[
                    "dbx.removetab", "dbx.addtab", "dbx.detachtab", "dbx.az", "dbx.rollup", "dbx.sortnow", "sort.name", "sort.type", "sort.size", "dbx.view:list", "dbx.view:details", "dbx.view:tiles", "dbx.view:covers", "dbx.view:xl",
                    "dbx.view:desktop", "dbx.allview:list", "dbx.tint:box", "dbx.tint:off", "dbx.color:#FFEE88", "dbx.tabcolor:#336699", "dbx.copystyle", "dbx.pastestyle", "dbx.lock:size", "dbx.lock:tabs", "dbx.lock:place", "dbx.lockall", "dbx.privacy",
                ]);
                let tab = self.box_by_id(id).map(|b| b.tabs[b.active_tab].id);
                self.apply_setting(&json!({ "scope": "cmd", "key": c, "box": id, "tabId": tab }));
                format!("{c} for box {id}")
            }
            _ => {
                if r.n(12) == 0 {
                    self.redo();
                    "redo".into()
                } else {
                    self.undo();
                    "undo".into()
                }
            }
        }
    }

    /// Something that must hold whatever was done, and does not.
    fn not_right(&self) -> Option<String> {
        let l = &self.layout;
        let (mut at, mut ids) = (BTreeMap::new(), BTreeSet::new());
        let pages = std::iter::once((l.page, &l.boxes, &l.loose, &l.widgets)).chain(l.parked.iter().map(|(id, p)| (*id, &p.boxes, &p.loose, &p.widgets)));
        for (page, boxes, loose, widgets) in pages {
            for (k, c) in loose {
                if let Some(was) = at.insert(k.clone(), format!("page {page} {c:?}")) {
                    return Some(format!("an icon is in two places: {k:?} {was}, {:?}", at[k]));
                }
            }
            for b in boxes {
                if !ids.insert(b.id) || b.tabs.is_empty() || b.active_tab >= b.tabs.len() {
                    return Some(format!("a box is there twice or shows no tab: {} {}/{}", b.id, b.active_tab, b.tabs.len()));
                }
                let r = b.rect;
                if ![r.x, r.y, r.w, r.h].iter().all(|v| v.is_finite()) || r.x < -1.0 || r.y < -1.0 || r.right() > self.size_dip.0 + 1.0 || r.bottom() > self.size_dip.1 + 1.0 || r.w < 40.0 || r.h < header_h().min(crate::app::header_of(b)) {
                    return Some(format!("a box is off the screen or too small: {r:?} on {:?}", self.size_dip));
                }
                for (t, k) in b.tabs.iter().filter(|_| !b.is_folder()).flat_map(|t| t.items.iter().map(move |k| (t.id, k))) {
                    if let Some(was) = at.insert(k.clone(), format!("page {page} box {} tab {t}", b.id)) {
                        return Some(format!("an icon is in two places: {k:?} {was}, {:?}", at[k]));
                    }
                }
            }
            for w in widgets {
                if !ids.insert(w.id) || !w.rect.x.is_finite() || !w.rect.y.is_finite() {
                    return Some(format!("a widget is there twice or nowhere: {} {:?}", w.id, w.rect));
                }
            }
        }
        if let Some(w) = l.sidebar.widgets.iter().find(|w| !ids.insert(w.id)) {
            return Some(format!("a widget is in the sidebar and elsewhere: {}", w.id));
        }
        if let Some(k) = self.items.keys().find(|k| !at.contains_key(*k)) {
            return Some(format!("an icon is nowhere: {k:?}"));
        }
        if let Some(k) = at.keys().find(|k| !self.items.contains_key(*k)) {
            return Some(format!("a file that is not there has a place: {k:?}"));
        }
        // Two in one cell only while the desktop is full.
        let mut cells: BTreeMap<(i32, i32), usize> = BTreeMap::new();
        l.loose.values().for_each(|c| *cells.entry((c.col, c.row)).or_default() += 1);
        if let Some((c, n)) = cells.iter().find(|(_, n)| **n > 1).filter(|_| self.grid_room()) {
            return Some(format!("{n} icons in one cell with room left: {c:?}"));
        }
        // None under a box that stays open, while there is room elsewhere.
        for b in l.boxes.iter().filter(|b| !self.rolls_up(b)) {
            if let Some((k, c)) = l.loose.iter().find(|(_, c)| self.grid.cell_rect(**c).inflate(-4.0).intersects(&b.rect)).filter(|_| self.grid_room()) {
                return Some(format!("a loose icon is under box {}: {k:?} {c:?} {:?}", b.id, b.rect));
            }
        }
        if let Some(e) = self.box_edit.as_ref().filter(|e| self.box_by_id(e.id).is_none()) {
            return Some(format!("a box that is gone is being named: {}", e.id));
        }
        if let Some(e) = self.rename.as_ref().filter(|e| !self.items.contains_key(&e.key)) {
            return Some(format!("a file that is gone is being named: {:?}", e.key));
        }
        if let Some(k) = self.sel.set.iter().find(|k| !self.items.contains_key(*k)) {
            return Some(format!("a file that is gone is selected: {k:?}"));
        }
        None
    }

    /// Desktop number `seed` with things done to it: what is wrong then.
    fn play(&mut self, seed: u64, base: &Settings, ids: &mut BTreeSet<String>) -> Vec<(&'static str, String)> {
        self.end_rename(false);
        self.cancel_drag();
        self.widget_edit_close(false);
        self.pages = Default::default();
        self.tucked = (false, Instant::now());
        self.combo(seed, base);
        self.settings.pages.enabled = true;
        self.hist = Default::default();
        let mut r = Rnd(seed.wrapping_mul(0xD6E8_FEB8_6659_FD93) | 1);
        let mut trail: Vec<String> = vec![];
        for _ in 0..30 {
            let drag = !matches!(self.drag, Drag::None);
            trail.push(self.do_something(&mut r, ids));
            if !drag && !matches!(self.drag, Drag::None) && !self.widget_held() {
                return vec![("a drag goes on after the button is up", format!("{trail:?}"))];
            }
            if let Some(e) = self.not_right() {
                return vec![("not right after some actions", format!("{e} -- {trail:?}"))];
            }
            if r.n(12) == 0 {
                if let Some(e) = self.parts_differ(&mut r) {
                    return vec![("what was drawn again alone is not as when all is drawn", format!("{e} -- {trail:?}"))];
                }
            }
        }
        self.end_rename(r.on());
        self.widget_edit_close(true);
        // Undone and done again: the same desktop.
        let was = self.layout.clone();
        let mut n = 0;
        while self.hist.can_undo() && n < 60 {
            self.undo();
            n += 1;
        }
        if let Some(e) = self.not_right() {
            return vec![("not right after undoing it all", format!("{e} -- {trail:?}"))];
        }
        for _ in 0..n {
            self.redo();
        }
        if let Some(e) = self.not_right() {
            return vec![("not right after doing it all again", format!("{e} -- {trail:?}"))];
        }
        let places = |l: &MonitorLayout| -> BTreeMap<ItemKey, u32> {
            let mut m = BTreeMap::new();
            for (page, boxes, loose) in std::iter::once((l.page, &l.boxes, &l.loose)).chain(l.parked.iter().map(|(id, p)| (*id, &p.boxes, &p.loose))) {
                m.extend(loose.keys().map(|k| (k.clone(), page)));
                m.extend(boxes.iter().flat_map(|b| &b.tabs).flat_map(|t| t.items.iter().map(|k| (k.clone(), 1000 + t.id))));
            }
            m
        };
        let (a, b) = (places(&was), places(&self.layout));
        if a != b {
            let d: Vec<_> = a.iter().filter(|(k, v)| b.get(*k) != Some(*v)).take(3).collect();
            return vec![("undone and done again, icons are elsewhere", format!("{n} steps, {d:?} -- {trail:?}"))];
        }
        self.at_rest();
        if self.tucked.0 {
            return vec![];
        }
        self.look_at(&mut r).into_iter().map(|(w, h)| (w, format!("{h} -- {trail:?}"))).collect()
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
            if !sane(shown) || shown.h < crate::app::header_of(b).min(b.rect.h) - 0.5 {
                bad.push(("a box is not tall enough for its title", format!("{shown:?}")));
            }
            let head = Rect::new(shown.x, shown.y, shown.w, crate::app::header_of(b));
            // (Not while they are on their way to another order: they pass each other then.)
            for (i, t) in hl.tabs.iter().enumerate().filter(|_| !self.tabs_gliding(b.id)) {
                if !sane(*t) || !fits(*t, head, 1.0) {
                    bad.push(("a title or tab sticks out of its box", format!("tab {i} {t:?} of {} in {head:?}", hl.tabs.len())));
                }
                if hl.tabs.get(i + 1).is_some_and(|n| n.x < t.right() - 0.5) {
                    bad.push(("tabs overlap", format!("{t:?} {:?}", hl.tabs[i + 1])));
                }
                if b.tabs.len() > 1 && self.look_of(b).buttons_always && self.fully_open(b) {
                    for x in self.title_btn_rects(b).into_iter().flatten().chain([hl.add]) {
                        if t.w > 1.0 && t.right() > x.x + 1.0 && t.x < x.right() - 1.0 {
                            bad.push(("a tab lies under a title button", format!("{t:?} {x:?} in {head:?}")));
                        }
                    }
                }
            }
            // The buttons beside each other, each in the title.
            if self.look_of(b).buttons_always && self.fully_open(b) {
                let mut btns: Vec<Rect> = self.title_btn_rects(b).into_iter().flatten().chain([self.title_search_rect(b)]).chain(self.title_lock_rect(b)).filter(|x| x.w > 0.0).collect();
                if !self.locks(b).tabs {
                    btns.push(hl.add);
                }
                btns.sort_by(|a, b| a.x.total_cmp(&b.x));
                for w in btns.windows(2).filter(|w| w[1].x < w[0].right() - 0.5) {
                    bad.push(("two title buttons lie on each other", format!("{:?} {:?} in {head:?}, {} tabs", w[0], w[1], b.tabs.len())));
                }
                if let Some(x) = btns.iter().find(|x| !fits(**x, head, 0.5)) {
                    bad.push(("a title button sticks out of its box", format!("{x:?} in {head:?}, {} tabs", b.tabs.len())));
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
            // (A box one icon wide has no room for a tile's name: cut off with the box.)
            if (!m.row() || cell.w > 100.0) && (label.x < cell.x - 2.0 || label.right() > cell.right() + 2.0) || (!m.row() && label.y < icon.y) {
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
                other => bad.push(("a click on an icon is on something else", format!("{k:?} at {p:?} in {bx:?}: {other:?}; cell {cell:?}, grid {:?}, hit {:?}, tucked {}, loose {:?}, box {:?}", self.layout.loose.get(k), self.hit_rect(k, *cell, &m), self.is_tucked(None), self.layout.loose.len(), in_box.map(|b| (b.rect, self.shown_rect(b), self.openness(b), over, b.view(), b.az))))),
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
            let at = Pt { x: b.rect.x + b.rect.w * 0.5, y: b.rect.y + crate::app::header_of(b) * 0.5 };
            let wall = self.wall_color_at(at);
            let lum = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
            // (One of Windows' materials, or glass, is what it comes to there.)
            let made = self.box_made(b).map(|m| (m, self.material_color(m, at)));
            let (look, wall) = made.map_or((look, wall), |(_, c)| (deskboxes_render::Color { a: 1.0, ..c }, c));
            // (Clear glass is as hard to read on as what is behind it: its letters have a shadow.)
            if made.is_some_and(|(m, _)| m.kind == deskboxes_render::Kind::Liquid && m.clear > 128) {
                continue;
            }
            let mix = |a: f32, b: f32| lum(a + (b - a) * look.a);
            let l = 0.2126 * mix(wall.r, look.r) + 0.7152 * mix(wall.g, look.g) + 0.0722 * mix(wall.b, look.b);
            let contrast = if self.box_is_light(b) { (l + 0.05) / 0.05 } else { 1.05 / (l + 0.05) };
            // (Blended into the wallpaper, the box is not its color and its texts are the wallpaper's.)
            // (Light letters on bright glass have a soft shadow.)
            let least = if made.is_some_and(|(m, _)| m.kind == deskboxes_render::Kind::Liquid) && !self.box_is_light(b) { 2.2 } else { 3.0 };
            if contrast < least && !self.settings.icons.blend && b.blending() != "on" {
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

    // -------------------------------------------------------------------- lining up while dragged

    /// What is on the page a line can come from, found without the code that snaps: x (or y) of
    /// every edge and middle, and of the gaps beside things and in from the screen's edges.
    fn lines_there(&self, who: Moved, x: bool) -> Vec<f32> {
        let span = |r: Rect| if x { (r.x, r.right()) } else { (r.y, r.bottom()) };
        let (room, screen) = (span(self.room()), span(self.work));
        let mut v = vec![(screen.0 + screen.1) / 2.0, room.0, room.1, room.0 + 16.0, room.1 - 16.0, screen.0 + 16.0, screen.1 - 16.0];
        let mut things: Vec<Rect> = self.layout.boxes.iter().filter(|b| who != Moved::Box(b.id)).map(|b| self.shown_rect(b)).collect();
        things.extend(self.layout.widgets.iter().filter(|w| who != Moved::Widget(w.id)).map(|w| self.widget_rest(w)));
        if who != Moved::Search {
            things.push(self.pill_rect());
        }
        for (a, b) in things.into_iter().map(span) {
            v.extend([a, b, (a + b) / 2.0, a - 16.0, b + 16.0]);
        }
        v
    }

    /// Where the thing being dragged is (not where it is drawn, easing there).
    fn dragged_at(&self, who: Moved) -> Option<Rect> {
        let r = self.dragged().filter(|(w, _)| *w == who)?.1;
        let o = self.moving.offset(who);
        Some(r.offset(-o.x, -o.y))
    }

    /// Whether the lines shown are true: each goes through an edge or the middle of what is
    /// dragged, and through something there is on the page.
    fn lines_true(&self, who: Moved, at: Rect) -> Option<String> {
        use deskboxes_core::snap::Guide;
        for g in self.guides_shown() {
            let (v, lo, hi, x) = match g {
                Guide::V(v) => (v, at.x, at.right(), true),
                Guide::H(v) => (v, at.y, at.bottom(), false),
            };
            if ![lo, hi, (lo + hi) / 2.0].iter().any(|e| (e - v).abs() < 1.1) {
                return Some(format!("{g:?} is not on {at:?}"));
            }
            if !self.lines_there(who, x).iter().any(|e| (e - v).abs() < 1.1) {
                return Some(format!("nothing is at {g:?}, {who:?} at {at:?}"));
            }
        }
        None
    }

    /// Made-up desktop `seed`: a box, a widget and the search field dragged across it, all with
    /// the same rules.
    fn drag_across(&mut self, seed: u64, base: &Settings, seen: &mut BTreeSet<String>) -> Vec<(&'static str, String)> {
        self.end_rename(false);
        self.cancel_drag();
        self.combo(seed, base);
        let mut r = Rnd(seed.wrapping_mul(0xA24B_AED4_963E_E407) | 1);
        self.close_search();
        (self.settings.lock_all, self.settings.search.field, self.settings.extras.snap) = (false, true, r.n(6) != 0);
        self.at_rest();
        let mut whos = vec![Moved::Search];
        whos.extend(self.layout.boxes.first().map(|b| Moved::Box(b.id)));
        whos.extend(self.layout.widgets.first().map(|w| Moved::Widget(w.id)));
        let mid = |r: Rect| Pt { x: r.x + r.w / 2.0, y: r.y + r.h / 2.0 };
        for who in whos {
            self.at_rest();
            let from = match who {
                Moved::Box(id) => {
                    let orig = self.box_by_id(id).map(|b| b.rect).unwrap_or_default();
                    let start = Pt { x: orig.x + 3.0, y: orig.y + 3.0 };
                    self.move_start(who);
                    self.drag = Drag::MoveBox { id, start, orig, cur: start };
                    start
                }
                Moved::Widget(id) => {
                    let at = self.widget_by_id(id).map(|w| self.widget_rect(w)).unwrap_or_default();
                    // (By its corner: no button there. Another thing may lie over it.)
                    let p = Pt { x: at.x + 9.0, y: at.y + 9.0 };
                    self.on_lbutton_down(p, false);
                    p
                }
                _ => {
                    let p = mid(self.pill_rect());
                    self.on_lbutton_down(p, false);
                    p
                }
            };
            let mut p = from;
            let mut last = None;
            for _ in 0..4 {
                let to = Pt { x: r.n(self.work.w as usize) as f32, y: self.work.y + r.n(self.work.h as usize) as f32 };
                let n = 12 + r.n(30);
                for i in 1..=n {
                    let q = Pt { x: p.x + (to.x - p.x) * i as f32 / n as f32, y: p.y + (to.y - p.y) * i as f32 / n as f32 };
                    self.on_mouse_move(q);
                    self.rolled();
                    let Some(at) = self.dragged_at(who) else { continue };
                    let guides = self.guides_shown();
                    if let Some(e) = self.lines_true(who, at) {
                        return vec![("a line shows where nothing is", e)];
                    }
                    if !self.settings.extras.snap && !guides.is_empty() {
                        return vec![("lines with snapping off", format!("{who:?} {guides:?}"))];
                    }
                    let room = if who == Moved::Search { self.work } else { self.room() };
                    let fits = at.w > room.w || at.h > room.h || room.inflate(1.0).contains(Pt { x: at.x, y: at.y }) && at.right() <= room.right() + 1.0 && at.bottom() <= room.bottom() + 1.0;
                    if !fits && !matches!(who, Moved::Widget(_)) {
                        return vec![("dragged out of where it may be", format!("{who:?} {at:?} of {room:?}"))];
                    }
                    if !guides.is_empty() {
                        seen.insert(format!("{who:?}").split('(').next().unwrap_or("").to_string());
                    }
                    last = Some(at);
                }
                p = to;
                self.prepare();
                let (rdc, (w, h)) = (self.gpu.rdc.clone(), self.size_dip);
                if let Err(e) = deskboxes_render::List::new(&rdc, w, h, |dc| self.paint_frame(dc)) {
                    return vec![("a drag could not be drawn", format!("{who:?}: {e}"))];
                }
            }
            let over = self.dragged().is_none();
            self.on_lbutton_up(p);
            if self.dragged().is_some() || !self.guides_shown().is_empty() {
                return vec![("lines after it was let go", format!("{who:?}: {:?}, {:?}", self.dragged(), self.drag))];
            }
            let now = match who {
                Moved::Box(id) => self.box_by_id(id).map(|b| b.rect),
                Moved::Widget(id) => self.layout.widgets.iter().find(|w| w.id == id).map(|w| w.rect),
                _ => None,
            };
            if let (Some(a), Some(b), false) = (last, now, over) {
                if (a.x - b.x).abs() > 1.0 || (a.y - b.y).abs() > 1.0 {
                    return vec![("it did not stay where it was let go", format!("{who:?} {a:?} {b:?}"))];
                }
            }
        }
        vec![]
    }

    /// Esc while a widget is moved or resized, the clipboard's trash, and Undo for what clears
    /// many things at once.
    fn ways_back(&mut self, seed: u64, base: &Settings) -> Vec<(&'static str, String)> {
        self.end_rename(false);
        self.cancel_drag();
        self.widget_press_lost();
        self.combo(seed, base);
        self.close_search();
        // (The search field could lie over the widget.)
        (self.settings.lock_all, self.settings.privacy.on, self.settings.search.field) = (false, false, false);
        self.layout.boxes.clear();
        self.layout.sidebar = Default::default();
        let mut w = Widget { id: 950, kind: "todo".into(), size: "m".into(), ..Default::default() };
        w.opts.insert("items".into(), "1\ta\n0\tb\n1\tc".into());
        let (ww, wh) = crate::widgets::dims(&w);
        w.rect = Rect::new(self.work.x + 40.0, self.work.y + 40.0, ww, wh);
        let clip = Widget { id: 951, kind: "clipboard".into(), size: "s".into(), rect: Rect::new(self.work.x + 420.0, self.work.y + 40.0, 164.0, 164.0), ..Default::default() };
        self.layout.widgets = vec![w, clip];
        self.hist = Default::default();
        self.at_rest();
        let rect = |s: &Self| s.widget_by_id(950).map(|w| (w.rect, w.size.clone()));
        let items = |s: &Self| s.widget_by_id(950).map(|w| w.opt("items").to_string()).unwrap_or_default();
        let was = rect(self);
        let at = was.as_ref().map(|r| r.0).unwrap_or_default();
        for (what, p) in [("moving", Pt { x: at.x + 9.0, y: at.y + 9.0 }), ("resizing", Pt { x: at.right() - 1.0, y: at.y + at.h / 2.0 })] {
            self.on_lbutton_down(p, false);
            self.on_mouse_move(Pt { x: p.x + 30.0, y: p.y + 30.0 });
            self.on_mouse_move(Pt { x: p.x + 220.0, y: p.y + 60.0 });
            if !self.widget_held() {
                return vec![("a widget is not held", what.into())];
            }
            self.widget_press_lost();
            self.on_lbutton_up(Pt { x: p.x + 220.0, y: p.y + 60.0 });
            if rect(self) != was || self.hist.can_undo() || !self.guides_shown().is_empty() {
                return vec![("Esc did not put the widget back", format!("{what}: {was:?} {:?}", rect(self)))];
            }
        }
        // Completed tasks cleared, one added, then Undo: all of them.
        self.widget_command("dbx.w.cleardone:950", Pt::default());
        if items(self) != "0\tb" || self.hist.next_label(true) != Some("done") || self.undo_bar.is_none() {
            return vec![("no Undo for cleared tasks", items(self))];
        }
        self.widget_set_opt(950, "items", "0\tb\n0\tnew");
        self.undo();
        if items(self) != "1\ta\n0\tb\n1\tc\n0\tnew" {
            return vec![("Undo lost tasks", items(self))];
        }
        // A page deleted.
        self.settings.pages.enabled = true;
        self.change_layout(|l, _| {
            deskboxes_core::pages::new_page(l, "Second", None);
        });
        let last = deskboxes_core::pages::ids(&self.layout).last().copied().unwrap_or(0);
        self.delete_page(last);
        if self.hist.next_label(true) != Some("page") || self.undo_bar.is_none() || deskboxes_core::pages::count(&self.layout) != 1 {
            return vec![("no Undo for a deleted page", String::new())];
        }
        self.undo();
        if deskboxes_core::pages::count(&self.layout) != 2 {
            return vec![("the page did not come back", String::new())];
        }
        // The clipboard's trash: nothing to clear, no question; something, asked.
        self.pages.dialog_pending = None;
        self.clip_for_test(0);
        self.widget_command("dbx.w.clearclipboard:951", Pt::default());
        if self.pages.dialog_pending.is_some() {
            return vec![("asked to clear nothing", String::new())];
        }
        self.clip_for_test(1);
        self.widget_command("dbx.w.clearclipboard:951", Pt::default());
        match self.pages.dialog_pending.take() {
            Some((_, crate::pages::Ask::ClearClipboard, body)) if body["title"].as_str().is_some_and(|t| !t.is_empty()) && body["body"].as_str().is_some_and(|t| !t.is_empty()) => {}
            other => return vec![("the clipboard is cleared without asking", format!("{other:?}"))],
        }
        // Another language: all of the desktop drawn again at once, its widgets too.
        let (gen, was) = (self.wid.gen, self.settings.language.clone());
        let mut speak = |app: &mut App, l: &str| app.apply_setting(&json!({ "scope": "app", "id": 0, "key": "language", "value": l }));
        self.others_dirty = false;
        speak(self, if self.lang == deskboxes_i18n::Lang::Pl { "en" } else { "pl" });
        let shown = self.others_dirty && self.wid.gen != gen;
        speak(self, &was);
        if !shown {
            return vec![("another language waits to be shown", String::new())];
        }
        // The search field put back, and that undone.
        self.settings.search.at = Some([0.2, 0.3]);
        let was = self.settings.search.clone();
        self.apply_setting(&json!({ "scope": "search", "id": 0, "key": "reset", "value": true }));
        let reset = self.settings.search.at.is_none();
        self.apply_setting(&json!({ "scope": "app", "id": 0, "key": "undo", "value": true }));
        if !reset || self.settings.search != was {
            return vec![("the search field did not go back", format!("{:?}", self.settings.search.at))];
        }
        vec![]
    }

    /// Pictures of drags on a tidy desktop, to look at: `snap-<n>-<what>.bgra` (width, then rows).
    fn snap_pictures(&mut self, dir: &std::path::Path, base: &Settings) {
        // (One with enough icons.)
        for seed in 1.. {
            self.combo(seed, base);
            if self.items.len() >= 40 {
                break;
            }
        }
        self.settings = base.clone();
        self.settings.search.field = true;
        (self.scale, self.size_dip, self.work) = (1.0, (1600.0, 900.0), Rect::new(0.0, 0.0, 1600.0, 852.0));
        (self.icon_dip, self.icon_px) = (48.0, 48);
        self.grid = Grid::new(self.work, 76.0, 100.0);
        self.wall = None;
        let keys: Vec<ItemKey> = { let mut v: Vec<_> = self.items.keys().cloned().collect(); v.sort(); v };
        let mut l = MonitorLayout::default();
        let style = self.settings.default_style.clone();
        let a = layout::create_box(&mut l, Rect::new(120.0, 90.0, 324.0, 243.0), "Work", style.clone());
        let b = layout::create_box(&mut l, Rect::new(1010.0, 400.0, 324.0, 243.0), "Games", style);
        layout::reconcile(&mut l, &keys, &self.grid);
        for (i, id) in [a, b].into_iter().enumerate() {
            let mine: Vec<ItemKey> = keys.iter().skip(i * 7).take(7).cloned().collect();
            let tab = l.boxes.iter().find(|b| b.id == id).map_or(0, |b| b.active_tab);
            layout::move_to_tab(&mut l, &mine, id, tab, None);
        }
        for (id, kind, x, y) in [(900, "clock", 640.0, 90.0), (901, "calendar", 640.0, 420.0)] {
            let mut w = Widget { id, kind: kind.into(), size: "m".into(), ..Default::default() };
            let (ww, wh) = crate::widgets::dims(&w);
            w.rect = Rect::new(x, y, ww, wh);
            l.widgets.push(w);
        }
        self.layout = l;
        self.items_gen += 1;
        self.layout_gen += 1;
        self.sync_roll();
        self.close_search();
        self.sel = Selection::default();
        let shot = |s: &mut Self, name: &str| {
            std::thread::sleep(std::time::Duration::from_millis(120));
            let open: Vec<u32> = s.layout.boxes.iter().map(|b| b.id).collect();
            for id in open {
                s.open_t.insert(id, crate::pace::Spring::resting(1.0));
            }
            // (What is made on the way, shadows and texts, cannot be made into a picture: then again.)
            for _ in 0..8 {
                s.prepare();
                let _ = deskboxes_render::List::new(&s.gpu.rdc.clone(), 1600.0, 900.0, |dc| s.paint(dc));
                let px = s.gpu.render_pixels(1600, 900, 1.0, (0.0, 0.0), |dc| {
                    deskboxes_render::fill_rect(dc, deskboxes_render::rect(0.0, 0.0, 1600.0, 900.0), deskboxes_render::rgba(58, 84, 112, 1.0))?;
                    s.paint(dc)
                });
                if let Ok(px) = px {
                    let mut out = 1600u32.to_le_bytes().to_vec();
                    out.extend(px);
                    let _ = std::fs::write(dir.join(format!("snap-{name}.bgra")), out);
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(60));
            }
            log::error!("no picture {name}");
        };
        let carry = |s: &mut Self, id: u32, dx: f32, dy: f32| {
            let orig = s.box_by_id(id).map(|b| b.rect).unwrap_or_default();
            let start = Pt { x: orig.x + 60.0, y: orig.y + 12.0 };
            s.move_start(Moved::Box(id));
            s.drag = Drag::MoveBox { id, start, orig, cur: start };
            s.on_mouse_move(Pt { x: start.x + dx, y: start.y + dy });
        };
        self.at_rest();
        shot(self, "0-rest");
        carry(self, b, 0.0, -306.0);
        shot(self, "1-box-tops");
        self.cancel_drag();
        carry(self, b, -550.0, -56.0);
        shot(self, "2-box-beside-and-middle");
        self.cancel_drag();
        carry(self, b, 270.0, 206.0);
        shot(self, "3-box-corner");
        self.cancel_drag();
        carry(self, b, -880.0, -308.0);
        shot(self, "4-box-over-title");
        self.cancel_drag();
        let p = Pt { x: 649.0, y: 99.0 };
        self.on_lbutton_down(p, false);
        self.on_mouse_move(Pt { x: p.x - 175.0, y: p.y + 4.0 });
        self.on_mouse_move(Pt { x: p.x - 176.0, y: p.y + 4.0 });
        shot(self, "5-widget-beside-box");
        self.widget_press_lost();
        let c = self.pill_rect();
        let p = Pt { x: c.x + c.w / 2.0, y: c.y + c.h / 2.0 };
        self.on_lbutton_down(p, false);
        self.on_mouse_move(Pt { x: p.x + 5.0, y: p.y - 420.0 });
        self.on_mouse_move(Pt { x: p.x + 5.0, y: p.y - 421.0 });
        shot(self, "6-search-middle");
        self.cancel_drag();
    }

    /// Pictures of the lists that scroll, at rest and on the way: `list-<n>.bgra`.
    fn list_pictures(&mut self, dir: &std::path::Path, base: &Settings) {
        self.settings = base.clone();
        self.settings.search.field = false;
        (self.scale, self.size_dip, self.work) = (1.5, (1280.0, 720.0), Rect::new(0.0, 0.0, 1280.0, 720.0));
        self.wall = None;
        self.layout = MonitorLayout::default();
        self.items.clear();
        self.clip_for_test(9);
        let tasks = (0..9).map(|i| format!("{}\tTask number {i}", i % 4 / 3)).collect::<Vec<_>>().join("\n");
        for (i, (kind, size, x, y)) in [("clipboard", "m", 20.0, 20.0), ("todo", "m", 20.0, 204.0), ("clipboard", "s", 384.0, 20.0), ("todo", "s", 384.0, 204.0), ("clipboard", "l", 568.0, 20.0), ("todo", "l", 932.0, 20.0)].into_iter().enumerate() {
            let mut w = Widget { id: 960 + i as u32, kind: kind.into(), size: size.into(), ..Default::default() };
            w.opts.insert("bg".into(), "glass".into());
            w.opts.insert("items".into(), tasks.clone());
            let (ww, wh) = crate::widgets::dims(&w);
            w.rect = Rect::new(x, y, ww, wh);
            self.layout.widgets.push(w);
        }
        self.layout_gen += 1;
        self.at_rest();
        let ids: Vec<u32> = self.layout.widgets.iter().map(|w| w.id).collect();
        for n in 0..12 {
            // (Whole rows down, then to the very end, then a little on the way.)
            for id in &ids {
                self.widget_scroll_jump(*id, match n { 0..=5 => n as f32 * 34.0, 6 => 10_000.0, _ => (n - 6) as f32 * 9.0 });
            }
            for _ in 0..8 {
                self.prepare();
                let _ = deskboxes_render::List::new(&self.gpu.rdc.clone(), 1280.0, 720.0, |dc| self.paint(dc));
                let px = self.gpu.render_pixels(1920, 600, 1.5, (0.0, 0.0), |dc| {
                    deskboxes_render::fill_rect(dc, deskboxes_render::rect(0.0, 0.0, 1280.0, 720.0), deskboxes_render::rgba(58, 84, 112, 1.0))?;
                    self.paint(dc)
                });
                if let Ok(px) = px {
                    let mut out = 1920u32.to_le_bytes().to_vec();
                    out.extend(px);
                    let _ = std::fs::write(dir.join(format!("snap-list-{n:02}.bgra")), out);
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(60));
            }
        }
        self.clip_for_test(0);
    }

    /// One bit per category. In each pair, the second box and widget always stay visible.
    fn check_visibility(&mut self, mask: u64) -> Vec<(&'static str, String)> {
        let mut bad = vec![];
        self.layout = MonitorLayout::default();
        self.settings.show_icons = true;
        self.settings.search.field = true;
        self.settings.lock_all = false;
        self.layout.sidebar.on = true;
        self.layout.sidebar.pinned = true;
        self.layout.sidebar.left = false;
        self.set_tucked(false);
        for i in 0..2 {
            let x = 120.0 + 190.0 * i as f32;
            let mut w = Widget { id: 900 + i, size: "s".into(), kind: "clock".into(), ..Default::default() };
            let (ww, wh) = crate::widgets::dims(&w);
            w.rect = Rect::new(x, 90.0, ww, wh);
            self.layout.widgets.push(w);
            let id = layout::create_box(&mut self.layout, Rect::new(x, 290.0, 170.0, 120.0), "Test", self.settings.default_style.clone());
            if i == 1 {
                self.apply_setting(&json!({ "scope": "box", "box": id, "key": "stayVisible", "value": true }));
                self.apply_setting(&json!({ "scope": "widget", "box": 901, "key": "opt.stayVisible", "value": true }));
            }
        }
        let keys: Vec<_> = self.items.keys().cloned().collect();
        layout::reconcile(&mut self.layout, &keys, &self.grid);
        self.apply_setting(&json!({ "scope": "hide", "key": "doubleClick", "value": true }));
        for (i, key) in ["icons", "boxes", "widgets", "sidebar", "search"].iter().enumerate() {
            self.apply_setting(&json!({ "scope": "hide", "key": key, "value": mask & (1 << i) != 0 }));
        }
        // Settings and both menus agree before and after toggling an exception.
        let id = self.layout.boxes[1].id;
        let checked = |entries: &[Value], cmd: &str| entries.iter().find(|e| e["id"] == cmd).and_then(|e| e["checked"].as_bool());
        for selected in [true, false] {
            let b = &self.layout.boxes[1];
            if checked(&self.box_menu(b, None), "dbx.stayvisible") != self.settings.hide.boxes.then_some(selected) {
                bad.push(("box menu", format!("mask {mask} selected {selected}")));
            }
            if self.settings.hide.boxes {
                self.on_command("dbx.stayvisible", Some(MenuCtx { at: Pt::default(), hit: Hit::BoxBody { id }, new_rect: None }));
            }
            let cmd = "dbx.w.stayvisible:901";
            self.widget_menu(901, Pt::default());
            let entries = self.pages.menu_own.take().unwrap_or_default();
            self.menu_replay = None;
            if checked(&entries, cmd) != self.settings.hide.widgets.then_some(selected) {
                bad.push(("widget menu", format!("mask {mask} selected {selected}")));
            }
            if self.settings.hide.widgets {
                self.on_command(cmd, None);
            }
        }
        self.at_rest();
        for hiding in [true, false] {
            let p = Pt { x: 100.0, y: 420.0 };
            self.on_lbutton_down(p, false);
            self.on_lbutton_up(p);
            self.on_lbutton_down(p, true);
            self.on_lbutton_up(p);
            self.at_rest();
            let shown = |n: u64| !hiding || mask & n == 0;
            let mut check = |ok: bool, name: &'static str| if !ok { bad.push((name, format!("mask {mask} hiding {hiding}"))); };
            check(self.tucked.0 == (hiding && mask != 0), "state");
            check((self.tuck_alpha(None) == 1.0) == shown(1), "loose");
            check(self.visible_cells().iter().any(|a| a.2.is_none()) == shown(1), "selection");
            for i in 0..2 {
                let b = &self.layout.boxes[i];
                let w = &self.layout.widgets[i];
                check((self.tuck_alpha(Some(b)) == 1.0) == (i == 1 || shown(2)), "box drawn");
                let at = Pt { x: b.rect.x + 30.0, y: b.rect.y + 10.0 };
                check(self.box_at(at, 0.0, None).is_some() == (i == 1 || shown(2)), "box hit");
                check(self.drawn_widgets().any(|other| other.id == w.id) == (i == 1 || shown(4)), "widget updates");
                check((self.widget_tuck_alpha(w) == 1.0) == (i == 1 || shown(4)), "widget drawn");
                check(self.widget_at(Pt { x: w.rect.x + 40.0, y: w.rect.y + 40.0 }).is_some() == (i == 1 || shown(4)), "widget hit");
                check(self.widget_edge_at(Pt { x: w.rect.x, y: w.rect.y + 40.0 }).is_some() == (i == 1 || shown(4)), "widget resize");
            }
            check(self.side_shown() == shown(8), "sidebar");
            check(self.pill_shown() == shown(16), "search");
            let (width, height) = self.size_dip;
            check(deskboxes_render::List::new(&self.gpu.rdc.clone(), width, height, |dc| self.paint_frame(dc)).is_ok(), "frame");
        }
        bad
    }

    /// Combinations `from`..`to`: what is wrong, how often, and the first combination each shows in.
    pub fn check_combos(&mut self, dir: &std::path::Path) {
        let ask: Value = std::fs::read(dir.join("combos.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let (from, to) = (ask["from"].as_u64().unwrap_or(0), ask["to"].as_u64().unwrap_or(100));
        let until = Instant::now() + std::time::Duration::from_secs(ask["seconds"].as_u64().unwrap_or(50));
        let base = self.settings.clone();
        let mut found: BTreeMap<&'static str, (u64, u64, String)> = BTreeMap::new();
        let mut done = 0u64;
        // (What is done here reaches no file, no clipboard and no other program.)
        let act = ask["act"].as_bool().unwrap_or(false);
        let snap = ask["snap"].as_bool().unwrap_or(false);
        let hide = ask["hide"].as_bool().unwrap_or(false);
        let mut ids = BTreeSet::new();
        self.worker = worker::nowhere();
        if snap && from == 0 {
            self.snap_pictures(dir, &base);
            self.list_pictures(dir, &base);
        }
        let mut mem: Vec<u32> = vec![];
        for seed in from..to {
            if Instant::now() > until {
                break;
            }
            let mut said = BTreeSet::new();
            // (A crash is told with its combination; what comes after it is not looked at.)
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| if snap { let mut v = self.drag_across(seed, &base, &mut ids); v.extend(self.ways_back(seed, &base)); v } else if act { self.play(seed, &base, &mut ids) } else if hide { self.check_visibility(seed) } else { self.combo(seed, &base) }));
            let crashed = r.is_err();
            for (what, how) in r.unwrap_or_else(|_| vec![("IT CRASHED", "see the log".into())]) {
                let e = found.entry(what).or_insert((0, seed, how));
                if said.insert(what) {
                    e.0 += 1;
                }
            }
            // (No messages are handled meanwhile: the pictures the workers answer with would pile up.)
            drop(crate::events::take());
            if done % 64 == 0 {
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
        let _ = std::fs::write(dir.join("combos-found.json"), serde_json::to_vec_pretty(&json!({ "done": done, "parts": PARTS.load(std::sync::atomic::Ordering::Relaxed), "found": v, "mb": mem, "ids": ids })).unwrap_or_default());
        self.settings = base;
        if act || snap {
            // (What it asked Windows for later is not waited for.)
            std::process::exit(0);
        }
    }
}
