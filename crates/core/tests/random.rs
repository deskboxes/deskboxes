//! Random changes to a layout, as a hand at the mouse makes them, one after the other: whatever
//! was done, every icon is in one place, and undo goes back to what there was.

use deskboxes_core::layout::{self, History, Step};
use deskboxes_core::*;
use std::collections::{BTreeSet, HashMap, HashSet};

struct Rnd(u64);

impl Rnd {
    fn n(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }
    fn one<T: Clone>(&mut self, v: &[T]) -> Option<T> {
        (!v.is_empty()).then(|| v[self.n(v.len())].clone())
    }
}

fn item(i: usize) -> Item {
    let (name, kind) = match i % 6 {
        0 => (format!("App {i}.lnk"), ItemKind::Shortcut),
        1 => (format!("Doc {i}.docx"), ItemKind::File),
        2 => (format!("Photo {i}.png"), ItemKind::File),
        3 => (format!("Folder {i}"), ItemKind::Folder),
        4 => (format!("Setup {i}.exe"), ItemKind::File),
        _ => (format!("Song {i}.mp3"), ItemKind::File),
    };
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_string()).unwrap_or_default();
    Item { key: ItemKey(format!("f:{i}").into()), parsing_name: format!(r"C:\d\{name}"), display_name: name, kind, ext, size: 0, modified: 1, attrs: 0, source: Source::User, icon: 0, link: String::new() }
}

/// What must hold after any change.
fn check(l: &MonitorLayout, present: &BTreeSet<ItemKey>, g: &Grid, after: &str) {
    let mut seen: HashMap<ItemKey, String> = HashMap::new();
    let mut note = |k: &ItemKey, at: String| {
        if let Some(was) = seen.insert(k.clone(), at.clone()) {
            panic!("after {after}: {k:?} is at {was} and at {at}");
        }
    };
    let (mut boxes, mut tabs, mut shared) = (HashSet::new(), HashSet::new(), vec![]);
    let mut page = |id: u32, bs: &[BoxModel], loose: &std::collections::BTreeMap<ItemKey, Cell>| {
        let mut cells = HashMap::new();
        for (k, c) in loose {
            note(k, format!("page {id} {c:?}"));
            assert!((0..g.cols).contains(&c.col) && (0..g.rows).contains(&c.row), "after {after}: {k:?} off the grid at {c:?}");
            *cells.entry(*c).or_insert(0) += 1;
        }
        if let Some((c, _)) = cells.iter().find(|(_, n)| **n > 1) {
            shared.push((id, *c));
        }
        for b in bs {
            assert!(boxes.insert(b.id), "after {after}: box {} twice", b.id);
            assert!(!b.tabs.is_empty() && b.active_tab < b.tabs.len(), "after {after}: box {} shows tab {} of {}", b.id, b.active_tab, b.tabs.len());
            for t in &b.tabs {
                assert!(tabs.insert(t.id), "after {after}: tab {} twice", t.id);
                if !b.is_folder() {
                    t.items.iter().for_each(|k| note(k, format!("page {id} box {} tab {}", b.id, t.id)));
                }
            }
        }
    };
    page(l.page, &l.boxes, &l.loose);
    for (id, p) in &l.parked {
        page(*id, &p.boxes, &p.loose);
    }
    // Two in one cell only while the page is full. (The others are seen to when they are shown.)
    for (id, c) in shared.into_iter().filter(|(id, _)| *id == l.page) {
        let free = layout::nearest_free(l, g, c, &l.loose.values().copied().collect());
        assert_eq!(free, None, "after {after}: two icons at {c:?} of page {id}, with room left");
    }
    let placed: BTreeSet<ItemKey> = seen.keys().cloned().collect();
    assert_eq!(&placed, present, "after {after}: icons lost or left over");
    let ids = pages::ids(l);
    assert!(ids.contains(&l.page) && ids.iter().collect::<HashSet<_>>().len() == ids.len(), "after {after}: pages {ids:?}, shown {}", l.page);
    let json = serde_json::to_string(l).unwrap();
    assert!(serde_json::from_str::<MonitorLayout>(&json).unwrap() == *l, "after {after}: not the same once saved and read");
}

