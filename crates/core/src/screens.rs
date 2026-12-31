//! Several screens (monitors). Each screen has pages of its own (`PageMeta::screen`); a screen
//! shows one of them at a time. The page shown on the screen in use is the layout's own
//! `boxes` / `loose` / `homes`, as for a single screen; what the other screens show waits in
//! `parked` with the other pages, and `shown` says which page each of them shows. So every
//! layout operation (and everything that already looks at every page: rules, search, undo, new
//! icons) works unchanged; using another screen is a page switch (`activate`).
//!
//! A screen that is gone (unplugged) has its pages shown on the main screen meanwhile, refitted
//! to its size, and marked with where they belong (`PageMeta::home`); they go back, refitted
//! again, when it returns (`arrange`).
//!
//! A layout that was only ever shown on one screen has no screen ids at all ("" everywhere),
//! and stays that way until a second screen is seen.

use crate::geom::{Cell, Grid, Rect};
use crate::layout;
use crate::model::*;
use crate::pages;
use std::collections::{BTreeMap, HashSet};

/// The screen page `page` is on ("" = the only screen, or an unknown page).
pub fn screen_of(l: &MonitorLayout, page: u32) -> &str {
    l.pages.iter().find(|p| p.id == page).map(|p| p.screen.as_str()).unwrap_or("")
}

/// The screen in use: the one the page shown is on.
pub fn current(l: &MonitorLayout) -> &str {
    screen_of(l, l.page)
}

/// The pages of screen `screen`, in order.
pub fn pages_of(l: &MonitorLayout, screen: &str) -> Vec<u32> {
    if l.pages.is_empty() {
        return vec![l.page];
    }
    l.pages.iter().filter(|p| p.screen == screen).map(|p| p.id).collect()
}

/// The page screen `screen` shows now.
pub fn shown_on(l: &MonitorLayout, screen: &str) -> Option<u32> {
    if current(l) == screen {
        return Some(l.page);
    }
    l.shown.get(screen).copied().or_else(|| pages_of(l, screen).first().copied())
}

/// Use screen `screen`: the page it shows becomes the layout's own, the page shown so far is
/// noted as what its screen shows. False if the screen has no page.
pub fn activate(l: &mut MonitorLayout, screen: &str) -> bool {
    let cur = current(l).to_string();
    if cur == screen {
        return true;
    }
    let Some(to) = shown_on(l, screen).filter(|p| screen_of(l, *p) == screen) else { return false };
    let was = l.page;
    if !pages::switch_to(l, to) {
        return false;
    }
    l.shown.remove(screen);
    l.shown.insert(cur, was);
    true
}

/// The page shown was switched to a page of another screen (`was_screen` showed `was_page`
/// until then): note that, so each screen still knows its page.
pub fn note_switch(l: &mut MonitorLayout, was_screen: &str, was_page: u32) {
    let now = current(l).to_string();
    if now == was_screen {
        return;
    }
    l.shown.remove(&now);
    if screen_of(l, was_page) == was_screen && was_page != l.page {
        l.shown.insert(was_screen.to_string(), was_page);
    }
}

/// Take icons off every page not shown (they are being moved onto the page shown, from another
/// screen's).
pub fn pull_from_parked(l: &mut MonitorLayout, keys: &[ItemKey]) {
    let set: HashSet<&ItemKey> = keys.iter().collect();
    for c in l.parked.values_mut() {
        if !c.holds_any(&set) {
            continue;
        }
        let c = std::sync::Arc::make_mut(c);
        c.loose.retain(|k, _| !set.contains(k));
        c.homes.retain(|k, _| !set.contains(k));
        for b in c.boxes.iter_mut().filter(|b| !b.is_folder()) {
            for t in &mut b.tabs {
                t.items.retain(|k| !set.contains(k));
            }
        }
    }
}

/// A screen there now: its id, how it is, and its icon grid.
pub struct Present {
    pub id: String,
    pub info: ScreenInfo,
    pub grid: Grid,
}

