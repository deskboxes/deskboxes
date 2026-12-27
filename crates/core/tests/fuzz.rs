//! Fuzz targets for the model: files read back, and what is done with what they held
//! (`tools\fuzz.ps1`; a plain `cargo test` runs each one briefly).

use deskboxes_core::layout::{self, History};
use deskboxes_core::menulook::MenuLook;
use deskboxes_core::snapshot::{IconImage, Snapshot};
use deskboxes_core::*;
use deskboxes_fuzz::{Fuzz, Rnd};
use std::collections::{BTreeMap, HashSet};

fn item(i: usize) -> Item {
    let name = ["App.lnk", "Doc.docx", "Zażółć.png", "Folder", "Setup.exe", "steam.url", "IMG_0042.JPG"][i % 7];
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_string()).unwrap_or_default();
    let kind = [ItemKind::Shortcut, ItemKind::File, ItemKind::File, ItemKind::Folder, ItemKind::File, ItemKind::UrlFile, ItemKind::File][i % 7];
    Item {
        key: ItemKey(format!("f:{i}").into()),
        parsing_name: format!(r"C:\d\{i} {name}"),
        display_name: format!("{i} {name}"),
        kind,
        ext,
        size: i as u64 * 1_000_000,
        modified: 133_000_000_000_000_000 + i as u64,
        attrs: 0,
        source: Source::User,
        icon: i as u32,
        link: if kind == ItemKind::UrlFile { "steam://rungameid/730".into() } else { String::new() },
    }
}

fn screen(id: &str, w: f32, h: f32, n: u32) -> screens::Present {
    let work = Rect::new(0.0, 0.0, w, h - 48.0);
    let grid = Grid::new(work, 76.0, 100.0);
    screens::Present { id: id.into(), info: ScreenInfo { w, h, work, cols: grid.cols, rows: grid.rows, name: "DELL".into(), n }, grid }
}

/// A layout with some of everything, as saved.
fn some_layout(two_screens: bool) -> Vec<u8> {
    let g = screen("A", 1920.0, 1080.0, 1).grid;
    let keys: Vec<ItemKey> = (0..20).map(|i| item(i).key).collect();
    let mut l = MonitorLayout::default();
    layout::reconcile(&mut l, &keys, &g);
    let a = layout::create_box(&mut l, Rect::new(300.0, 100.0, 320.0, 240.0), "Apps", BoxStyle::default());
    let b = layout::create_box(&mut l, Rect::new(700.0, 0.0, 320.0, 240.0), "Docs", BoxStyle { color: Some(Rgba { r: 1, g: 2, b: 3, a: 4 }), ..Default::default() });
    let f = layout::create_folder_box(&mut l, Rect::new(300.0, 500.0, 320.0, 240.0), "Folder", BoxStyle::default(), r"C:\Docs");
    layout::add_tab(&mut l, f, "Sub", BoxStyle::default());
    layout::move_to_box(&mut l, &keys[..4], a, None);
    layout::move_to_box(&mut l, &keys[4..7], b, None);
    layout::combine(&mut l, b, a);
    layout::settle(&mut l, &g);
    let tab = l.boxes.iter().find(|b| b.id == a).unwrap().tabs[0].id;
    rules::new_rule(&mut l, "type", "programs", tab);
    rules::new_rule(&mut l, "name", "", tab);
    l.new_items_to = Some(tab);
    l.widgets.push(Widget { id: 90, kind: "clock".into(), rect: Rect::new(1200.0, 100.0, 160.0, 160.0), size: "s".into(), opts: BTreeMap::from([("tz".into(), "Europe/Warsaw".into())]), locked: false });
    l.sidebar = Sidebar { on: true, pinned: true, widgets: vec![Widget { id: 91, kind: "notes".into(), ..Default::default() }], look: BTreeMap::from([("opacity".into(), "0.5".into())]), ..Default::default() };
    l.folder_orders.insert(r"c:\docs".into(), keys[..2].to_vec());
    let p = pages::new_page(&mut l, "Second", None);
    pages::move_items_to_page(&mut l, &keys[10..12], p, &g);
    let mut there = vec![screen("A", 1920.0, 1080.0, 1)];
    if two_screens {
        there.push(screen("B", 1280.0, 720.0, 2));
    }
    screens::arrange(&mut l, &there);
    persist::layout_bytes("desktop", &l)
}