fn run(seed: u64, steps: usize) {
    let mut r = Rnd(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let g = Grid::new(Rect::new(0.0, 0.0, 1200.0, 800.0), 75.0, 100.0);
    let mut items: Vec<Item> = (0..12 + r.n(60)).map(item).collect();
    let mut next = 1000;
    let (mut l, mut h) = (MonitorLayout::default(), History::default());
    let present = |items: &[Item]| -> Vec<ItemKey> { items.iter().map(|i| i.key.clone()).collect() };
    layout::reconcile(&mut l, &present(&items), &g);
    let mut did: Vec<String> = vec![];
    for _ in 0..steps {
        let before = l.clone();
        let keys: Vec<ItemKey> = { let p = present(&items); (0..1 + r.n(6)).filter_map(|_| r.one(&p)).collect::<BTreeSet<_>>().into_iter().collect() };
        let here: Vec<ItemKey> = keys.iter().filter(|k| pages::page_of_item(&l, k) == Some(l.page)).cloned().collect();
        let boxes: Vec<u32> = l.boxes.iter().map(|b| b.id).collect();
        let (b, b2) = (r.one(&boxes), r.one(&boxes));
        let tabs = b.and_then(|b| l.boxes.iter().find(|x| x.id == b)).map_or(0, |b| b.tabs.len());
        let rect = Rect::new(r.n(1000) as f32, r.n(600) as f32, 160.0 + r.n(400) as f32, 120.0 + r.n(300) as f32);
        let cell = Cell { col: r.n(16) as i32, row: r.n(8) as i32 };
        let all = pages::ids(&l);
        let (tab, at) = (r.n(tabs), r.n(5));
        let mut undoable = true;
        let op = r.n(30);
        let what = match (op, b) {
            (0 | 1, _) if boxes.len() < 7 => { layout::create_box(&mut l, rect, "New", BoxStyle::default()); "a new box".into() }
            (2, _) if boxes.len() < 7 => { layout::create_folder_box(&mut l, rect, "Folder", BoxStyle::default(), r"C:\Docs"); "a folder box".into() }
            (3, Some(b)) => { layout::delete_box(&mut l, b, &g); format!("box {b} deleted") }
            (4..=7, Some(b)) => { layout::move_to_box(&mut l, &here, b, r.n(2).eq(&0).then_some(at)); format!("{} into box {b}", here.len()) }
            (8, Some(b)) => { layout::move_to_tab(&mut l, &here, b, tab, None); format!("{} into tab {tab} of box {b}", here.len()) }
            (9 | 10, _) => { layout::move_to_grid(&mut l, &here, cell, &g); format!("{} to {cell:?}", here.len()) }
            (11, _) => { layout::insert_in_grid(&mut l, &here, cell, &g); format!("{} in at {cell:?}", here.len()) }
            (12, _) => { layout::insert_along(&mut l, &here, cell, [(1, 0), (-1, 0), (0, 1), (0, -1)][r.n(4)], &g); format!("{} along at {cell:?}", here.len()) }
            (13, Some(b)) => { layout::add_tab(&mut l, b, "Tab", BoxStyle::default()); format!("a tab for box {b}") }
            (14, Some(b)) => { layout::remove_tab(&mut l, b, tab, &g); format!("tab {tab} of box {b} removed") }
            (15, Some(b)) => { layout::move_tab(&mut l, b, tab, at); format!("tab {tab} of box {b} to {at}") }
            (16, Some(b)) => { layout::move_tab_to_box(&mut l, b, tab, b2.unwrap()); format!("tab {tab} of box {b} to box {b2:?}") }
            (17, Some(b)) => { layout::split_tab(&mut l, b, tab, rect); format!("tab {tab} of box {b} out") }
            (18, Some(b)) => { layout::combine(&mut l, b, b2.unwrap()); format!("box {b} onto {b2:?}") }
            (19, Some(b)) => { layout::set_box_rect(&mut l, b, rect); format!("box {b} moved") }
            (20, _) => { pages::new_page(&mut l, "", r.n(2).eq(&0).then_some(at)); "a new page".into() }
            (21 | 22, _) => { undoable = false; let to = r.one(&all).unwrap(); pages::switch_to(&mut l, to); format!("page {to}") }
            (23, _) => { let p = r.one(&all).unwrap(); pages::delete(&mut l, p, &g); format!("page {p} deleted") }
            (24, _) => { let p = r.one(&all).unwrap(); pages::move_items_to_page(&mut l, &here, p, &g); format!("{} to page {p}", here.len()) }
            (25, Some(b)) => { let p = r.one(&all).unwrap(); pages::move_box_to_page(&mut l, b, p, &g); format!("box {b} to page {p}") }
            (26, Some(b)) => {
                if let Some(t) = l.boxes.iter().find(|x| x.id == b && !x.is_folder()).map(|x| x.tabs[tab].id) {
                    rules::new_rule(&mut l, "type", ["programs", "documents", "images", "folders", "music"][r.n(5)], t);
                    l.keep_sorted = r.n(4) == 0;
                }
                let its: Vec<&Item> = items.iter().collect();
                rules::apply(&mut l, &its, false, 0);
                "a rule".into()
            }
            // Files come and go.
            (27, _) => { undoable = false; for _ in 0..1 + r.n(4) { next += 1; items.push(item(next)); } "new files".into() }
            (28, _) => { undoable = false; for _ in 0..1 + r.n(4) { if items.len() > 3 { let i = r.n(items.len()); items.remove(i); } } "files gone".into() }
            (29, _) if r.n(3) == 0 => { pages::merge_all(&mut l, &g); "all onto one page".into() }
            _ => continue,
        };
        did.push(what);
        let after = format!("seed {seed}, {:?}", &did[did.len().saturating_sub(4)..]);
        if l.keep_sorted {
            let its: Vec<&Item> = items.iter().collect();
            rules::apply(&mut l, &its, false, 0);
        }
        layout::reconcile(&mut l, &present(&items), &g);
        layout::evict_from_boxes(&mut l, &g);
        let now: BTreeSet<ItemKey> = present(&items).into_iter().collect();
        check(&l, &now, &g, &after);
        // Settled: nothing more moves by itself.
        let mut again = l.clone();
        layout::evict_from_boxes(&mut again, &g);
        assert!(again == l, "after {after}: icons move on their own");
        if undoable && l != before {
            let changed = l.clone();
            h.record_owned(before.clone());
            if r.n(3) == 0 {
                assert!(matches!(h.undo(&mut l), Some(Step::Layout)) && l == before, "after {after}: undo");
                assert!(matches!(h.redo(&mut l), Some(Step::Layout)) && l == changed, "after {after}: redo");
            }
        }
        // A few undone, as the app does it (files may have come or gone since).
        if r.n(25) == 0 {
            for _ in 0..1 + r.n(6) {
                if h.undo(&mut l).is_none() {
                    break;
                }
                layout::reconcile(&mut l, &present(&items), &g);
                layout::evict_from_boxes(&mut l, &g);
                check(&l, &now, &g, &format!("{after}, undone"));
            }
        }
    }
}

#[test]
fn whatever_is_done_every_icon_is_in_one_place() {
    let steps = if cfg!(debug_assertions) { 250 } else { 2000 };
    let seeds: u64 = std::env::var("RANDOM_SEEDS").ok().and_then(|s| s.parse().ok()).unwrap_or(48);
    let next = std::sync::atomic::AtomicU64::new(0);
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if i >= seeds {
                    break;
                }
                run(i, steps);
            });
        }
    });
}