/// What `arrange` moved: pages of screens that are gone, now on the main screen, and pages that
/// went back to their returned screen (screen id, page ids).
#[derive(Debug, Default, PartialEq)]
pub struct Arranged {
    pub gone: Vec<(String, Vec<u32>)>,
    pub back: Vec<(String, Vec<u32>)>,
}

/// Fit the layout to the screens there now (`present`, the main screen first): pages of a gone
/// screen go to the main screen (refitted), pages whose screen returned go back to it, a screen
/// seen for the first time gets an empty page, and every screen shows one of its pages.
pub fn arrange(l: &mut MonitorLayout, present: &[Present]) -> Arranged {
    let mut out = Arranged::default();
    let Some(main) = present.first() else { return out };
    let here: HashSet<&str> = present.iter().map(|p| p.id.as_str()).collect();
    let info = |l: &MonitorLayout, s: &str| -> ScreenInfo {
        present.iter().find(|p| p.id == s).map(|p| p.info.clone()).or_else(|| l.screens.get(s).cloned()).unwrap_or_else(|| main.info.clone())
    };
    let untagged = l.pages.iter().all(|p| p.screen.is_empty() && p.home.is_empty());
    if untagged && present.len() == 1 {
        // One screen, never more: no ids (as before), and this screen owns the pages. A new
        // size (another resolution or scale, another monitor): every page refitted.
        if let Some(old) = l.screens.values().next().cloned().filter(|o| !same_size(o, &main.info)) {
            let same_monitor = l.screens.contains_key(&main.id);
            for id in pages::ids(l) {
                refit_page(l, id, &old, &main.info, &main.grid, same_monitor);
            }
        }
        l.screens.clear();
        l.screens.insert(main.id.clone(), main.info.clone());
        l.shown.clear();
        return out;
    }
    // Pages without a screen belong to the one screen they were shown on (the main one if that
    // is not known).
    let owner = if l.screens.len() == 1 { l.screens.keys().next().cloned().unwrap_or_default() } else { main.id.clone() };
    if l.pages.is_empty() {
        l.pages.push(PageMeta { id: l.page, ..Default::default() });
    }
    for p in l.pages.iter_mut().filter(|p| p.screen.is_empty()) {
        p.screen = owner.clone();
    }
    // A screen there now at another size than last time: its pages refitted.
    for p in present {
        if let Some(old) = l.screens.get(&p.id).cloned().filter(|o| !same_size(o, &p.info)) {
            let ids: Vec<u32> = l.pages.iter().filter(|x| x.screen == p.id).map(|x| x.id).collect();
            for id in ids {
                refit_page(l, id, &old, &p.info, &p.grid, true);
            }
        }
    }
    // Back to a returned screen.
    let mut back: BTreeMap<String, Vec<(u32, ScreenInfo)>> = BTreeMap::new();
    for p in l.pages.iter().filter(|p| !p.home.is_empty() && here.contains(p.home.as_str())) {
        back.entry(p.home.clone()).or_default().push((p.id, info(l, &p.screen)));
    }
    for (home, pages) in back {
        let Some(to) = present.iter().find(|s| s.id == home) else { continue };
        for (id, from) in &pages {
            refit_page(l, *id, from, &to.info, &to.grid, false);
            if let Some(p) = l.pages.iter_mut().find(|p| p.id == *id) {
                p.screen = home.clone();
                p.home.clear();
            }
        }
        out.back.push((home, pages.into_iter().map(|(id, _)| id).collect()));
    }
    // Pages on a screen that is gone: onto the main screen.
    let mut gone: BTreeMap<String, Vec<(u32, ScreenInfo)>> = BTreeMap::new();
    for p in l.pages.iter().filter(|p| !here.contains(p.screen.as_str())) {
        gone.entry(p.screen.clone()).or_default().push((p.id, info(l, &p.screen)));
    }
    for (screen, pages) in gone {
        let mut newly = vec![];
        for (id, from) in &pages {
            refit_page(l, *id, from, &main.info, &main.grid, false);
            if let Some(p) = l.pages.iter_mut().find(|p| p.id == *id) {
                if p.home.is_empty() {
                    p.home = screen.clone();
                    newly.push(*id);
                }
                p.screen = main.id.clone();
            }
        }
        // (Pages already away from a screen that was gone before: not news.)
        if !newly.is_empty() {
            out.gone.push((screen, newly));
        }
    }
    // A main screen's own pages come before those visiting it.
    let mut ps = std::mem::take(&mut l.pages);
    ps.sort_by_key(|p| !p.home.is_empty());
    l.pages = ps;
    // Every screen there has a page.
    for s in present {
        if !l.pages.iter().any(|p| p.screen == s.id) {
            let id = layout::alloc_id(l);
            l.pages.push(PageMeta { id, screen: s.id.clone(), ..Default::default() });
            l.parked.insert(id, Default::default());
        }
        l.screens.insert(s.id.clone(), s.info.clone());
    }
    // Each screen shows one of its own pages; the screen in use is the one of the page shown,
    // which (for the main screen) is its own page shown before rather than a visiting one.
    let active = current(l).to_string();
    if let Some(p) = l.shown.remove(&active) {
        if p != l.page && screen_of(l, p) == active {
            pages::switch_to(l, p);
        }
    }
    let active = current(l).to_string();
    let valid: Vec<(String, u32)> = l.shown.iter().filter(|(s, p)| **s != active && here.contains(s.as_str()) && screen_of(l, **p) == s.as_str()).map(|(s, p)| (s.clone(), *p)).collect();
    l.shown = valid.into_iter().collect();
    for s in present {
        if s.id != active && !l.shown.contains_key(&s.id) {
            if let Some(first) = pages_of(l, &s.id).first().copied() {
                l.shown.insert(s.id.clone(), first);
            }
        }
    }
    out
}