/// Whatever a layout file holds, Deskboxes starts on it, every icon there is has one place, and
/// what is saved then is read back as it was.
#[test]
fn fuzz_layout_file() {
    let old = r#"{"schema":1,"topology":"t","monitor":{"boxes":[{"id":5,"rect":{"x":1,"y":2,"w":300,"h":200},"style":{},"tabs":[],"active_tab":0,"widget":{"kind":"weather","opts":{"lat":"50"}}}],"loose":{}}}"#;
    Fuzz::json("layout_file").seed(some_layout(false)).seed(some_layout(true)).seed(old).words(&["widget", "monitor", "f:3", "f:12", "A", "B", "covers", "parked", "NaN"]).run(|b| {
        let Ok(mut l) = persist::read_layout(b) else { return };
        let mut r = Rnd::new(b.iter().fold(7, |h, b| h * 31 % 1_000_003 + *b as u64));
        let mut there = vec![screen("A", 1920.0, 1080.0, 1)];
        if r.n(2) == 0 {
            there.push(screen("B", 1280.0, 720.0, 2));
        }
        let g = there[0].grid;
        l.roll = RollCtx { edges: r.n(2) == 0, work: there[0].info.work, header: 30.0, title: (12.0, false), keep_out: Rect::default() };
        // As a start does it (`App::arrange_screens`, `reconcile_pages`).
        screens::activate(&mut l, "A");
        screens::arrange(&mut l, &there);
        let items: Vec<Item> = (0..24).map(item).collect();
        let present: Vec<ItemKey> = items.iter().map(|i| i.key.clone()).collect();
        let settle = |l: &mut MonitorLayout| {
            let grids: BTreeMap<u32, Grid> = l.pages.iter().filter_map(|p| Some((p.id, there.iter().find(|s| s.id == p.screen)?.grid))).collect();
            layout::reconcile_with_grids(l, &present, |p| grids.get(&p).copied().unwrap_or(g));
            layout::evict_from_boxes(l, &g);
        };
        settle(&mut l);
        placed(&l, &present, &g, "at the start");
        saved(&l);

        let mut h = History::default();
        for _ in 0..8 {
            let before = l.clone();
            let keys: Vec<ItemKey> = (0..1 + r.n(5)).map(|_| r.n(present.len())).collect::<std::collections::BTreeSet<_>>().into_iter().map(|i| present[i].clone()).collect();
            let boxes: Vec<(u32, usize)> = l.boxes.iter().map(|b| (b.id, b.tabs.len())).collect();
            let (bx, tabs) = if boxes.is_empty() { (0, 0) } else { *r.one(&boxes) };
            let to = if boxes.is_empty() { 0 } else { r.one(&boxes).0 };
            let (tab, at) = (r.n(tabs + 1), r.n(5));
            let page = *r.one(&pages::ids(&l));
            let rect = Rect::new(r.n(1800) as f32, r.n(900) as f32, 160.0, 120.0);
            let cell = Cell { col: r.n(30) as i32, row: r.n(12) as i32 };
            let op = r.n(24);
            match op {
                0 => drop(layout::create_box(&mut l, rect, "New", BoxStyle::default())),
                1 => drop(layout::delete_box(&mut l, bx, &g)),
                2 => drop(layout::move_to_box(&mut l, &keys, bx, Some(at))),
                3 => layout::move_to_grid(&mut l, &keys, cell, &g),
                4 => layout::insert_in_grid(&mut l, &keys, cell, &g),
                5 => layout::insert_along(&mut l, &keys, cell, (1, 0), &g),
                6 => drop(layout::add_tab(&mut l, bx, "Tab", BoxStyle::default())),
                7 => drop(layout::remove_tab(&mut l, bx, tab, &g)),
                8 => drop(layout::move_tab(&mut l, bx, tab, at)),
                9 => drop(layout::move_tab_to_box(&mut l, bx, tab, to)),
                10 => drop(layout::split_tab(&mut l, bx, tab, rect)),
                11 => drop(layout::combine(&mut l, bx, to)),
                12 => drop(pages::new_page(&mut l, "", Some(at))),
                13 => drop(pages::switch_to(&mut l, page)),
                14 => drop(pages::delete(&mut l, page, &g)),
                15 => drop(pages::move_items_to_page(&mut l, &keys, page, &g)),
                16 => drop(pages::move_box_to_page(&mut l, bx, page, &g)),
                17 => drop(pages::merge_all(&mut l, &g)),
                18 => drop(rules::apply(&mut l, &items.iter().collect::<Vec<_>>(), true, rules::now_filetime())),
                19 => drop(layout::arrange_loose(&mut l, &g, &present)),
                20 => drop(layout::make_room(&mut l, Rect::new(1700.0, 0.0, 220.0, 1032.0), there[0].info.work, &g)),
                21 => drop(layout::open_in_new_tab(&mut l, bx, r"C:\Docs\Sub", BoxStyle::default())),
                22 => drop(pages::move_page(&mut l, page, at)),
                _ => {
                    let b = pages::clear_spot(&l, rect, &there[0].info.work);
                    assert!(!b.x.is_nan() && !b.y.is_nan());
                }
            }
            settle(&mut l);
            placed(&l, &present, &g, &format!("after {op}"));
            h.record(before, &l);
            if r.n(4) == 0 {
                h.undo(&mut l);
                settle(&mut l);
                placed(&l, &present, &g, &format!("after {op}, undone"));
            }
        }
        saved(&l);
    });
}