/// Refit page `id`'s boxes and loose icons from a screen like `from` to one like `to` (grid
/// `g`): each box keeps its size (as far as it fits) and its place across the free room, so one
/// at an edge stays there. During a taskbar or shell-grid change on the same display, loose icons
/// keep their chosen cells (and remember a cell temporarily out of bounds). Between different
/// monitors, resolutions or scales they retain their relative positions instead.
fn refit_page(l: &mut MonitorLayout, id: u32, from: &ScreenInfo, to: &ScreenInfo, g: &Grid, same_monitor: bool) {
    if from == to {
        return;
    }
    let (fw, tw) = (work_of(from), work_of(to));
    pages::with_page(l, id, |l| {
        let refit = |r: Rect| {
            let frac = |pos: f32, start: f32, room: f32, size: f32| if room > size + 0.5 { ((pos - start) / (room - size)).clamp(0.0, 1.0) } else { 0.0 };
            let fx = frac(r.x, fw.x, fw.w, r.w);
            let fy = frac(r.y, fw.y, fw.h, r.h);
            let (w, h) = (r.w.min(tw.w), r.h.min(tw.h));
            Rect::new(tw.x + fx * (tw.w - w), tw.y + fy * (tw.h - h), w, h)
        };
        if fw != tw || !same_monitor {
            for b in &mut l.boxes {
                b.rect = refit(b.rect);
            }
            // Widgets the same way (one at the taskbar's edge stays beside it).
            for w in &mut l.widgets {
                w.rect = refit(w.rect);
            }
        }
        if same_monitor && (from.w - to.w).abs() < 0.5 && (from.h - to.h).abs() < 0.5 {
            // Reserve every still-valid cell first. Only the icons actually cut off by a dock
            // need temporary places. Existing homes (e.g. behind a box) have priority.
            let mut taken: HashSet<Cell> = l.loose.values().copied().collect();
            let outside: Vec<_> = l.loose.iter().filter(|(_, c)| c.col < 0 || c.row < 0 || c.col >= g.cols || c.row >= g.rows).map(|(k, c)| (k.clone(), *c)).collect();
            for (k, was) in outside {
                let temporary = layout::nearest_free(l, g, was, &taken).unwrap_or_else(|| g.nth(g.cols * g.rows - 1));
                l.homes.entry(k.clone()).or_insert(was);
                taken.insert(temporary);
                l.loose.insert(k, temporary);
            }
            layout::settle(l, g);
            return;
        }
        let scale = |v: i32, n: i32, m: i32| if n > 1 && m > 1 { ((v as f32) * (m - 1) as f32 / (n - 1) as f32).round() as i32 } else { v };
        let moves: Vec<(ItemKey, Cell)> = l.loose.iter().map(|(k, c)| (k.clone(), Cell { col: scale(c.col, from.cols, to.cols), row: scale(c.row, from.rows, to.rows) })).collect();
        l.homes.clear();
        if !moves.is_empty() {
            layout::move_to_grid_at(l, &moves, g);
        }
        layout::settle(l, g);
    });
}

/// The same size and grid (the name and number don't matter here).
fn same_size(a: &ScreenInfo, b: &ScreenInfo) -> bool {
    (a.w - b.w).abs() < 0.5 && (a.h - b.h).abs() < 0.5 && a.work == b.work && a.cols == b.cols && a.rows == b.rows
}

fn work_of(s: &ScreenInfo) -> Rect {
    if s.work.w > 0.0 && s.work.h > 0.0 {
        s.work
    } else {
        Rect::new(0.0, 0.0, s.w.max(1.0), s.h.max(1.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{create_box, move_to_box, placed_keys, reconcile};

    #[test]
    fn scan_respects_each_monitors_grid() {
        let small = screen("A", 800.0, 600.0, 1);
        let large = screen("B", 1600.0, 1200.0, 2);
        let (small_grid, large_grid) = (small.grid, large.grid);
        let mut layout = MonitorLayout::default();
        arrange(&mut layout, &[small, large]);
        let main_page = layout.page;
        let other_page = shown_on(&layout, "B").unwrap();
        let icon = keys(1).pop().unwrap();
        let cell = Cell { col: large_grid.cols - 1, row: large_grid.rows - 1 };
        pages::with_page(&mut layout, other_page, |l| l.loose.insert(icon.clone(), cell));

        assert!(!layout::reconcile_with_grids(&mut layout, &[icon.clone()], |p| if p == other_page { large_grid } else { small_grid }));
        assert_eq!(layout.page, main_page);
        assert_eq!(layout.parked[&other_page].loose[&icon], cell);
        assert!(layout.loose.is_empty());
    }

    fn keys(n: usize) -> Vec<ItemKey> {
        (0..n).map(|i| ItemKey(format!("s:{i}").into())).collect()
    }
    fn screen(id: &str, w: f32, h: f32, n: u32) -> Present {
        let work = Rect::new(0.0, 0.0, w, h - 48.0);
        let grid = Grid::new(work, 75.0, 100.0);
        Present { id: id.into(), info: ScreenInfo { w, h, work, cols: grid.cols, rows: grid.rows, name: String::new(), n }, grid }
    }
    fn all_placed(l: &MonitorLayout) -> usize {
        let mut s: HashSet<ItemKey> = placed_keys(l).into_iter().collect();
        s.extend(pages::parked_keys(l));
        s.len()
    }

    #[test]
    fn one_screen_stays_untagged() {
        let a = screen("A", 1920.0, 1080.0, 1);
        let mut l = MonitorLayout::default();
        reconcile(&mut l, &keys(3), &a.grid);
        let before = (l.pages.clone(), l.page, l.boxes.clone(), l.loose.clone());
        assert_eq!(arrange(&mut l, std::slice::from_ref(&a)), Arranged::default());
        assert_eq!((l.pages.clone(), l.page, l.boxes.clone(), l.loose.clone()), before);
        assert_eq!(l.screens.keys().collect::<Vec<_>>(), vec!["A"]);
        assert_eq!(pages::count(&l), 1);
    }

    #[test]
    fn second_screen_gets_its_own_pages_and_switching_keeps_each() {
        let (a, b) = (screen("A", 1920.0, 1080.0, 1), screen("B", 1280.0, 1024.0, 2));
        let k = keys(6);
        let mut l = MonitorLayout::default();
        reconcile(&mut l, &k, &a.grid);
        arrange(&mut l, std::slice::from_ref(&a));
        let first = l.page;
        // The second screen appears: the old page is A's, B gets a new empty one.
        let out = arrange(&mut l, &[a, b]);
        assert!(out.gone.is_empty() && out.back.is_empty());
        assert_eq!(current(&l), "A");
        assert_eq!(l.page, first);
        assert_eq!(pages::ids(&l), vec![first]);
        let b_page = shown_on(&l, "B").unwrap();
        assert_ne!(b_page, first);
        assert_eq!(pages_of(&l, "B"), vec![b_page]);
        // Use B: its page is the layout's own; A's waits and is still what A shows.
        assert!(activate(&mut l, "B"));
        assert_eq!(l.page, b_page);
        assert!(l.loose.is_empty());
        assert_eq!(shown_on(&l, "A"), Some(first));
        // A new page on B is B's; A's pages are not B's.
        let b2 = pages::new_page(&mut l, "", None);
        assert_eq!(pages::ids(&l), vec![b_page, b2]);
        assert_eq!(screen_of(&l, b2), "B");
        // Icons moved from A to B: off A's page, onto B's.
        pull_from_parked(&mut l, &k[..2]);
        layout::move_to_grid(&mut l, &k[..2], Cell { col: 0, row: 0 }, &screen("B", 1280.0, 1024.0, 2).grid);
        assert_eq!(l.loose.len(), 2);
        assert_eq!(all_placed(&l), 6);
        assert!(activate(&mut l, "A"));
        assert_eq!(l.page, first);
        assert_eq!(l.loose.len(), 4);
        assert_eq!(shown_on(&l, "B"), Some(b_page));
        assert!(!reconcile(&mut l, &k, &screen("A", 1920.0, 1080.0, 1).grid));
    }

    #[test]
    fn a_gone_screen_visits_the_main_one_and_goes_back() {
        let (a, b) = (screen("A", 1920.0, 1080.0, 1), screen("B", 2560.0, 1440.0, 2));
        let k = keys(5);
        let mut l = MonitorLayout::default();
        reconcile(&mut l, &k, &a.grid);
        arrange(&mut l, &[screen("A", 1920.0, 1080.0, 1), screen("B", 2560.0, 1440.0, 2)]);
        let a_page = l.page;
        activate(&mut l, "B");
        let b_page = l.page;
        // A box at B's top right corner, and an icon at the bottom right.
        let bx = create_box(&mut l, Rect::new(2560.0 - 300.0, 0.0, 300.0, 400.0), "Games", BoxStyle::default());
        pull_from_parked(&mut l, &k[..1]);
        move_to_box(&mut l, &k[..1], bx, None);
        pull_from_parked(&mut l, &k[1..2]);
        layout::move_to_grid_at(&mut l, &[(k[1].clone(), Cell { col: b.grid.cols - 1, row: b.grid.rows - 1 })], &b.grid);
        activate(&mut l, "A");
        assert_eq!(all_placed(&l), 5);
        // B is unplugged: its page visits A, after A's own, and A still shows its own page.
        let out = arrange(&mut l, std::slice::from_ref(&a));
        assert_eq!(out.gone, vec![("B".to_string(), vec![b_page])]);
        assert_eq!(l.page, a_page);
        assert_eq!(pages::ids(&l), vec![a_page, b_page]);
        assert_eq!(l.pages.iter().find(|p| p.id == b_page).unwrap().home, "B");
        assert!(l.shown.is_empty());
        pages::switch_to(&mut l, b_page);
        let r = l.boxes[0].rect;
        // Still at the right edge, all of it on A.
        assert!((r.right() - 1920.0).abs() < 0.5 && r.y == 0.0 && r.w == 300.0, "{r:?}");
        assert_eq!(*l.loose.values().next().unwrap(), Cell { col: a.grid.cols - 1, row: a.grid.rows - 1 });
        pages::switch_to(&mut l, a_page);
        // Started again with B still gone: nothing new to tell.
        assert_eq!(arrange(&mut l, std::slice::from_ref(&a)), Arranged::default());
        // B is back: its page goes back, refitted to B again.
        let out = arrange(&mut l, &[screen("A", 1920.0, 1080.0, 1), screen("B", 2560.0, 1440.0, 2)]);
        assert_eq!(out.back, vec![("B".to_string(), vec![b_page])]);
        assert_eq!(pages::ids(&l), vec![a_page]);
        assert_eq!(shown_on(&l, "B"), Some(b_page));
        activate(&mut l, "B");
        assert!((l.boxes[0].rect.right() - 2560.0).abs() < 0.5);
        assert_eq!(*l.loose.values().next().unwrap(), Cell { col: b.grid.cols - 1, row: b.grid.rows - 1 });
        assert_eq!(all_placed(&l), 5);
    }

    #[test]
    fn the_page_in_use_going_away_shows_the_main_screens_own() {
        let (a, b) = (screen("A", 1920.0, 1080.0, 1), screen("B", 1920.0, 1080.0, 2));
        let mut l = MonitorLayout::default();
        reconcile(&mut l, &keys(2), &a.grid);
        arrange(&mut l, &[screen("A", 1920.0, 1080.0, 1), b]);
        let a_page = l.page;
        activate(&mut l, "B");
        let b_page = l.page;
        // Saved while B was in use; B is gone at the next start.
        let out = arrange(&mut l, &[a]);
        assert_eq!(out.gone.len(), 1);
        assert_eq!(l.page, a_page);
        assert_eq!(current(&l), "A");
        assert!(pages::ids(&l).contains(&b_page));
    }

    #[test]
    fn another_resolution_refits_the_boxes() {
        let a = screen("A", 2560.0, 1440.0, 1);
        let mut l = MonitorLayout::default();
        arrange(&mut l, std::slice::from_ref(&a));
        create_box(&mut l, Rect::new(2560.0 - 400.0, 0.0, 400.0, 300.0), "Right", BoxStyle::default());
        // The same monitor at a lower resolution: the box stays at the right edge.
        let small = screen("A", 1920.0, 1080.0, 1);
        arrange(&mut l, std::slice::from_ref(&small));
        assert!((l.boxes[0].rect.right() - 1920.0).abs() < 0.5, "{:?}", l.boxes[0].rect);
        assert_eq!(l.screens["A"].w, 1920.0);
    }

    #[test]
    fn the_taskbar_moving_moves_the_boxes_at_its_edge() {
        let a = screen("A", 1920.0, 1080.0, 1);
        let mut l = MonitorLayout::default();
        arrange(&mut l, std::slice::from_ref(&a));
        create_box(&mut l, Rect::new(0.0, 0.0, 400.0, 300.0), "Top", BoxStyle::default());
        create_box(&mut l, Rect::new(600.0, 1032.0 - 200.0, 400.0, 200.0), "Bottom", BoxStyle::default());
        l.widgets.push(Widget { id: 99, kind: "clock".into(), rect: Rect::new(1500.0, 1032.0 - 150.0, 300.0, 150.0), size: String::new(), opts: Default::default(), locked: false });
        let with_work = |work: Rect| {
            let mut p = screen("A", 1920.0, 1080.0, 1);
            p.grid = Grid::new(work, 75.0, 100.0);
            p.info.work = work;
            p.info.cols = p.grid.cols;
            p.info.rows = p.grid.rows;
            p
        };
        // The taskbar to the top: the work area is 48 lower.
        arrange(&mut l, &[with_work(Rect::new(0.0, 48.0, 1920.0, 1032.0))]);
        assert_eq!(l.boxes[0].rect.y, 48.0, "{:?}", l.boxes[0].rect);
        assert_eq!(l.boxes[1].rect.bottom(), 1080.0, "{:?}", l.boxes[1].rect);
        assert_eq!(l.widgets[0].rect.bottom(), 1080.0, "widgets follow too: {:?}", l.widgets[0].rect);
        // To the left: the box at the left edge goes right of it.
        arrange(&mut l, &[with_work(Rect::new(48.0, 0.0, 1872.0, 1080.0))]);
        assert_eq!(l.boxes[0].rect.x, 48.0, "{:?}", l.boxes[0].rect);
        assert_eq!(l.boxes[0].rect.y, 0.0, "{:?}", l.boxes[0].rect);
    }

    fn dock_work(id: &str, work: Rect, n: u32) -> Present {
        let mut p = screen(id, 2560.0, 1440.0, n);
        p.grid = Grid::new(work, 80.0, 100.0);
        p.info.work = work;
        p.info.cols = p.grid.cols;
        p.info.rows = p.grid.rows;
        p
    }

    #[test]
    fn dock_transition_preserves_valid_cells_and_restores_displaced_icons_after_reload() {
        let (wide, reserved) = (Rect::new(0.0, 0.0, 2560.0, 1392.0), Rect::new(0.0, 0.0, 2560.0, 1292.0));
        let p = |r| dock_work("main", r, 1);
        let mut l = MonitorLayout::default();
        arrange(&mut l, &[p(wide)]);
        let items = keys(3);
        let stationary = Cell { col: 7, row: 10 };
        let last = Cell { col: 7, row: 12 };
        l.loose.insert(items[0].clone(), stationary);
        l.loose.insert(items[1].clone(), last);
        l.loose.insert(items[2].clone(), Cell { col: 7, row: 11 });
        let original = l.loose.clone();
        for _ in 0..3 {
            arrange(&mut l, &[p(reserved)]);
            assert_eq!(l.loose[&items[0]], stationary, "a still-valid hand-placed cell must not be scaled");
            assert_eq!(l.loose[&items[2]], Cell { col: 7, row: 11 }, "don't evict a valid neighbour");
            assert!(l.loose[&items[1]].row < p(reserved).grid.rows, "temporarily covered row must be visible");
            assert_eq!(l.homes.get(&items[1]), Some(&last), "remember original row");
            let saved = serde_json::to_string(&l).unwrap();
            l = serde_json::from_str(&saved).unwrap();
            arrange(&mut l, &[p(wide)]);
            assert_eq!(l.loose, original, "restore exact placement; don't just round-trip a scale ratio");
            assert!(l.homes.is_empty());
        }
    }

    #[test]
    fn dock_expansion_keeps_an_existing_grid_and_box_home() {
        let large = Rect::new(0.0, 0.0, 2560.0, 1392.0);
        let small = Rect::new(0.0, 0.0, 2560.0, 1292.0);
        let mut l = MonitorLayout::default();
        arrange(&mut l, &[dock_work("main", small, 1)]);
        let ks = keys(2);
        let inside = Cell { col: 2, row: 10 };
        l.loose.insert(ks[0].clone(), inside);
        let home = Cell { col: 0, row: 0 };
        create_box(&mut l, Rect::new(0.0, 0.0, 240.0, 100.0), "top", BoxStyle::default());
        l.loose.insert(ks[1].clone(), Cell { col: 3, row: 0 });
        l.homes.insert(ks[1].clone(), home);
        arrange(&mut l, &[dock_work("main", large, 1)]);
        assert_eq!(l.loose[&ks[0]], inside, "freeing one row must not stretch all icons");
        assert_eq!(l.homes.get(&ks[1]), Some(&home), "pre-existing box displacement must survive a dock toggle");
        assert_eq!(l.screens["main"].rows, 13);
    }
    #[test]
    fn dock_late_pitch_restores_parked_pages_without_moving_another_monitor_or_a_manual_move() {
        let make = |height, pitch| {
            let mut p = screen("main", 2560.0, 1440.0, 1);
            p.info.work.h = height;
            p.grid = Grid::new(p.info.work, 75.0, pitch);
            p.info.rows = p.grid.rows;
            p
        };
        let other = || screen("secondary", 1280.0, 1024.0, 2);
        let keys = keys(4);
        let last = Cell { col: 3, row: 13 };
        let chosen = Cell { col: 8, row: 4 };
        let mut l = MonitorLayout::default();
        arrange(&mut l, &[make(1440.0, 100.0), other()]);
        let main = l.page;
        l.loose.insert(keys[0].clone(), last);
        l.loose.insert(keys[1].clone(), Cell { col: 4, row: 13 });
        let page2 = pages::new_page(&mut l, "", None);
        pages::with_page(&mut l, page2, |l| l.loose.insert(keys[2].clone(), last));
        let secondary = shown_on(&l, "secondary").unwrap();
        let other_cell = Cell { col: 10, row: 8 };
        pages::with_page(&mut l, secondary, |l| l.loose.insert(keys[3].clone(), other_cell));
        arrange(&mut l, &[make(1392.0, 100.0), other()]);
        assert_eq!(l.screens["main"].rows, 13);
        pages::with_page(&mut l, main, |l| {
            assert_eq!(l.homes[&keys[0]], last);
            layout::move_to_grid_at(l, &[(keys[1].clone(), chosen)], &make(1392.0, 100.0).grid);
        });
        // A genuine file scan during the transient must not destroy the homes.
        layout::reconcile_with_grids(&mut l, &keys, |p| if p == secondary { other().grid } else { make(1392.0, 100.0).grid });
        arrange(&mut l, &[make(1392.0, 98.0), other()]);
        assert_eq!(l.screens["main"].rows, 14);
        pages::with_page(&mut l, main, |l| {
            assert_eq!(l.loose[&keys[0]], last);
            assert_eq!(l.loose[&keys[1]], chosen, "honor an explicit move during the dock transition");
            assert!(l.homes.is_empty());
        });
        pages::with_page(&mut l, page2, |l| assert_eq!(l.loose[&keys[2]], last));
        pages::with_page(&mut l, secondary, |l| assert_eq!(l.loose[&keys[3]], other_cell));
    }

    #[test]
    fn dock_shortage_stacks_only_when_full_and_all_icons_return_exactly() {
        let p = |height| dock_work("main", Rect::new(0.0, 0.0, 160.0, height), 1);
        let full = p(300.0);
        let mut l = MonitorLayout::default();
        arrange(&mut l, std::slice::from_ref(&full));
        for (i, k) in keys(6).into_iter().enumerate() { l.loose.insert(k, full.grid.nth(i as i32)); }
        let original = l.loose.clone();
        let short = p(200.0);
        arrange(&mut l, std::slice::from_ref(&short));
        assert_eq!(l.loose.len(), 6);
        assert!(l.loose.values().all(|c| c.row < 2));
        for (k, was) in &original {
            if was.row < 2 { assert_eq!(l.loose[k], *was); } else { assert_eq!(l.homes[k], *was); }
        }
        arrange(&mut l, &[full]);
        assert_eq!(l.loose, original);
        assert!(l.homes.is_empty());
    }

    #[test]
    fn note_switch_keeps_what_each_screen_shows() {
        let (a, b) = (screen("A", 1920.0, 1080.0, 1), screen("B", 1920.0, 1080.0, 2));
        let mut l = MonitorLayout::default();
        arrange(&mut l, &[a, b]);
        let a_page = l.page;
        activate(&mut l, "B");
        let b2 = pages::new_page(&mut l, "", None);
        activate(&mut l, "A");
        // A search jumps straight to B's other page.
        pages::switch_to(&mut l, b2);
        note_switch(&mut l, "A", a_page);
        assert_eq!(current(&l), "B");
        assert_eq!(shown_on(&l, "A"), Some(a_page));
        assert!(!l.shown.contains_key("B"));
    }
}