/// Every icon is somewhere, once, and in reach.
fn placed(l: &MonitorLayout, present: &[ItemKey], g: &Grid, when: &str) {
    let mut seen = HashSet::new();
    let mut note = |k: &ItemKey| assert!(seen.insert(k.clone()), "{when}: an icon is in two places");
    l.loose.keys().for_each(&mut note);
    l.parked.values().flat_map(|p| p.loose.keys()).for_each(&mut note);
    pages::all_boxes(l).filter(|(_, b)| !b.is_folder()).flat_map(|(_, b)| &b.tabs).flat_map(|t| &t.items).for_each(&mut note);
    assert!(present.iter().all(|k| seen.contains(k)), "{when}: an icon is nowhere");
    assert!(l.loose.values().all(|c| (0..g.cols).contains(&c.col) && (0..g.rows).contains(&c.row)), "{when}: an icon off the screen");
    let ids = pages::ids(l);
    assert!(ids.contains(&l.page), "{when}: the page shown is not one of the pages");
    assert!(ids.iter().all(|p| *p == l.page || l.parked.contains_key(p)), "{when}: a page that cannot be shown");
}

fn saved(l: &MonitorLayout) {
    let back = persist::read_layout(&persist::layout_bytes("desktop", l)).expect("what was saved can be read");
    assert!(back == *l, "saved and read back, it is another layout");
}

/// Whatever a settings file holds, it is read or left aside, and what is saved is read back.
#[test]
fn fuzz_settings_file() {
    let full = serde_json::to_vec(&Settings {
        calendar: CalendarSettings { holidays: "PL".into(), events: vec![CalEvent { date: "2026-12-24".into(), time: "18:00".into(), title: "Wigilia".into(), yearly: true, repeat: String::new() }] },
        window: WindowLook { palette: "ctp-auto".into(), colors: BTreeMap::from([("bg".into(), "#112233".into())]), ..Default::default() },
        ..Default::default()
    })
    .unwrap();
    Fuzz::json("settings_file").seed(full).seed("{}").words(menulook::COLOR_PRESETS).words(&["menus", "#112233", "#12345", "#ąąą", "ctp-auto", "mocha"]).run(|b| {
        let Some((s, _)) = tidy::settings(b) else { return };
        for dark in [false, true] {
            look(&s.menu, dark);
            if let Some(l) = s.window.palette_look(&s.menu) {
                look(&l, dark);
            }
            s.window.outline_rgb(s.menu.window_roles(dark).as_ref());
        }
        s.select.preset();
        s.select.animates();
        let bytes = serde_json::to_vec_pretty(&s).unwrap();
        assert!((9.0..=24.0).contains(&s.look.title_size), "Windows makes no such text");
        let (back, whole) = tidy::settings(&bytes).expect("what was saved can be read");
        assert!(whole && back == s, "saved and read back, they are other settings");
    });
}

fn look(m: &MenuLook, dark: bool) {
    m.resolve(dark);
    m.design();
    m.wire(dark);
    m.window_colors(dark);
    m.settings_json(dark);
}

/// A change from Settings (`key`, a value): taken or not, the settings can still be saved.
#[test]
fn fuzz_look_changes() {
    let seed = r##"[["palette","ctp-auto"],["radius",12],["bg","#112233"],["theme","dark"],["outline",2],["accent","blue"],["design","win11"],["size",13]]"##;
    Fuzz::json("look_changes").seed(seed).words(menulook::COLOR_PRESETS).words(WINDOW_ROLES).words(&["outline", "outlineColor", "backdrop", "darkFlavor", "paletteAccent", "font", "opacity", "gap", "NaN", "inf"]).run(|b| {
        let Ok(v) = serde_json::from_slice::<Vec<(String, serde_json::Value)>>(b) else { return };
        let (mut m, mut w) = (MenuLook::default(), WindowLook::default());
        for (k, v) in v.iter().take(50) {
            m.apply(k, v);
            w.apply(k, v);
            look(&m, true);
        }
        let back = |v: serde_json::Result<String>| v.unwrap();
        assert!(serde_json::from_str::<MenuLook>(&back(serde_json::to_string(&m))).expect("read back") == m);
        assert!(serde_json::from_str::<WindowLook>(&back(serde_json::to_string(&w))).expect("read back") == w);
    });
}

#[test]
fn fuzz_snapshot_file() {
    let s = Snapshot { source_id: "d".into(), dpi: 96, icon_px: 48, cell_w: 76, cell_h: 100, items: (0..3).map(item).collect(), icons: vec![IconImage { w: 2, h: 2, bgra: vec![9; 16] }] };
    Fuzz::bytes("snapshot_file").seed(s.encode()).run(|b| {
        if let Some(s) = Snapshot::decode(b) {
            assert!(s.icons.iter().all(|i| i.bgra.len() == i.w as usize * i.h as usize * 4));
            assert!(Snapshot::decode(&s.encode()).as_ref() == Some(&s), "written and read back, it is another one");
        }
    });
}

/// Search: what was typed, a line break, a name. The letters marked are whole letters of the name.
#[test]
fn fuzz_search() {
    Fuzz::bytes("search").seed("chorme pdf:\nGoogle Chrome.lnk").seed("vs\nVisual Studio 2022").seed("zolc\nŻółć ŻÓŁĆ.PDF").words(&["pdf:", ".", "İstanbul", "straße"]).max_len(300).run(|b| {
        let text = String::from_utf8_lossy(b);
        let (typed, name) = text.split_once('\n').unwrap_or((&text, "a.b"));
        let q = find::Query::parse(typed);
        let f = find::Folded::new(name);
        let mut scratch = find::Scratch::default();
        let score = q.score_folded(&f, &mut scratch);
        assert_eq!(score, q.score(name), "the scratch rows changed the score");
        let units: Vec<u16> = name.encode_utf16().collect();
        let mut end = 0;
        for r in f.highlights(name, &q, &mut scratch) {
            assert!(r.start < r.end && r.end as usize <= units.len() && (r.start >= end || end == 0), "{r:?}");
            assert!(String::from_utf16(&units[r.start as usize..r.end as usize]).is_ok(), "half a letter marked");
            end = r.end;
        }
        if !name.trim().is_empty() && !name.contains(':') {
            assert!(find::Query::parse(name).score(name).is_some(), "a name does not find itself");
        }
    });
}

/// A new name typed (first line) for a file (second line: its path, third: its name as shown).
#[test]
fn fuzz_rename() {
    Fuzz::bytes("rename").seed("b.txt\nC:\\D\\a.txt\na.txt").seed("Play\nC:\\D\\Game.lnk\nGame").words(&[".lnk", ". .", "::{645FF040}"]).max_len(300).run(|b| {
        let text = String::from_utf8_lossy(b);
        let mut l = text.splitn(3, '\n');
        let (typed, path, shown) = (l.next().unwrap_or(""), l.next().unwrap_or(r"C:\a.txt"), l.next().unwrap_or("a.txt"));
        let it = Item { parsing_name: path.into(), display_name: shown.into(), kind: ItemKind::File, ..item(1) };
        it.hidden_ext();
        if let Some(n) = it.renamed_to(typed) {
            assert!(!n.chars().any(char::is_control) || it.hidden_ext().is_some_and(|e| e.chars().any(char::is_control)), "{n:?}");
            assert!(!n.trim_matches(['.', ' ']).is_empty());
            it.another_type(&n);
        }
    });
}

/// Dates and events typed, and the calendar's arithmetic on them.
#[test]
fn fuzz_dates() {
    Fuzz::bytes("dates").seed("2026-12-24").seed("18:30 Dinner").seed("9 Dentist").max_len(60).run(|b| {
        let s = String::from_utf8_lossy(b);
        let (time, _) = cal::parse_event(&s);
        assert!(time.is_empty() || time.len() == 5);
        persist::backup_day(&s);
        if let Some((y, m, d)) = cal::parse_date(&s) {
            let z = cal::days(y, m, d);
            assert_eq!(cal::date(z), (y, m, d));
            assert!((1..=53).contains(&cal::iso_week(z)));
            // (The years the calendar can be turned to.)
            if (1600..=9999).contains(&y) {
                cal::grid_start(y, m, true);
                cal::add_months(y, m, 1);
                cal::holidays("PL", y, true);
                cal::holidays("US", y, false);
                assert_eq!(cal::parse_date(&cal::fmt_date(y, m, d)), Some((y, m, d)));
            }
        }
    });
}

/// Sorting rules, whatever is typed into them.
#[test]
fn fuzz_sorting_rules() {
    let seed = r#"[{"kind":"name","op":"contains","value":"doc","target":1},{"kind":"ext","value":"*.pdf; .docx, LNK"},{"kind":"age","op":"older","value":"7,5"},{"kind":"size","op":"larger","value":"100"},{"kind":"link","op":"starts","value":"steam://"},{"kind":"type","op":"games"}]"#;
    Fuzz::json("sorting_rules").seed(seed).words(&["name", "ext", "age", "size", "link", "type", "is", "ends", "smaller", "newer"]).run(|b| {
        let Ok(rules) = serde_json::from_slice::<Vec<Rule>>(b) else { return };
        for i in 0..7 {
            let it = item(i);
            for r in rules.iter().take(50) {
                rules::matches(r, &it, rules::now_filetime());
            }
            rules::steam_app_id(&rules.first().map(|r| r.value.clone()).unwrap_or_default());
        }
    });
}

/// A task as typed, with when it is due at its end: it keeps a text, and comes back from the list as it was.
#[test]
fn fuzz_typed_task() {
    use deskboxes_core::tasks::{self, Task};
    let seeds = ["call mom tomorrow at 9", "rent every month on 24.12", "zadzwoń w piątek o 17:30", "za 2 godziny", "pay in 5 days, 9am", "milk 2.5"];
    let words = ["every ", "co ", "at ", "o ", "in ", "za ", "tomorrow", "jutro", "31.02", "24:00", "12pm", "99999999999999999999", " workday", "minutes", "ß", "İ"];
    seeds.into_iter().fold(Fuzz::bytes("typed_task"), |f, s| f.seed(s)).words(&words).max_len(120).run(|b| {
        let s = String::from_utf8_lossy(b);
        let now = 29_800_000 + b.len() as i64 * 977;
        let (text, when) = tasks::split_when(&s, now);
        assert_eq!(text.is_empty(), s.split_whitespace().next().is_none() && when.is_none(), "{s:?} left {text:?}");
        let Some((due, repeat)) = when else { return };
        let t = Task { due: Some(due), repeat, ..Task::new(text) };
        let mut again = tasks::read(&tasks::write(std::slice::from_ref(&t)));
        assert_eq!(again.len(), 1, "{s:?}");
        let mut again = again.remove(0);
        assert_eq!((again.due, again.repeat), (t.due, t.repeat), "{s:?}");
        if again.check(now) {
            assert!(again.due.is_some_and(|d| d.at() > now), "{s:?}: {again:?}");
        }
    });
}
