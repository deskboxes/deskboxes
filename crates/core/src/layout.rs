//! Pure layout operations on a `MonitorLayout` (docs/ARCHITECTURE.md §7). Layout is metadata
//! only: nothing here touches a file. Every item is placed exactly once: on the loose grid or in
//! one box tab.

use crate::geom::{Cell, Grid, Rect};
use crate::model::*;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// An id nothing in the layout has. (Past the last one there is, or in a file without `next_id`,
/// the next may be taken.)
pub fn alloc_id(l: &mut MonitorLayout) -> u32 {
    loop {
        l.next_id = l.next_id.max(1).wrapping_add(1).max(2);
        if !has_id(l, l.next_id) {
            return l.next_id;
        }
    }
}

fn has_id(l: &MonitorLayout, id: u32) -> bool {
    let on_page = |boxes: &[BoxModel], widgets: &[Widget]| boxes.iter().any(|b| b.id == id || b.tabs.iter().any(|t| t.id == id)) || widgets.iter().any(|w| w.id == id);
    l.page == id
        || on_page(&l.boxes, &l.widgets)
        || on_page(&[], &l.sidebar.widgets)
        || l.parked.iter().any(|(p, c)| *p == id || on_page(&c.boxes, &c.widgets))
        || l.pages.iter().any(|p| p.id == id)
        || l.rules.iter().any(|r| r.id == id)
}

pub fn place_of(l: &MonitorLayout, k: &ItemKey) -> Option<Place> {
    if let Some(c) = l.loose.get(k) {
        return Some(Place::Grid(*c));
    }
    for b in &l.boxes {
        if let Some((ti, _)) = b.contains(k) {
            return Some(Place::Box { box_id: b.id, tab: b.tabs[ti].id });
        }
    }
    None
}

fn occupied(l: &MonitorLayout) -> HashSet<Cell> {
    l.loose.values().copied().collect()
}

/// Grid cells covered by boxes, widgets or an always-visible sidebar are not used for loose icons.
fn blocked_by_boxes(l: &MonitorLayout, g: &Grid, c: Cell) -> bool {
    let r = g.cell_rect(c).inflate(-4.0);
    let k = l.roll.keep_out;
    (k.w > 0.0 && k.intersects(&r)) || l.boxes.iter().any(|b| l.roll.block(b).intersects(&r)) || l.widgets.iter().any(|w| w.rect.intersects(&r))
}

/// The page shown's boxes and widgets out from under `strip` (an always-visible sidebar at an
/// edge of `work`): each one it covers moves beside it, staying in the rest of the work area.
/// The icons it covers move to free cells (and back once it is gone). True if anything moved.
pub fn make_room(l: &mut MonitorLayout, strip: Rect, work: Rect, g: &Grid) -> bool {
    if strip.w <= 0.0 {
        return false;
    }
    let at_left = strip.x + strip.w / 2.0 < work.x + work.w / 2.0;
    let room = if at_left { Rect::new(strip.right(), work.y, (work.right() - strip.right()).max(1.0), work.h) } else { Rect::new(work.x, work.y, (strip.x - work.x).max(1.0), work.h) };
    let out = |r: Rect| -> Option<Rect> {
        if !r.intersects(&strip) {
            return None;
        }
        let x = if at_left { strip.right() + 8.0 } else { strip.x - 8.0 - r.w };
        Some(Rect::new(x, r.y, r.w, r.h).clamp_into(&room))
    };
    let mut moved = false;
    for b in &mut l.boxes {
        if let Some(r) = out(b.rect) {
            b.rect = r;
            moved = true;
        }
    }
    for w in &mut l.widgets {
        if let Some(r) = out(w.rect) {
            w.rect = r;
            moved = true;
        }
    }
    settle(l, g) || moved
}

/// First free cell in column-major order, starting at `from` (inclusive).
pub fn free_cell(l: &MonitorLayout, g: &Grid, from: i32, taken: &HashSet<Cell>) -> Option<Cell> {
    let total = g.cols * g.rows;
    (from.max(0)..total).map(|n| g.nth(n)).find(|c| !taken.contains(c) && !blocked_by_boxes(l, g, *c))
}

/// Bring the layout in line with the items that exist now: forget removed ones, place new ones in
/// the first free grid cells (Explorer's behaviour for new desktop items). Returns true if changed.
pub fn reconcile(l: &mut MonitorLayout, present: &[ItemKey], g: &Grid) -> bool {
    reconcile_with_grids(l, present, |_| *g)
}

/// `present` and every icon placed on any page: what a listing that lacks a folder is reconciled
/// with, so that the folder's icons are not taken for deleted.
pub fn with_placed(l: &MonitorLayout, present: &[ItemKey]) -> Vec<ItemKey> {
    let mut seen: HashSet<ItemKey> = present.iter().cloned().collect();
    let mut all = present.to_vec();
    // (A folder box's items are not desktop items.)
    let mut boxes: Vec<&crate::model::BoxModel> = l.boxes.iter().collect();
    let mut loose: Vec<&ItemKey> = l.loose.keys().collect();
    for c in l.parked.values() {
        boxes.extend(&c.boxes);
        loose.extend(c.loose.keys());
    }
    let boxed = boxes.into_iter().filter(|b| !b.is_folder()).flat_map(|b| b.tabs.iter().flat_map(|t| t.items.iter()));
    all.extend(loose.into_iter().chain(boxed).filter(|k| seen.insert((*k).clone())).cloned());
    all
}

/// Reconcile with the grid of each page's monitor. The active page receives new items.
pub fn reconcile_with_grids(l: &mut MonitorLayout, present: &[ItemKey], grid: impl Fn(u32) -> Grid) -> bool {
    let g = &grid(l.page);
    let outside = |c: &Cell, g: &Grid| c.col < 0 || c.row < 0 || c.col >= g.cols || c.row >= g.rows;
    let set: HashSet<&ItemKey> = present.iter().collect();
    let mut changed = false;
    // The other desktop pages: removed items go from there too; their items are placed.
    for c in l.parked.values_mut() {
        // (Untouched unless an item there is gone: an undo step may share the page.)
        if !c.holds_other_than(&set) {
            continue;
        }
        let c = std::sync::Arc::make_mut(c);
        let n = c.loose.len();
        c.loose.retain(|k, _| set.contains(k));
        c.homes.retain(|k, _| set.contains(k));
        changed |= n != c.loose.len();
        for b in c.boxes.iter_mut().filter(|b| !b.is_folder()) {
            for t in &mut b.tabs {
                let n = t.items.len();
                t.items.retain(|k| set.contains(k));
                changed |= n != t.items.len();
            }
        }
    }
    let before = l.loose.len();
    l.loose.retain(|k, _| set.contains(k));
    changed |= before != l.loose.len();
    l.homes.retain(|k, _| set.contains(k));
    // (A folder box's items are not desktop items: it keeps them.)
    for b in l.boxes.iter_mut().filter(|b| !b.is_folder()) {
        for t in &mut b.tabs {
            let n = t.items.len();
            t.items.retain(|k| set.contains(k));
            changed |= n != t.items.len();
        }
    }
    let mut placed: HashSet<ItemKey> = l.loose.keys().cloned().collect();
    for b in l.boxes.iter().filter(|b| !b.is_folder()) {
        for t in &b.tabs {
            placed.extend(t.items.iter().cloned());
        }
    }
    placed.extend(crate::pages::parked_keys(l));
    let mut taken = occupied(l);
    // Cells pushed off-grid (smaller screen) are re-placed.
    let off: Vec<ItemKey> = l.loose.iter().filter(|(_, c)| outside(c, g)).map(|(k, _)| k.clone()).collect();
    for k in off {
        l.loose.remove(&k);
        placed.remove(&k);
        changed = true;
    }
    let mut cursor = 0;
    for k in present {
        if placed.contains(k) {
            continue;
        }
        let c = match free_cell(l, g, cursor, &taken) {
            Some(c) => c,
            None => Cell { col: g.cols - 1, row: g.rows - 1 }, // full: stack on the last cell
        };
        cursor = g.index_of(c) + 1;
        taken.insert(c);
        l.loose.insert(k.clone(), c);
        placed.insert(k.clone());
        changed = true;
    }
    // Icons on the other pages pushed off the grid too (a smaller grid: bigger icons, another
    // screen): each to a free cell on its own page.
    let off_pages: Vec<_> = l.parked.iter().filter_map(|(&id, c)| {
        let g = grid(id);
        c.loose.values().any(|c| outside(c, &g)).then_some((id, g))
    }).collect();
    for (id, g) in off_pages {
        crate::pages::with_page(l, id, |l| {
            let off: Vec<ItemKey> = l.loose.iter().filter(|(_, c)| outside(c, &g)).map(|(k, _)| k.clone()).collect();
            for k in &off {
                l.loose.remove(k);
            }
            let mut taken = occupied(l);
            let mut cursor = 0;
            for k in off {
                let c = free_cell(l, &g, cursor, &taken).unwrap_or(Cell { col: g.cols - 1, row: g.rows - 1 });
                cursor = g.index_of(c) + 1;
                taken.insert(c);
                l.loose.insert(k, c);
            }
        });
        changed = true;
    }
    changed
}

/// Take items out of wherever they are (they are being placed somewhere on purpose: a cell they
/// were pushed out of no longer counts as theirs).
pub(crate) fn remove_everywhere(l: &mut MonitorLayout, keys: &[ItemKey]) {
    let set: HashSet<&ItemKey> = keys.iter().collect();
    l.loose.retain(|k, _| !set.contains(k));
    l.homes.retain(|k, _| !set.contains(k));
    for b in l.boxes.iter_mut().filter(|b| !b.is_folder()) {
        for t in &mut b.tabs {
            t.items.retain(|k| !set.contains(k));
        }
    }
    // (And from the other desktop pages.)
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

/// Move items to the loose grid. The first goes to `target` (or the next free cell after it);
/// the others keep their order in the following free cells.
pub fn move_to_grid(l: &mut MonitorLayout, keys: &[ItemKey], target: Cell, g: &Grid) {
    remove_everywhere(l, keys);
    let mut taken = occupied(l);
    let mut cursor = g.index_of(target);
    for k in keys {
        let c = free_cell(l, g, cursor, &taken).or_else(|| free_cell(l, g, 0, &taken)).unwrap_or(target);
        cursor = g.index_of(c) + 1;
        taken.insert(c);
        l.loose.insert(k.clone(), c);
    }
}

/// Put items into the loose grid at `at`, as Explorer inserts between icons: the icons from
/// `at` on (column by column) move along to make room, up to the first free cells; cells under
/// boxes are skipped.
pub fn insert_in_grid(l: &mut MonitorLayout, keys: &[ItemKey], at: Cell, g: &Grid) {
    remove_everywhere(l, keys);
    let by_cell: HashMap<Cell, ItemKey> = l.loose.iter().map(|(k, c)| (*c, k.clone())).collect();
    let mut queue: std::collections::VecDeque<ItemKey> = keys.iter().cloned().collect();
    let total = g.cols * g.rows;
    let mut n = g.index_of(Cell { col: at.col.clamp(0, g.cols - 1), row: at.row.clamp(0, g.rows - 1) });
    while let Some(k) = queue.pop_front() {
        // Past the last cell: whatever is left goes to free cells from the start.
        if n >= total {
            queue.push_front(k);
            let rest: Vec<ItemKey> = queue.into_iter().collect();
            let mut taken = occupied(l);
            for k in rest {
                let c = free_cell(l, g, 0, &taken).unwrap_or(Cell { col: g.cols - 1, row: g.rows - 1 });
                taken.insert(c);
                l.loose.insert(k, c);
            }
            return;
        }
        let c = g.nth(n);
        n += 1;
        if blocked_by_boxes(l, g, c) {
            queue.push_front(k);
            continue;
        }
        if let Some(o) = by_cell.get(&c) {
            if !keys.contains(o) {
                queue.push_back(o.clone());
            }
        }
        l.loose.insert(k, c);
    }
}

/// Nearest cell to `want` that is free (not in `taken`, not under a box), by distance on screen.
pub fn nearest_free(l: &MonitorLayout, g: &Grid, want: Cell, taken: &HashSet<Cell>) -> Option<Cell> {
    let want = Cell {
        col: want.col.clamp(0, g.cols - 1),
        row: want.row.clamp(0, g.rows - 1),
    };
    let max_ring = g.cols.max(g.rows);
    for ring in 0..=max_ring {
        let mut best: Option<(f32, Cell)> = None;
        let mut look = |col: i32, row: i32| {
            let c = Cell { col, row };
            if taken.contains(&c) || blocked_by_boxes(l, g, c) {
                return;
            }
            let (dx, dy) = ((col - want.col) as f32 * g.cell_w, (row - want.row) as f32 * g.cell_h);
            let d = dx * dx + dy * dy;
            if best.map(|(bd, _)| d < bd).unwrap_or(true) {
                best = Some((d, c));
            }
        };
        // Only the ring's own cells inside the grid, column by column, top to bottom (the order
        // ties were always settled in).
        let (r0, r1) = ((want.row - ring).max(0), (want.row + ring).min(g.rows - 1));
        for col in (want.col - ring).max(0)..=(want.col + ring).min(g.cols - 1) {
            if (col - want.col).abs() == ring {
                for row in r0..=r1 {
                    look(col, row);
                }
            } else {
                for row in [want.row - ring, want.row + ring] {
                    if row >= 0 && row < g.rows {
                        look(col, row);
                    }
                }
            }
        }
        if let Some((_, c)) = best {
            return Some(c);
        }
        // The ring already reaches past every edge: nothing further out.
        if want.col - ring <= 0 && want.row - ring <= 0 && want.col + ring >= g.cols - 1 && want.row + ring >= g.rows - 1 {
            return None;
        }
    }
    None
}

/// Move items to the loose grid, each to its own wanted cell (Explorer's multi-item drop: every
/// icon moves by the same offset, so the group keeps its shape). A wanted cell that is taken by
/// another item, under a box or off the grid falls back to the nearest free cell.
pub fn move_to_grid_at(l: &mut MonitorLayout, moves: &[(ItemKey, Cell)], g: &Grid) {
    let keys: Vec<ItemKey> = moves.iter().map(|(k, _)| k.clone()).collect();
    remove_everywhere(l, &keys);
    let mut taken = occupied(l);
    // Items whose wanted cell is free go first, so a collision never pushes away a group member.
    let (direct, rest): (Vec<&(ItemKey, Cell)>, Vec<&(ItemKey, Cell)>) = moves
        .iter()
        .partition(|(_, c)| c.col >= 0 && c.row >= 0 && c.col < g.cols && c.row < g.rows && !blocked_by_boxes(l, g, *c));
    let mut later = vec![];
    for (k, c) in direct {
        if taken.insert(*c) {
            l.loose.insert(k.clone(), *c);
        } else {
            later.push((k, *c));
        }
    }
    for (k, c) in rest.into_iter().map(|(k, c)| (k, *c)).chain(later) {
        let c = nearest_free(l, g, c, &taken).unwrap_or(Cell { col: g.cols - 1, row: g.rows - 1 });
        taken.insert(c);
        l.loose.insert(k.clone(), c);
    }
}

/// Keep loose icons clear of boxes: icons pushed aside earlier go back to their own cell once no
/// box covers it (and nothing else took it), and icons a box now covers (it was created, moved
/// or resized over them) go to the nearest free cells, remembering where they were. Returns
/// true if any icon moved.
pub fn settle(l: &mut MonitorLayout, g: &Grid) -> bool {
    // (Icons moving away can leave another one's own cell free: until nothing moves any more, or
    // the rest moved with some later change, on its own to all appearance.)
    let mut changed = false;
    for _ in 0..8 {
        if !(settle_once(l, g) | unstack(l, g)) {
            break;
        }
        changed = true;
    }
    changed
}

/// Icons that share a cell (the desktop was full) each get one of their own once there is room:
/// one lay hidden under the other.
fn unstack(l: &mut MonitorLayout, g: &Grid) -> bool {
    let mut taken = HashSet::with_capacity(l.loose.len());
    let under: Vec<(ItemKey, Cell)> = l.loose.iter().filter(|(_, c)| !taken.insert(**c)).map(|(k, c)| (k.clone(), *c)).collect();
    let mut changed = false;
    for (k, c) in under {
        let Some(to) = nearest_free(l, g, c, &taken) else { break };
        taken.insert(to);
        l.loose.insert(k, to);
        changed = true;
    }
    changed
}

fn settle_once(l: &mut MonitorLayout, g: &Grid) -> bool {
    let mut changed = false;
    let loose = &l.loose;
    l.homes.retain(|k, h| loose.get(k).is_some_and(|c| c != h));
    // Back home (a returning icon frees a cell that may be another one's home: repeat).
    loop {
        let mut taken = occupied(l);
        let mut back = vec![];
        for (k, h) in &l.homes {
            if (0..g.cols).contains(&h.col) && (0..g.rows).contains(&h.row) && !taken.contains(h) && !blocked_by_boxes(l, g, *h) {
                taken.insert(*h);
                back.push((k.clone(), *h));
            }
        }
        if back.is_empty() {
            break;
        }
        for (k, h) in back {
            l.loose.insert(k.clone(), h);
            l.homes.remove(&k);
        }
        changed = true;
    }
    let mut covered: Vec<(ItemKey, Cell)> = l.loose.iter().filter(|(_, c)| blocked_by_boxes(l, g, **c)).map(|(k, c)| (k.clone(), *c)).collect();
    if covered.is_empty() {
        return changed;
    }
    // Only as many as there is room for: on a full desktop the others changed places for nothing,
    // with every change of the layout.
    let taken = occupied(l);
    let room = (0..g.cols * g.rows).map(|n| g.nth(n)).filter(|c| !taken.contains(c) && !blocked_by_boxes(l, g, *c)).take(covered.len()).count();
    covered.truncate(room);
    if covered.is_empty() {
        return changed;
    }
    for (k, c) in &covered {
        l.loose.remove(k);
        l.homes.entry(k.clone()).or_insert(*c);
    }
    // Icons pushed along remember their cell too: they go back when the box moves away.
    for (k, c) in step_aside(l, g, covered) {
        if let Some(was) = l.loose.insert(k.clone(), c) {
            l.homes.entry(k).or_insert(was);
        }
    }
    true
}

/// Where icons a box covers go: all to the same side of it, each pushed along its own row or
/// column past the box, keeping their order; icons already in that line past the box move along
/// to make room (up to the first free cell), as on a phone's home screen. Icons that sit in a row
/// with their neighbours stay in that row, a column in that column (a covered icon jumping up out
/// of the row, while the box should have pushed the row along, round 13); then the side that
/// moves them least. An icon whose line runs off the grid takes the nearest free cell instead.
/// Returns every icon that moves: the covered ones and the ones pushed along.
fn step_aside(l: &MonitorLayout, g: &Grid, covered: Vec<(ItemKey, Cell)>) -> Vec<(ItemKey, Cell)> {
    // right, down, left, up (ties go in this order)
    const DIRS: [(i32, i32); 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];
    let others: HashMap<Cell, ItemKey> = l.loose.iter().map(|(k, c)| (*c, k.clone())).collect();
    let near = |col: i32, row: i32| others.contains_key(&Cell { col, row });
    let in_row = covered.iter().filter(|(_, c)| near(c.col - 1, c.row) || near(c.col + 1, c.row)).count();
    let in_col = covered.iter().filter(|(_, c)| near(c.col, c.row - 1) || near(c.col, c.row + 1)).count();
    // (icons off their line, across the line they sit in, distance on screen)
    let mut best: Option<((usize, bool, f32), Vec<(ItemKey, Cell)>)> = None;
    for (dx, dy) in DIRS {
        let across = if dx != 0 { in_col > in_row } else { in_row > in_col };
        let mut at = others.clone();
        let mut moved: Vec<(ItemKey, Cell, Cell)> = vec![];
        let mut stray: Vec<(ItemKey, Cell)> = vec![];
        // Line by line (rows when going sideways, columns when going up or down).
        let mut lines: HashMap<i32, Vec<(ItemKey, Cell)>> = HashMap::new();
        for (k, c) in &covered {
            lines.entry(if dx != 0 { c.row } else { c.col }).or_default().push((k.clone(), *c));
        }
        let mut lines: Vec<(i32, Vec<(ItemKey, Cell)>)> = lines.into_iter().collect();
        lines.sort_by_key(|(n, _)| *n);
        for (_, mut line) in lines {
            // The one farthest from the way out takes the first cell past the box: the line keeps its order.
            line.sort_by_key(|(_, c)| c.col * dx + c.row * dy);
            let lead = line.iter().map(|(_, c)| *c).max_by_key(|c| c.col * dx + c.row * dy).unwrap();
            let start = Cell { col: lead.col + dx, row: lead.row + dy };
            let (m, s) = push_line(l, g, &mut at, start, (dx, dy), line.into_iter().collect());
            moved.extend(m);
            stray.extend(s);
        }
        let mut dist: f32 = moved.iter().map(|(_, a, b)| ((b.col - a.col) as f32 * g.cell_w).abs() + ((b.row - a.row) as f32 * g.cell_h).abs()).sum();
        let mut out: Vec<(ItemKey, Cell)> = moved.into_iter().map(|(k, _, c)| (k, c)).collect();
        let n_stray = stray.len();
        let mut taken: HashSet<Cell> = at.keys().copied().collect();
        for (k, c) in stray {
            let to = nearest_free(l, g, c, &taken).unwrap_or(c);
            dist += ((to.col - c.col) as f32 * g.cell_w).abs() + ((to.row - c.row) as f32 * g.cell_h).abs();
            taken.insert(to);
            out.push((k, to));
        }
        let cost = (n_stray, across, dist);
        if best.as_ref().map(|(b, _)| cost.partial_cmp(b) == Some(std::cmp::Ordering::Less)).unwrap_or(true) {
            best = Some((cost, out));
        }
    }
    best.map(|(_, v)| v).unwrap_or_default()
}

/// Push items into a line of cells from `start`, one cell further each (cells under boxes are
/// skipped): an icon in a cell they need moves along behind them, up to the first free cell.
/// `at` is who is where, kept up to date. Returns the moves (item, from, to) and the items left
/// when the line ran off the grid (with where they were).
fn push_line(l: &MonitorLayout, g: &Grid, at: &mut HashMap<Cell, ItemKey>, start: Cell, dir: (i32, i32), mut q: std::collections::VecDeque<(ItemKey, Cell)>) -> (Vec<(ItemKey, Cell, Cell)>, Vec<(ItemKey, Cell)>) {
    let mut c = start;
    let mut out = vec![];
    while let Some((k, from)) = q.pop_front() {
        while c.col >= 0 && c.row >= 0 && c.col < g.cols && c.row < g.rows && blocked_by_boxes(l, g, c) {
            c = Cell { col: c.col + dir.0, row: c.row + dir.1 };
        }
        if c.col < 0 || c.row < 0 || c.col >= g.cols || c.row >= g.rows {
            q.push_front((k, from));
            return (out, q.into_iter().collect());
        }
        if let Some(o) = at.remove(&c) {
            q.push_back((o, c));
        }
        at.insert(c, k.clone());
        out.push((k, from, c));
        c = Cell { col: c.col + dir.0, row: c.row + dir.1 };
    }
    (out, vec![])
}

/// Put items into the loose grid at `at`, in a row (`dir` (1, 0)) or a column ((0, 1)): the
/// icons from `at` on move along that line to make room, up to the first free cell, and never
/// jump to another line (Explorer's order carried the last icon of a column to the top of the
/// next one, round 13). What runs off the grid goes to the nearest free cells.
pub fn insert_along(l: &mut MonitorLayout, keys: &[ItemKey], at: Cell, dir: (i32, i32), g: &Grid) {
    remove_everywhere(l, keys);
    let mut by_cell: HashMap<Cell, ItemKey> = l.loose.iter().map(|(k, c)| (*c, k.clone())).collect();
    let at = Cell { col: at.col.clamp(0, g.cols - 1), row: at.row.clamp(0, g.rows - 1) };
    let (moved, stray) = push_line(l, g, &mut by_cell, at, dir, keys.iter().map(|k| (k.clone(), at)).collect());
    for (k, _, c) in moved {
        l.loose.insert(k, c);
    }
    let mut taken = occupied(l);
    for (k, c) in stray {
        let to = nearest_free(l, g, c, &taken).unwrap_or(Cell { col: g.cols - 1, row: g.rows - 1 });
        taken.insert(to);
        l.loose.insert(k, to);
    }
}

/// Loose icons a box covers move out of its way (see `settle`).
pub fn evict_from_boxes(l: &mut MonitorLayout, g: &Grid) -> bool {
    settle(l, g)
}

/// Desktop "Sort by": the loose icons in `order` fill the grid from the first cell, column by
/// column, around the boxes (Explorer's arrangement).
pub fn arrange_loose(l: &mut MonitorLayout, g: &Grid, order: &[ItemKey]) -> bool {
    let keys: Vec<ItemKey> = order.iter().filter(|k| l.loose.contains_key(*k)).cloned().collect();
    if keys.is_empty() {
        return false;
    }
    let before = l.loose.clone();
    for k in &keys {
        l.loose.remove(k);
        l.homes.remove(k);
    }
    let mut taken = occupied(l);
    let mut cursor = 0;
    for k in keys {
        let c = free_cell(l, g, cursor, &taken).or_else(|| free_cell(l, g, 0, &taken)).unwrap_or(Cell { col: g.cols - 1, row: g.rows - 1 });
        cursor = g.index_of(c) + 1;
        taken.insert(c);
        l.loose.insert(k, c);
    }
    l.loose != before
}

/// Move items into a box's active tab at `index` (None = append), keeping their order.
pub fn move_to_box(l: &mut MonitorLayout, keys: &[ItemKey], box_id: u32, index: Option<usize>) -> bool {
    let Some(tab) = l.boxes.iter().find(|b| b.id == box_id).map(|b| b.active_tab) else { return false };
    move_to_tab(l, keys, box_id, tab, index)
}

/// Move items into tab `tab` of a box at `index` (None = append), keeping their order.
pub fn move_to_tab(l: &mut MonitorLayout, keys: &[ItemKey], box_id: u32, tab: usize, index: Option<usize>) -> bool {
    let Some(bi) = l.boxes.iter().position(|b| b.id == box_id) else { return false };
    // A folder box shows a folder: desktop items never go into it as layout.
    if l.boxes[bi].tabs.is_empty() || l.boxes[bi].is_folder() {
        return false;
    }
    // Adjust the insertion index for items removed before it in the same tab.
    let tab_ix = tab.min(l.boxes[bi].tabs.len() - 1);
    let mut idx = index;
    if let Some(i) = idx {
        let before = l.boxes[bi].tabs[tab_ix].items.iter().take(i).filter(|k| keys.contains(k)).count();
        idx = Some(i - before);
    }
    remove_everywhere(l, keys);
    let tab = &mut l.boxes[bi].tabs[tab_ix];
    let at = idx.unwrap_or(tab.items.len()).min(tab.items.len());
    for (n, k) in keys.iter().enumerate() {
        tab.items.insert(at + n, k.clone());
    }
    true
}

/// Only boxes that followed the previous default inherit edits. Keep parked
/// pages shared unless at least one of their boxes needs updating.
pub fn replace_default_style(l: &mut MonitorLayout, old: &BoxStyle, new: &BoxStyle) {
    let update = |boxes: &mut [BoxModel]| {
        for settings in boxes.iter_mut().flat_map(BoxModel::all_settings_mut).filter(|s| &s.style == old) {
            settings.style = new.clone();
        }
    };
    update(&mut l.boxes);
    for page in l.parked.values_mut().filter(|p| p.boxes.iter().any(|b| &b.base.style == old || b.tabs.iter().any(|t| t.settings.as_ref().is_some_and(|s| &s.style == old)))) {
        update(&mut std::sync::Arc::make_mut(page).boxes);
    }
}

pub fn create_box(l: &mut MonitorLayout, rect: Rect, title: &str, style: BoxStyle) -> u32 {
    let id = alloc_id(l);
    let tab = alloc_id(l);
    l.boxes.push(BoxModel {
        id,
        rect,
        base: BoxSettings { style, ..Default::default() },
        tabs: vec![Tab::new(tab, title)],
        active_tab: 0,
        folder: String::new(),
        folder_at: String::new(),
    });
    id
}

/// A folder box showing `folder` (its files stay where they are).
pub fn create_folder_box(l: &mut MonitorLayout, rect: Rect, title: &str, style: BoxStyle, folder: &str) -> u32 {
    let id = create_box(l, rect, title, style);
    if let Some(b) = l.boxes.iter_mut().find(|b| b.id == id) {
        b.folder = folder.to_string();
        b.set_tab_folder(0, folder, "");
    }
    id
}

/// Delete a box; its items return to the grid (files are never touched).
pub fn delete_box(l: &mut MonitorLayout, box_id: u32, g: &Grid) -> bool {
    let Some(bi) = l.boxes.iter().position(|b| b.id == box_id) else { return false };
    let b = l.boxes.remove(bi);
    // A folder box's items are in its folder, not on the desktop.
    if b.is_folder() {
        return true;
    }
    let keys: Vec<ItemKey> = b.tabs.into_iter().flat_map(|t| t.items).collect();
    let mut taken = occupied(l);
    let mut cursor = 0;
    let last = Cell { col: (g.cols - 1).max(0), row: (g.rows - 1).max(0) };
    for k in keys {
        let c = free_cell(l, g, cursor, &taken).unwrap_or(last);
        cursor = g.index_of(c) + 1;
        taken.insert(c);
        l.loose.insert(k, c);
    }
    true
}

/// Combine `src` into `dst` as tabs (a tab pair from two boxes). `src` disappears.
pub fn combine(l: &mut MonitorLayout, src: u32, dst: u32) -> bool {
    if src == dst || !same_kind(l, src, dst) {
        return false;
    }
    for b in l.boxes.iter_mut().filter(|b| b.id == src || b.id == dst) {
        b.own_folders();
    }
    let Some(si) = l.boxes.iter().position(|b| b.id == src) else { return false };
    if !l.boxes.iter().any(|b| b.id == dst) {
        return false;
    }
    let s = l.boxes.remove(si);
    let d = l.boxes.iter_mut().find(|b| b.id == dst).unwrap();
    let first_new = d.tabs.len();
    d.tabs.extend(s.tabs.into_iter().map(|mut tab| {
        tab.settings.get_or_insert_with(|| s.base.clone());
        tab
    }));
    d.active_tab = first_new + s.active_tab;
    true
}

/// Both boxes are folder boxes, or neither is (their tabs can be put together).
pub fn same_kind(l: &MonitorLayout, a: u32, b: u32) -> bool {
    let kind = |id: u32| l.boxes.iter().find(|x| x.id == id).map(|x| x.is_folder());
    matches!((kind(a), kind(b)), (Some(x), Some(y)) if x == y)
}

/// A new empty tab at the end of a box, made active. Returns its index. In a folder box it shows
/// the open tab's folder, as a new tab does in File Explorer.
pub fn add_tab(l: &mut MonitorLayout, box_id: u32, title: &str, style: BoxStyle) -> Option<usize> {
    l.boxes.iter().position(|b| b.id == box_id)?;
    let id = alloc_id(l);
    let b = l.boxes.iter_mut().find(|b| b.id == box_id)?;
    let folder = b.is_folder().then(|| b.folder_root().to_string());
    b.own_folders();
    let mut tab = Tab::new(id, title);
    tab.settings = Some(BoxSettings { style, ..Default::default() });
    b.tabs.push(tab);
    b.active_tab = b.tabs.len() - 1;
    if let Some(f) = folder {
        let ti = b.active_tab;
        b.set_tab_folder(ti, &f, "");
    }
    Some(b.active_tab)
}

/// A folder box: a new tab showing `folder` (a folder in it), made active, after the open tab.
pub fn open_in_new_tab(l: &mut MonitorLayout, box_id: u32, folder: &str, style: BoxStyle) -> Option<usize> {
    l.boxes.iter().position(|b| b.id == box_id && b.is_folder())?;
    let id = alloc_id(l);
    let b = l.boxes.iter_mut().find(|b| b.id == box_id)?;
    b.own_folders();
    let (root, title) = (b.folder_root().to_string(), b.title().to_string());
    let at = (b.active_tab + 1).min(b.tabs.len());
    let mut tab = Tab::new(id, &title);
    tab.settings = Some(BoxSettings { style, ..Default::default() });
    b.tabs.insert(at, tab);
    b.active_tab = at;
    b.set_tab_folder(at, &root, folder);
    Some(at)
}

/// Remove a tab; its items return to the grid (files are never touched). The last tab removes
/// the box.
pub fn remove_tab(l: &mut MonitorLayout, box_id: u32, tab_ix: usize, g: &Grid) -> bool {
    let Some(bi) = l.boxes.iter().position(|b| b.id == box_id) else { return false };
    if l.boxes[bi].tabs.len() < 2 {
        return delete_box(l, box_id, g);
    }
    if tab_ix >= l.boxes[bi].tabs.len() {
        return false;
    }
    l.boxes[bi].own_folders();
    let b = &mut l.boxes[bi];
    let t = b.take_tab(tab_ix);
    // A folder box's items are in its folders, not on the desktop.
    if b.is_folder() {
        return true;
    }
    let mut taken = occupied(l);
    let mut cursor = 0;
    let last = Cell { col: (g.cols - 1).max(0), row: (g.rows - 1).max(0) };
    for k in t.items {
        let c = free_cell(l, g, cursor, &taken).unwrap_or(last);
        cursor = g.index_of(c) + 1;
        taken.insert(c);
        l.loose.insert(k, c);
    }
    true
}

/// Reorder: tab `from` goes to index `to` (an index in the list without it). It stays active.
pub fn move_tab(l: &mut MonitorLayout, box_id: u32, from: usize, to: usize) -> bool {
    let Some(b) = l.boxes.iter_mut().find(|b| b.id == box_id) else { return false };
    if from >= b.tabs.len() {
        return false;
    }
    let t = b.tabs.remove(from);
    let to = to.min(b.tabs.len());
    b.tabs.insert(to, t);
    b.active_tab = to;
    from != to
}

/// Move one tab of `src` into `dst` (at the end, made active). A box left without tabs goes.
pub fn move_tab_to_box(l: &mut MonitorLayout, src: u32, tab_ix: usize, dst: u32) -> bool {
    if src == dst || !l.boxes.iter().any(|b| b.id == dst) || !same_kind(l, src, dst) {
        return false;
    }
    let Some(si) = l.boxes.iter().position(|b| b.id == src) else { return false };
    if tab_ix >= l.boxes[si].tabs.len() {
        return false;
    }
    l.boxes[si].own_folders();
    if let Some(d) = l.boxes.iter_mut().find(|b| b.id == dst) {
        d.own_folders();
    }
    let t = l.boxes[si].take_tab(tab_ix);
    if l.boxes[si].tabs.is_empty() {
        l.boxes.remove(si);
    }
    let d = l.boxes.iter_mut().find(|b| b.id == dst).unwrap();
    d.tabs.push(t);
    d.active_tab = d.tabs.len() - 1;
    true
}

/// Split a tab out into a new box at `rect`.
pub fn split_tab(l: &mut MonitorLayout, box_id: u32, tab_ix: usize, rect: Rect) -> Option<u32> {
    let bi = l.boxes.iter().position(|b| b.id == box_id)?;
    if l.boxes[bi].tabs.len() < 2 || tab_ix >= l.boxes[bi].tabs.len() {
        return None;
    }
    l.boxes[bi].own_folders();
    let b = &mut l.boxes[bi];
    let mut tab = b.take_tab(tab_ix);
    let base = tab.settings.take().expect("detached box carries its settings");
    let folder = if b.is_folder() { tab.folder.clone() } else { String::new() };
    let id = alloc_id(l);
    l.boxes.push(BoxModel {
        id,
        rect,
        base,
        tabs: vec![tab],
        active_tab: 0,
        folder,
        folder_at: String::new(),
    });
    Some(id)
}

pub fn rename_tab(l: &mut MonitorLayout, box_id: u32, tab_ix: usize, title: &str) -> bool {
    match l.boxes.iter_mut().find(|b| b.id == box_id).and_then(|b| b.tabs.get_mut(tab_ix)) {
        Some(t) => {
            t.title = title.to_string();
            true
        }
        None => false,
    }
}

pub fn set_box_rect(l: &mut MonitorLayout, box_id: u32, rect: Rect) -> bool {
    match l.boxes.iter_mut().find(|b| b.id == box_id) {
        Some(b) => {
            b.rect = rect;
            true
        }
        None => false,
    }
}

/// All keys that are placed somewhere (for consistency checks).
pub fn placed_keys(l: &MonitorLayout) -> BTreeSet<ItemKey> {
    let mut s: BTreeSet<ItemKey> = l.loose.keys().cloned().collect();
    for b in &l.boxes {
        for t in &b.tabs {
            s.extend(t.items.iter().cloned());
        }
    }
    s
}

/// A file's identity on its volume (volume serial, file id): the same file after a move or a
/// rename on that volume (and in its Recycle Bin); a file saved under the same name since is
/// another one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FileId(pub u64, pub u128);

/// One file of a file operation: where it was (`from`), where it went (`to`: the new name, the
/// copy, its file in the Recycle Bin; "" if not known), and which file it is where it is now (at
/// `to` while the operation is done, at `from` while it is undone; None: not known, not checked).
/// Undo and redo only touch a file that is still that one.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct FileMove {
    pub from: String,
    pub to: String,
    pub id: Option<FileId>,
}

impl FileMove {
    pub fn new(from: impl Into<String>, to: impl Into<String>, id: Option<FileId>) -> Self {
        FileMove { from: from.into(), to: to.into(), id }
    }
}

/// A file operation Deskboxes did that can be undone, as Explorer's Undo Move / Undo Delete /
/// Undo Rename (paths: full file-system paths).
#[derive(Clone, Debug, PartialEq)]
pub enum FileOp {
    /// Moved into a folder.
    Moved(Vec<FileMove>),
    /// Copied into a folder (`to`: the copy).
    Copied(Vec<FileMove>),
    /// Into the Recycle Bin (`to`: the file in the Recycle Bin).
    Recycled(Vec<FileMove>),
    /// Renamed.
    Renamed(FileMove),
}

impl FileOp {
    pub fn is_empty(&self) -> bool {
        match self {
            FileOp::Moved(v) | FileOp::Copied(v) | FileOp::Recycled(v) => v.is_empty(),
            FileOp::Renamed(_) => false,
        }
    }
}

/// A file operation in the undo history, with where its icons were (so they come back there).
#[derive(Clone, Debug, PartialEq)]
pub struct FileStep {
    pub op: FileOp,
    /// Each icon's page, its place there and its position in a box tab.
    pub places: Vec<(u32, ItemKey, Place, usize)>,
}

enum Entry {
    /// The layout before, what the change was called (for "Undo sorting"), if it has a name, and
    /// what was in the widgets right after it (`keep_edits`).
    Layout(MonitorLayout, Option<&'static str>, Contents),
    Files(FileStep),
}

/// What an undo or redo did: the layout was put back, or a file operation is to be reversed
/// (undo) or done again (redo) by the caller, who reports back with `History::files_done`.
#[derive(Debug)]
pub enum Step {
    Layout,
    Files(FileStep),
}

/// A file step being undone or redone: until its files are done it is on neither stack, and
/// nothing else can be undone or redone.
struct InFlight {
    step: FileStep,
    undoing: bool,
    /// Its place on the undo stack: where an undo that went nowhere goes back, and where a redo
    /// goes (under anything done meanwhile).
    at: usize,
    /// Something new was done meanwhile (the redo stack was cleared).
    superseded: bool,
}

/// What is in the widgets (a note's text, a list's tasks, their settings), by widget.
type Contents = BTreeMap<u32, BTreeMap<String, String>>;

/// The widgets on every page and in the sidebar.
fn all_widgets(l: &MonitorLayout) -> impl Iterator<Item = &Widget> {
    l.widgets.iter().chain(&l.sidebar.widgets).chain(l.parked.values().flat_map(|p| &p.widgets))
}

fn contents(l: &MonitorLayout) -> Contents {
    all_widgets(l).map(|w| (w.id, w.opts.clone())).collect()
}

/// The layout `to` is about to be put back in place of `now`. What was typed or set in a widget
/// since the step (`then`: right after it) is no part of the step, and stays: a note written after
/// a box was moved is not lost with the move.
fn keep_edits(to: &mut MonitorLayout, now: &MonitorLayout, then: &Contents) {
    for w in all_widgets(now) {
        let Some(was) = then.get(&w.id).filter(|was| **was != w.opts) else { continue };
        let t = match to.widgets.iter_mut().chain(&mut to.sidebar.widgets).find(|t| t.id == w.id) {
            Some(t) => Some(t),
            // (Pages not shown are shared until changed.)
            None => to.parked.values_mut().find(|p| p.widgets.iter().any(|t| t.id == w.id)).and_then(|p| std::sync::Arc::make_mut(p).widgets.iter_mut().find(|t| t.id == w.id)),
        };
        let Some(t) = t else { continue };
        for k in was.keys().chain(w.opts.keys()).collect::<BTreeSet<_>>() {
            let (a, b) = (was.get(k), w.opts.get(k));
            if a == b {
                continue;
            }
            let text = |v: Option<&String>| v.map_or("", |v| v.as_str()).to_string();
            let v = if k == "items" { merge_lines(&text(t.opts.get(k)), &text(a), &text(b)) } else { text(b) };
            if v.is_empty() && b.is_none_or(|b| b.is_empty()) {
                t.opts.remove(k);
            } else {
                t.opts.insert(k.clone(), v);
            }
        }
    }
}

/// A list of tasks as it is `now`, with what the step did to it taken back: the lines it took out
/// (in `to`, not in `then`) are back where they were, those it put in are gone.
fn merge_lines(to: &str, then: &str, now: &str) -> String {
    let lines = |s: &str| -> Vec<String> { s.lines().map(String::from).collect() };
    let (to, then, mut v) = (lines(to), lines(then), lines(now));
    let less = |a: &[String], b: &[String]| -> Vec<(usize, String)> {
        let mut b = b.to_vec();
        a.iter().enumerate().filter(|(_, l)| b.iter().position(|x| x == *l).map(|i| b.remove(i)).is_none()).map(|(i, l)| (i, l.clone())).collect()
    };
    for (_, l) in less(&then, &to) {
        if let Some(i) = v.iter().position(|x| *x == l) {
            v.remove(i);
        }
    }
    for (i, l) in less(&to, &then) {
        v.insert(i.min(v.len()), l);
    }
    v.join("\n")
}

/// Undo history: whole-layout snapshots (layouts are small: a few KB for 1,000 items) and file
/// operations, in the order they happened.
#[derive(Default)]
pub struct History {
    undo: Vec<Entry>,
    redo: Vec<Entry>,
    busy: Option<InFlight>,
}

impl History {
    fn push(&mut self, e: Entry) {
        self.undo.push(e);
        if self.undo.len() > 50 {
            self.undo.remove(0);
            // (`at` is a place on the undo stack, for an undo and a redo alike.)
            if let Some(b) = self.busy.as_mut() {
                b.at = b.at.saturating_sub(1);
            }
        }
        self.redo.clear();
        if let Some(b) = self.busy.as_mut() {
            b.superseded = true;
        }
    }
    /// The layout was `before`; it is `now`.
    pub fn record(&mut self, before: MonitorLayout, now: &MonitorLayout) {
        self.push(Entry::Layout(before, None, contents(now)));
    }
    /// Names the change just recorded (`what`: "sorting", "layout", "box"...).
    pub fn label_last(&mut self, what: &'static str) {
        if let Some(Entry::Layout(_, label, _)) = self.undo.last_mut() {
            *label = Some(what);
        }
    }
    /// The name of the next undo (or redo), when it is a named layout change.
    pub fn next_label(&self, undo: bool) -> Option<&'static str> {
        if self.busy.is_some() {
            return None;
        }
        match if undo { self.undo.last() } else { self.redo.last() } {
            Some(Entry::Layout(_, label, _)) => *label,
            _ => None,
        }
    }
    pub fn record_files(&mut self, step: FileStep) {
        self.push(Entry::Files(step));
    }
    /// A file step is being undone or redone.
    pub fn busy(&self) -> bool {
        self.busy.is_some()
    }
    pub fn can_undo(&self) -> bool {
        self.busy.is_none() && !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        self.busy.is_none() && !self.redo.is_empty()
    }
    /// The kind of the next undo / redo: None, Some(None) a layout change, Some(Some(op)) a file
    /// operation (for the menu's "Undo Move" and the like).
    pub fn next_undo(&self) -> Option<Option<&FileOp>> {
        if self.busy.is_some() {
            return None;
        }
        self.undo.last().map(|e| match e {
            Entry::Layout(..) => None,
            Entry::Files(s) => Some(&s.op),
        })
    }
    pub fn next_redo(&self) -> Option<Option<&FileOp>> {
        if self.busy.is_some() {
            return None;
        }
        self.redo.last().map(|e| match e {
            Entry::Layout(..) => None,
            Entry::Files(s) => Some(&s.op),
        })
    }
    pub fn undo(&mut self, current: &mut MonitorLayout) -> Option<Step> {
        if self.busy.is_some() {
            return None;
        }
        match self.undo.pop()? {
            Entry::Layout(mut prev, label, then) => {
                keep_edits(&mut prev, current, &then);
                let then = contents(&prev);
                self.redo.push(Entry::Layout(std::mem::replace(current, prev), label, then));
                Some(Step::Layout)
            }
            Entry::Files(s) => {
                self.busy = Some(InFlight { step: s.clone(), undoing: true, at: self.undo.len(), superseded: false });
                Some(Step::Files(s))
            }
        }
    }
    pub fn redo(&mut self, current: &mut MonitorLayout) -> Option<Step> {
        if self.busy.is_some() {
            return None;
        }
        match self.redo.pop()? {
            Entry::Layout(mut next, label, then) => {
                keep_edits(&mut next, current, &then);
                let then = contents(&next);
                self.undo.push(Entry::Layout(std::mem::replace(current, next), label, then));
                Some(Step::Layout)
            }
            Entry::Files(s) => {
                self.busy = Some(InFlight { step: s.clone(), undoing: false, at: self.undo.len(), superseded: false });
                Some(Step::Files(s))
            }
        }
    }
    /// The file step being undone or redone cannot be, ever: let go of. (Offered again, it kept
    /// every step before it out of reach.)
    pub fn files_gone(&mut self) {
        self.busy = None;
    }
    /// The file step being undone (`undone`) or redone is finished: `op` is what really went
    /// through (only the files that did, with their new names and Recycle Bin files), None if
    /// nothing did. Done, it goes onto the other stack as it came out; not done, back where it
    /// was, so the same undo or redo is offered again.
    pub fn files_done(&mut self, undone: bool, op: Option<FileOp>) {
        let Some(b) = self.busy.take() else { return };
        if b.undoing != undone {
            self.busy = Some(b);
            return;
        }
        let InFlight { mut step, undoing, at, superseded } = b;
        let went = op.filter(|o| !o.is_empty());
        match (went, undoing) {
            (Some(op), true) => {
                // Undone; its redo, unless something new was done meanwhile (that drops redos).
                step.op = op;
                if !superseded {
                    self.redo.push(Entry::Files(step));
                }
            }
            (Some(op), false) => {
                // Redone: undoable again, under anything done meanwhile.
                step.op = op;
                let at = at.min(self.undo.len());
                self.undo.insert(at, Entry::Files(step));
            }
            (None, true) => {
                let at = at.min(self.undo.len());
                self.undo.insert(at, Entry::Files(step));
            }
            (None, false) => {
                if !superseded {
                    self.redo.push(Entry::Files(step));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn keys(n: usize) -> Vec<ItemKey> {
        (0..n).map(|i| ItemKey(format!("p:{i}").into())).collect()
    }
    fn grid() -> Grid {
        Grid::new(Rect::new(0.0, 0.0, 750.0, 500.0), 75.0, 100.0) // 10 x 5
    }

    #[test]
    fn tabs_add_reorder_move_and_remove() {
        let g = grid();
        let mut l = MonitorLayout::default();
        let k = keys(3);
        reconcile(&mut l, &k, &g);
        let a = create_box(&mut l, Rect::new(450.0, 300.0, 150.0, 200.0), "A", BoxStyle::default());
        let b = create_box(&mut l, Rect::new(600.0, 300.0, 150.0, 200.0), "B", BoxStyle::default());
        assert_eq!(add_tab(&mut l, a, "A2", BoxStyle::default()), Some(1));
        move_to_tab(&mut l, &k[..2], a, 1, None);
        move_to_tab(&mut l, &k[2..], a, 0, None);
        let ba = |l: &MonitorLayout| l.boxes.iter().find(|x| x.id == a).cloned().unwrap();
        assert_eq!(ba(&l).tabs[1].items, k[..2].to_vec());
        // reorder: A2 first, and it stays the open tab
        assert!(move_tab(&mut l, a, 1, 0));
        assert_eq!(ba(&l).tabs.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(), ["A2", "A"]);
        assert_eq!(ba(&l).active_tab, 0);
        // a tab moves into another box with its items
        assert!(move_tab_to_box(&mut l, a, 0, b));
        let bb = l.boxes.iter().find(|x| x.id == b).unwrap();
        assert_eq!(bb.tabs.len(), 2);
        assert_eq!(bb.active_tab, 1);
        assert_eq!(bb.tabs[1].items, k[..2].to_vec());
        // removing a tab puts its items back on the grid; the last tab removes the box
        assert!(remove_tab(&mut l, b, 1, &g));
        assert!(k[..2].iter().all(|x| l.loose.contains_key(x)));
        assert!(remove_tab(&mut l, a, 0, &g));
        assert!(l.boxes.iter().all(|x| x.id != a));
        assert!(l.loose.contains_key(&k[2]));
    }

    #[test]
    fn covered_icons_step_aside_together_in_order() {
        let g = grid(); // 10 x 5 cells of 75 x 100
        let k = keys(4);
        let cell = |col, row| Cell { col, row };
        // A tall box over columns 3-4: the icons in them go left (the shorter way), in order.
        let mut l = MonitorLayout::default();
        for (i, c) in [cell(3, 1), cell(4, 1), cell(3, 2), cell(8, 0)].into_iter().enumerate() {
            l.loose.insert(k[i].clone(), c);
        }
        create_box(&mut l, Rect::new(225.0, 0.0, 150.0, 500.0), "B", BoxStyle::default());
        assert!(settle(&mut l, &g));
        assert_eq!((l.loose[&k[0]], l.loose[&k[1]], l.loose[&k[2]], l.loose[&k[3]]), (cell(1, 1), cell(2, 1), cell(2, 2), cell(8, 0)));
        // A flat box over one row: its icons step down a row, side by side as they were.
        let mut l = MonitorLayout::default();
        for (i, c) in [cell(3, 2), cell(4, 2), cell(5, 2)].into_iter().enumerate() {
            l.loose.insert(k[i].clone(), c);
        }
        create_box(&mut l, Rect::new(225.0, 200.0, 225.0, 100.0), "B", BoxStyle::default());
        assert!(settle(&mut l, &g));
        assert_eq!((l.loose[&k[0]], l.loose[&k[1]], l.loose[&k[2]]), (cell(3, 3), cell(4, 3), cell(5, 3)));
    }

    #[test]
    fn a_box_pushes_a_row_of_icons_along_and_they_come_back() {
        let g = grid(); // 10 x 5
        let k = keys(7);
        let cell = |col, row| Cell { col, row };
        // A row along the bottom, k0..k6 in columns 0-6; a box comes down over columns 3-4.
        let mut l = MonitorLayout::default();
        for (i, key) in k.iter().enumerate() {
            l.loose.insert(key.clone(), cell(i as i32, 4));
        }
        let b = create_box(&mut l, Rect::new(225.0, 200.0, 150.0, 300.0), "B", BoxStyle::default());
        assert!(settle(&mut l, &g));
        // Not up out of the row: the row moves along to the right (left would run off the grid).
        let row: Vec<Cell> = k.iter().map(|x| l.loose[x]).collect();
        assert_eq!(row, vec![cell(0, 4), cell(1, 4), cell(2, 4), cell(5, 4), cell(6, 4), cell(7, 4), cell(8, 4)]);
        // The box goes: all back where they were.
        assert!(delete_box(&mut l, b, &g));
        assert!(settle(&mut l, &g));
        let row: Vec<Cell> = k.iter().map(|x| l.loose[x]).collect();
        assert_eq!(row, (0..7).map(|c| cell(c, 4)).collect::<Vec<_>>());
    }

    #[test]
    fn insert_in_a_row_moves_the_rest_of_the_row_along() {
        let g = grid();
        let k = keys(5);
        let cell = |col, row| Cell { col, row };
        let mut l = MonitorLayout::default();
        for i in 0..4 {
            l.loose.insert(k[i].clone(), cell(i as i32, 4));
        }
        l.loose.insert(k[4].clone(), cell(7, 0));
        insert_along(&mut l, &k[4..5], cell(2, 4), (1, 0), &g);
        let got: Vec<Cell> = k.iter().map(|x| l.loose[x]).collect();
        assert_eq!(got, vec![cell(0, 4), cell(1, 4), cell(3, 4), cell(4, 4), cell(2, 4)]);
        // In a column, at the bottom of the grid: the icon there does not wrap to the top of the
        // next column; it takes the nearest free cell.
        let mut l = MonitorLayout::default();
        l.loose.insert(k[0].clone(), cell(3, 3));
        l.loose.insert(k[1].clone(), cell(3, 4));
        insert_along(&mut l, &k[2..3], cell(3, 4), (0, 1), &g);
        assert_eq!(l.loose[&k[2]], cell(3, 4));
        assert_eq!(l.loose[&k[0]], cell(3, 3));
        let c = l.loose[&k[1]];
        assert!((c.col - 3).abs() <= 1 && c.row >= 3, "{c:?}");
    }

    #[test]
    fn insert_between_icons_moves_the_rest_along() {
        let g = grid();
        let mut l = MonitorLayout::default();
        let k = keys(6);
        // a column: k0..k2 at rows 0-2, row 3 free, k3 at row 4; k4 elsewhere; k5 dragged in
        for (i, r) in [0, 1, 2, 4].iter().enumerate() {
            l.loose.insert(k[i].clone(), Cell { col: 0, row: *r });
        }
        l.loose.insert(k[4].clone(), Cell { col: 3, row: 0 });
        l.loose.insert(k[5].clone(), Cell { col: 5, row: 0 });
        insert_in_grid(&mut l, &k[5..6], Cell { col: 0, row: 1 }, &g);
        assert_eq!(l.loose[&k[0]], Cell { col: 0, row: 0 });
        assert_eq!(l.loose[&k[5]], Cell { col: 0, row: 1 });
        assert_eq!(l.loose[&k[1]], Cell { col: 0, row: 2 });
        assert_eq!(l.loose[&k[2]], Cell { col: 0, row: 3 });
        // the gap took the last one: the icon after it stays
        assert_eq!(l.loose[&k[3]], Cell { col: 0, row: 4 });
        assert_eq!(l.loose[&k[4]], Cell { col: 3, row: 0 });
        assert_eq!(l.loose.len(), 6);
    }

    #[test]
    fn a_folder_missing_from_a_listing_keeps_its_icons_places() {
        let (g, k) = (grid(), keys(6));
        let mut l = MonitorLayout::default();
        reconcile(&mut l, &k[..5], &g);
        let b = create_box(&mut l, Rect::new(450.0, 100.0, 150.0, 200.0), "A", BoxStyle::default());
        move_to_box(&mut l, &k[..2], b, None);
        let was = l.clone();
        // Listed: one of the loose icons, and a new one. The rest are in a folder that is away.
        let listed = [k[2].clone(), k[5].clone()];
        let all = with_placed(&l, &listed);
        assert!(reconcile(&mut l, &all, &g));
        assert_eq!(l.boxes, was.boxes);
        assert!(was.loose.iter().all(|(k, c)| l.loose.get(k) == Some(c)));
        assert!(l.loose.contains_key(&k[5]));
        // A listing taken for whole does let go of them.
        assert!(reconcile(&mut l, &listed, &g));
        assert!(l.boxes[0].tabs[0].items.is_empty());
    }

    #[test]
    fn reconcile_places_each_item_once() {
        let mut l = MonitorLayout::default();
        let k = keys(12);
        assert!(reconcile(&mut l, &k, &grid()));
        assert_eq!(l.loose.len(), 12);
        let cells: HashSet<Cell> = l.loose.values().copied().collect();
        assert_eq!(cells.len(), 12);
        assert_eq!(l.loose[&k[0]], Cell { col: 0, row: 0 });
        assert_eq!(l.loose[&k[5]], Cell { col: 1, row: 0 });
        assert!(!reconcile(&mut l, &k, &grid()));
        // removing items forgets them
        assert!(reconcile(&mut l, &k[..3], &grid()));
        assert_eq!(l.loose.len(), 3);
    }

    #[test]
    fn boxes_block_grid_cells_and_hold_items() {
        let g = grid();
        let mut l = MonitorLayout::default();
        let b = create_box(&mut l, Rect::new(0.0, 0.0, 150.0, 200.0), "Dokumenty", BoxStyle::default());
        let k = keys(4);
        reconcile(&mut l, &k, &g);
        for c in l.loose.values() {
            assert!(!g.cell_rect(*c).inflate(-4.0).intersects(&l.boxes[0].rect), "cell {c:?} under the box");
        }
        move_to_box(&mut l, &k[..2], b, None);
        assert_eq!(l.boxes[0].tabs[0].items, k[..2].to_vec());
        assert_eq!(placed_keys(&l).len(), 4);
        assert_eq!(
            place_of(&l, &k[0]),
            Some(Place::Box {
                box_id: b,
                tab: l.boxes[0].tabs[0].id
            })
        );
        // reorder inside the box
        move_to_box(&mut l, &k[1..2], b, Some(0));
        assert_eq!(l.boxes[0].tabs[0].items, vec![k[1].clone(), k[0].clone()]);
        // back to the grid
        move_to_grid(&mut l, &k[..1], Cell { col: 5, row: 2 }, &g);
        assert_eq!(l.loose[&k[0]], Cell { col: 5, row: 2 });
        assert_eq!(placed_keys(&l).len(), 4);
    }

    #[test]
    fn combine_split_delete() {
        let g = grid();
        let mut l = MonitorLayout::default();
        let a = create_box(&mut l, Rect::new(0.0, 0.0, 150.0, 200.0), "A", BoxStyle::default());
        let b = create_box(&mut l, Rect::new(300.0, 0.0, 150.0, 200.0), "B", BoxStyle::default());
        let k = keys(3);
        reconcile(&mut l, &k, &g);
        move_to_box(&mut l, &k[..1], a, None);
        move_to_box(&mut l, &k[1..2], b, None);
        assert!(combine(&mut l, b, a));
        assert_eq!(l.boxes.len(), 1);
        assert_eq!(l.boxes[0].tabs.len(), 2);
        assert_eq!(l.boxes[0].title(), "B");
        let c = split_tab(&mut l, a, 1, Rect::new(400.0, 0.0, 150.0, 200.0)).unwrap();
        assert_eq!(l.boxes.len(), 2);
        assert!(delete_box(&mut l, c, &g));
        assert_eq!(placed_keys(&l).len(), 3);
        assert!(l.loose.contains_key(&k[1]));
    }

    #[test]
    fn grouped_boxes_keep_their_own_settings_through_switch_save_and_detach() {
        let mut l = MonitorLayout::default();
        let r = Rect::new(0.0, 0.0, 260.0, 200.0);
        let projects = create_box(&mut l, r, "Projects", BoxStyle::default());
        let coding = create_box(&mut l, r, "Coding Apps", BoxStyle::default());
        l.boxes[0].style.color = Some(Rgba { r: 255, g: 210, b: 0, a: 255 });
        l.boxes[0].tint = "off".into();
        l.boxes[0].icon_size = 96;
        let original = l.boxes[0].settings_for(0).clone();
        l.boxes[1].style.blur = 13.0;
        l.boxes[1].view = "list".into();
        assert!(combine(&mut l, coding, projects));
        let b = &mut l.boxes[0];
        assert_eq!(b.title(), "Coding Apps");
        assert_eq!(b.style.blur, 13.0);
        b.tint = "#0066FF".into();
        b.blend = "on".into();
        b.az = true;
        b.locks.icons = true;
        b.stay_visible = true;
        b.style.opacity = 0.2;
        let blue = b.settings_for(1).clone();
        b.active_tab = 0;
        assert_eq!(b.title(), "Projects");
        assert_eq!(b.settings_for(0), &original);
        assert_eq!(b.tint, "off");
        b.style.blur = 29.0;
        let l_json = serde_json::to_string(&l).unwrap();
        let mut l: MonitorLayout = serde_json::from_str(&l_json).unwrap();
        assert!(move_tab(&mut l, projects, 1, 0));
        assert_eq!(l.boxes[0].tint, "#0066FF");
        assert_eq!(l.boxes[0].settings_for(0), &blue);
        let other = create_box(&mut l, r, "Other", BoxStyle::default());
        assert!(move_tab_to_box(&mut l, projects, 0, other));
        assert_eq!(l.boxes[0].style.blur, 29.0);
        assert_eq!(l.boxes[0].tint, "off");
        assert_eq!(l.boxes[1].settings_for(1), &blue);
        split_tab(&mut l, other, 1, r).unwrap();
        assert_eq!(l.boxes[1].settings_for(0), &BoxSettings::default());
        assert_eq!(l.boxes[2].settings_for(0), &blue);
        assert_eq!(l.boxes[2].view(), View::List);
        assert_eq!(serde_json::to_value(&l.boxes[2]).unwrap()["tint"], "#0066FF");
    }

    #[test]
    fn blending_is_shared_across_tabs_without_copying_their_colors() {
        let mut l = MonitorLayout::default();
        let r = Rect::default();
        let group = create_box(&mut l, r, "Projects", BoxStyle::default());
        let other = create_box(&mut l, r, "Coding", BoxStyle::default());
        l.boxes[0].set_blending("off");
        l.boxes[1].set_blending("on");
        l.boxes[1].tint = "#0066FF".into();
        assert!(combine(&mut l, other, group));
        assert_eq!(l.boxes[0].blending(), "on");
        assert!(move_tab(&mut l, group, 0, 1));
        assert_eq!(l.boxes[0].blending(), "on");
        let mut l: MonitorLayout = serde_json::from_str(&serde_json::to_string(&l).unwrap()).unwrap();
        split_tab(&mut l, group, 0, r).unwrap();
        assert_eq!(l.boxes[0].blending(), "off");
        assert_eq!(l.boxes[1].blending(), "on");
        assert_eq!(l.boxes[1].tint, "#0066FF");
        assert!(l.boxes[0].tint.is_empty());
    }

    #[test]
    fn shared_blending_edits_and_resets_reach_every_box() {
        let mut l = MonitorLayout::default();
        let id = create_box(&mut l, Rect::default(), "A", BoxStyle::default());
        l.boxes[0].set_blending("off");
        add_tab(&mut l, id, "B", BoxStyle::default()).unwrap();
        assert_eq!(l.boxes[0].blending(), "off");
        l.boxes[0].set_blending("on");
        add_tab(&mut l, id, "C", BoxStyle::default()).unwrap();
        assert_eq!(l.boxes[0].blending(), "on");
        for choice in ["off", "", "on"] {
            let b = &mut l.boxes[0];
            b.set_blending(choice);
            for i in 0..b.tabs.len() {
                b.active_tab = i;
                assert_eq!(b.blending(), choice);
                assert_eq!(b.settings_for(i).blend, choice);
            }
        }
        // (How far, too: one for the group, kept by each box that leaves it.)
        assert_eq!(l.boxes[0].blend_strength(), None);
        l.boxes[0].set_blend_strength(Some(0.4));
        split_tab(&mut l, id, 1, Rect::default()).unwrap();
        assert!(l.boxes.iter().all(|b| b.blending() == "on" && b.blend_strength() == Some(0.4)));
    }

    #[test]
    fn frame_follows_all_members_but_icon_locks_and_detached_boxes_stay_independent() {
        let mut l = MonitorLayout::default();
        let id = create_box(&mut l, Rect::default(), "A", BoxStyle::default());
        let b = &mut l.boxes[0];
        b.set_locks(BoxLocks { position: true, size: true, icons: true, tabs: false });
        b.set_stay_visible(0, true);
        b.toggle_roll_up(false);
        add_tab(&mut l, id, "B", BoxStyle::default()).unwrap();
        let b = &mut l.boxes[0];
        assert!(!b.locks().icons);
        assert!(b.stays_visible() && b.rolls_up(false));
        b.set_locks(BoxLocks { tabs: true, ..b.locks() });
        b.active_tab = 0;
        let mut l: MonitorLayout = serde_json::from_str(&serde_json::to_string(&l).unwrap()).unwrap();
        let b = &mut l.boxes[0];
        assert_eq!(b.locks(), BoxLocks::ALL);
        b.set_locks(BoxLocks { tabs: false, ..b.locks() });
        b.active_tab = 1;
        assert!(!b.locks().tabs);
        assert!(b.locks().position && b.locks().size);
        split_tab(&mut l, id, 1, Rect::default()).unwrap();
        assert!(l.boxes[0].locks().icons && l.boxes[0].stays_visible());
        assert_eq!(l.boxes[1].locks(), BoxLocks::default());
        assert!(!l.boxes[1].stays_visible() && !l.boxes[1].rolls_up(false));
    }

    #[test]
    fn a_sibling_can_clear_shared_settings_even_when_the_old_base_is_locked() {
        let mut l = MonitorLayout::default();
        let id = create_box(&mut l, Rect::default(), "A", BoxStyle::default());
        let other = create_box(&mut l, Rect::default(), "B", BoxStyle::default());
        assert!(combine(&mut l, other, id));
        let b = &mut l.boxes[0];
        b.set_locks(BoxLocks::ALL);
        b.set_stay_visible(1, true);
        b.set_keep_open(1, true);
        b.active_tab = 0;
        assert!(b.keep_open() && !b.rolls_up(true));
        b.toggle_roll_up(true);
        b.set_locks(BoxLocks::default());
        b.set_stay_visible(0, false);
        b.active_tab = 1;
        assert!(b.rolls_up(true) && !b.stays_visible());
        assert_eq!(b.locks(), BoxLocks { icons: true, ..Default::default() });
        b.base.locks = BoxLocks::ALL;
        b.tabs[0].settings = Some(BoxSettings::default());
        assert!(!b.locks().tabs);
    }

    #[test]
    fn new_boxes_use_defaults_and_tab_accents_never_replace_box_colors() {
        let mut l = MonitorLayout::default();
        let style = BoxStyle { blur: 23.0, ..Default::default() };
        let id = create_box(&mut l, Rect::default(), "Projects", style.clone());
        let yellow = Some(Rgba { r: 255, g: 211, b: 14, a: 255 });
        let blue = Some(Rgba { r: 0, g: 102, b: 255, a: 255 });
        let b = &mut l.boxes[0];
        b.tint = "#0066FF".into();
        b.style.blur = 7.0;
        b.tabs[0].color = yellow;
        b.tabs[0].accent_only = false; // Saved before separate accents.
        assert_eq!(b.background(0), yellow);
        b.tabs[0].set_accent(blue);
        assert_eq!(b.background(0), yellow);
        add_tab(&mut l, id, "New box", style.clone()).unwrap();
        let b = &mut l.boxes[0];
        assert_eq!(b.tint, "");
        assert_eq!(b.style, style);
        b.tabs[1].set_accent(yellow);
        assert_eq!(b.background(1), None);
        b.set_background(1, blue);
        assert_eq!(b.background(0), yellow);
        assert_eq!(b.background(1), blue);
        b.apply_style_to_all(&style);
        assert_eq!(b.background(0), None);
        assert_eq!(b.background(1), None);
        assert_eq!(b.tabs[0].color, blue);
        assert_eq!(b.settings_for(0).tint, "#0066FF");
    }

    #[test]
    fn legacy_groups_inherit_once_and_bulk_changes_include_inactive_boxes() {
        let mut l = MonitorLayout::default();
        let id = create_box(&mut l, Rect::new(0.0, 0.0, 260.0, 200.0), "A", BoxStyle::default());
        let b = &mut l.boxes[0];
        b.tint = "box".into();
        b.tabs.push(Tab::new(99, "B"));
        let old = serde_json::to_value(&b).unwrap();
        assert!(old["tabs"][0].get("settings").is_none());
        *b = serde_json::from_value(old).unwrap();
        b.tint = "off".into();
        b.style.blur = 15.0;
        b.active_tab = 1;
        assert_eq!(b.tint, "box");
        b.blend = "on".into();
        b.active_tab = 0;
        assert_eq!(b.blend, "");
        let next = BoxStyle { blur: 45.0, ..Default::default() };
        replace_default_style(&mut l, &BoxStyle::default(), &next);
        assert_eq!(l.boxes[0].style.blur, 15.0);
        assert_eq!(l.boxes[0].settings_for(1).style.blur, 45.0);
        assert!(remove_tab(&mut l, id, 0, &grid()));
        assert_eq!(l.boxes[0].tint, "box");
        assert_eq!(l.boxes[0].blend, "on");
        assert_eq!(l.boxes[0].style, next);
    }

    #[test]
    fn undo_redo() {
        let mut l = MonitorLayout::default();
        let mut h = History::default();
        h.record(l.clone(), &l);
        create_box(&mut l, Rect::new(0.0, 0.0, 10.0, 10.0), "x", BoxStyle::default());
        assert!(h.undo(&mut l).is_some());
        assert!(l.boxes.is_empty());
        assert!(h.redo(&mut l).is_some());
        assert_eq!(l.boxes.len(), 1);
    }

    #[test]
    fn group_drop_keeps_shape() {
        let g = Grid::new(Rect::new(0.0, 0.0, 750.0, 980.0), 75.0, 98.0);
        let mut l = MonitorLayout::default();
        let ks = keys(4);
        reconcile(&mut l, &ks, &g); // p:0..3 at (0,0) (0,1) (0,2) (0,3)
                                    // Move p:0 and p:1 three columns right; p:2 wants (3,0) too: taken, so the nearest free.
        let moves = vec![
            (ks[0].clone(), Cell { col: 3, row: 0 }),
            (ks[1].clone(), Cell { col: 3, row: 1 }),
            (ks[2].clone(), Cell { col: 3, row: 0 }),
        ];
        move_to_grid_at(&mut l, &moves, &g);
        assert_eq!(l.loose[&ks[0]], Cell { col: 3, row: 0 });
        assert_eq!(l.loose[&ks[1]], Cell { col: 3, row: 1 });
        let c2 = l.loose[&ks[2]];
        assert!(c2 != Cell { col: 3, row: 0 } && c2 != Cell { col: 3, row: 1 } && c2 != Cell { col: 0, row: 3 });
        assert!((c2.col - 3).abs() <= 1 && c2.row <= 1, "{c2:?}");
        assert_eq!(l.loose[&ks[3]], Cell { col: 0, row: 3 });
        // Off-grid wants are clamped to the nearest free cell.
        move_to_grid_at(&mut l, &[(ks[3].clone(), Cell { col: 40, row: -2 })], &g);
        assert_eq!(l.loose[&ks[3]], Cell { col: 9, row: 0 });
    }

    #[test]
    fn box_moved_over_icons_pushes_them_out() {
        let g = Grid::new(Rect::new(0.0, 0.0, 750.0, 980.0), 75.0, 98.0);
        let mut l = MonitorLayout::default();
        let ks = keys(3);
        reconcile(&mut l, &ks, &g); // (0,0) (0,1) (0,2)
        create_box(&mut l, Rect::new(0.0, 100.0, 140.0, 190.0), "B", BoxStyle::default());
        assert!(evict_from_boxes(&mut l, &g));
        assert_eq!(l.loose[&ks[0]], Cell { col: 0, row: 0 });
        let cells: HashSet<Cell> = l.loose.values().copied().collect();
        assert_eq!(cells.len(), 3);
        for c in l.loose.values() {
            assert!(!blocked_by_boxes(&l, &g, *c), "{c:?} still under the box");
        }
        assert!(!evict_from_boxes(&mut l, &g));
    }

    #[test]
    fn box_look_updates_defaults_across_pages_without_overwriting_custom_glass() {
        let mut l = MonitorLayout::default();
        let original = BoxStyle::default();
        let custom = BoxStyle { opacity: 0.75, ..original.clone() };
        let next = BoxStyle { blur: 45.0, opacity: 0.45, ..original.clone() };
        let rect = Rect::new(0.0, 0.0, 250.0, 200.0);
        create_box(&mut l, rect, "A", original.clone());
        create_box(&mut l, rect, "B", custom.clone());
        let first = l.page;
        let other = crate::pages::new_page(&mut l, "", None);
        crate::pages::switch_to(&mut l, other);
        create_box(&mut l, rect, "C", original.clone());
        replace_default_style(&mut l, &original, &next);
        assert_eq!(l.boxes[0].style, next);
        crate::pages::switch_to(&mut l, first);
        assert_eq!(l.boxes[0].style, next);
        assert_eq!(l.boxes[1].style, custom);
    }

    #[test]
    fn ink_and_paper_keep_blur_on_tab_tinted_boxes_and_preserve_custom_blur() {
        let mut settings = Settings::default();
        let mut layout = MonitorLayout::default();
        let rect = Rect::new(0.0, 0.0, 250.0, 200.0);
        let tint = Some(Rgba { r: 160, g: 30, b: 40, a: 255 });
        let custom = BoxStyle { color: tint, blur: 15.0, ..BoxStyle::default() };
        create_box(&mut layout, rect, "A", settings.default_style.clone());
        layout.boxes[0].tabs[0].color = tint;
        create_box(&mut layout, rect, "B", custom.clone());
        for id in ["ink", "paper", "classic"] {
            let old = settings.default_style.clone();
            settings.apply_box_preset(LOOK_PRESETS.iter().find(|p| p.id == id).unwrap());
            replace_default_style(&mut layout, &old, &settings.default_style);
            let inherited = &layout.boxes[0];
            assert_eq!(inherited.style, settings.default_style);
            assert_eq!(inherited.style.material, Material::Mica);
            assert_eq!(inherited.style.blur, 60.0);
            assert!(inherited.style.opacity < 1.0);
            assert_eq!(inherited.tabs[0].color, tint);
            assert_eq!(layout.boxes[1].style, custom);
        }
    }

    #[test]
    fn edge_roll_override_is_local_persistent_and_reversible() {
        let mut l = MonitorLayout::default();
        l.roll = crate::model::RollCtx { edges: true, work: Rect::new(0.0, 0.0, 800.0, 600.0), header: 30.0, title: (12.0, false), keep_out: Rect::default() };
        for y in [0.0, 400.0] {
            create_box(&mut l, Rect::new(50.0, y, 250.0, 200.0), "B", BoxStyle::default());
        }
        for i in 0..2 {
            let title = l.roll.block(&l.boxes[i]);
            assert_eq!(title.y, if i == 0 { 0.0 } else { 570.0 });
            assert_eq!(title.h, 30.0);
            l.boxes[i].toggle_roll_up(true);
            assert_eq!(l.roll.block(&l.boxes[i]), l.boxes[i].rect);
            assert_eq!(l.roll.block(&l.boxes[1 - i]).h, 30.0);
            let mut saved = serde_json::to_value(&l.boxes[i]).unwrap();
            let restored = serde_json::from_value(saved.clone()).unwrap();
            assert_eq!(l.roll.block(&restored), restored.rect);
            saved.as_object_mut().unwrap().remove("edge_roll_disabled");
            assert_eq!(l.roll.block(&serde_json::from_value(saved).unwrap()), title);
            l.boxes[i].toggle_roll_up(true);
            assert_eq!(l.roll.block(&l.boxes[i]), title);
            assert!(!l.boxes[i].rolls_up(false));
        }
        let b = &mut l.boxes[0];
        b.toggle_roll_up(false);
        assert!(b.rolls_up(false));
        b.toggle_roll_up(true);
        assert!(!b.rolls_up(true));
    }

    #[test]
    fn icons_may_sit_where_a_box_rolls_down() {
        let work = Rect::new(0.0, 0.0, 750.0, 980.0);
        let g = Grid::new(work, 75.0, 98.0);
        let mut l = MonitorLayout::default();
        l.roll = crate::model::RollCtx { edges: true, work, header: 30.0, title: (12.0, false), keep_out: Rect::default() };
        let ks = keys(1);
        reconcile(&mut l, &ks, &g);
        // Docked at the top: only its title bar (row 0) is kept clear.
        create_box(&mut l, Rect::new(300.0, 0.0, 140.0, 300.0), "B", BoxStyle::default());
        move_to_grid_at(&mut l, &[(ks[0].clone(), Cell { col: 4, row: 1 })], &g);
        assert!(!evict_from_boxes(&mut l, &g));
        assert_eq!(l.loose[&ks[0]], Cell { col: 4, row: 1 });
        // Roll-up turned off: the icon makes way for the open box.
        l.roll.edges = false;
        assert!(evict_from_boxes(&mut l, &g));
        let c = l.loose[&ks[0]];
        assert!(!blocked_by_boxes(&l, &g, c), "{c:?} still under the box");
    }

    #[test]
    fn a_pinned_sidebar_moves_boxes_widgets_and_icons_out_of_its_way() {
        let work = Rect::new(0.0, 0.0, 750.0, 980.0);
        let g = Grid::new(work, 75.0, 98.0);
        let mut l = MonitorLayout::default();
        let ks = keys(2);
        reconcile(&mut l, &ks, &g);
        // An icon in the last column, a box and a widget at the right edge.
        move_to_grid_at(&mut l, &[(ks[0].clone(), Cell { col: 9, row: 3 })], &g);
        let b = create_box(&mut l, Rect::new(560.0, 100.0, 180.0, 200.0), "B", BoxStyle::default());
        l.widgets.push(Widget { id: 900, kind: "clock".into(), rect: Rect::new(600.0, 500.0, 140.0, 100.0), ..Default::default() });
        let strip = Rect::new(750.0 - 220.0, 0.0, 220.0, 980.0);
        l.roll.keep_out = strip;
        assert!(make_room(&mut l, strip, work, &g));
        let br = l.boxes.iter().find(|x| x.id == b).unwrap().rect;
        assert!(!br.intersects(&strip), "box {br:?} still under it");
        assert_eq!((br.y, br.w, br.h), (100.0, 180.0, 200.0), "the box only moves across");
        assert!(!l.widgets[0].rect.intersects(&strip));
        let c = l.loose[&ks[0]];
        assert!(!g.cell_rect(c).inflate(-4.0).intersects(&strip), "{c:?} still under it");
        // Gone again: the icon goes back to its cell.
        l.roll.keep_out = Rect::default();
        assert!(settle(&mut l, &g));
        assert_eq!(l.loose[&ks[0]], Cell { col: 9, row: 3 });
        // Nothing under it: nothing moves.
        l.roll.keep_out = strip;
        assert!(make_room(&mut l, strip, work, &g));
        assert!(!make_room(&mut l, strip, work, &g));
    }

    #[test]
    fn pushed_icons_go_back_when_the_box_leaves() {
        let g = Grid::new(Rect::new(0.0, 0.0, 750.0, 980.0), 75.0, 98.0);
        let mut l = MonitorLayout::default();
        let ks = keys(3);
        reconcile(&mut l, &ks, &g); // (0,0) (0,1) (0,2)
        let b = create_box(&mut l, Rect::new(300.0, 0.0, 140.0, 190.0), "B", BoxStyle::default());
        assert!(!settle(&mut l, &g));
        // the box moves over the first column: its icons push the column down and they all
        // remember their cells (the one pushed along too)
        set_box_rect(&mut l, b, Rect::new(0.0, 0.0, 70.0, 190.0));
        assert!(settle(&mut l, &g));
        assert_eq!(l.homes.len(), 3);
        assert_eq!(l.loose[&ks[2]], Cell { col: 0, row: 4 });
        assert_ne!(l.loose[&ks[0]], Cell { col: 0, row: 0 });
        // it moves away again: they go back
        set_box_rect(&mut l, b, Rect::new(300.0, 0.0, 140.0, 190.0));
        assert!(settle(&mut l, &g));
        assert_eq!(l.loose[&ks[0]], Cell { col: 0, row: 0 });
        assert_eq!(l.loose[&ks[1]], Cell { col: 0, row: 1 });
        assert_eq!(l.loose[&ks[2]], Cell { col: 0, row: 2 });
        assert!(l.homes.is_empty());
        // an icon the user moves in between forgets its old cell
        set_box_rect(&mut l, b, Rect::new(0.0, 0.0, 70.0, 190.0));
        settle(&mut l, &g);
        move_to_grid_at(&mut l, &[(ks[0].clone(), Cell { col: 5, row: 5 })], &g);
        set_box_rect(&mut l, b, Rect::new(300.0, 0.0, 140.0, 190.0));
        settle(&mut l, &g);
        assert_eq!(l.loose[&ks[0]], Cell { col: 5, row: 5 });
        assert_eq!(l.loose[&ks[1]], Cell { col: 0, row: 1 });
    }

    #[test]
    fn arrange_fills_columns_around_boxes() {
        let g = grid(); // 10 x 5
        let mut l = MonitorLayout::default();
        let ks = keys(4);
        reconcile(&mut l, &ks, &g);
        create_box(&mut l, Rect::new(0.0, 0.0, 70.0, 190.0), "B", BoxStyle::default()); // covers (0,0) (0,1)
        let rev: Vec<ItemKey> = ks.iter().rev().cloned().collect();
        assert!(arrange_loose(&mut l, &g, &rev));
        assert_eq!(l.loose[&ks[3]], Cell { col: 0, row: 2 });
        assert_eq!(l.loose[&ks[2]], Cell { col: 0, row: 3 });
        assert_eq!(l.loose[&ks[0]], Cell { col: 1, row: 0 });
    }

    fn with_note(l: &mut MonitorLayout, id: u32, k: &str, v: &str) {
        let page = l.parked.values_mut().find(|p| p.widgets.iter().any(|w| w.id == id));
        let w = match page {
            Some(p) => std::sync::Arc::make_mut(p).widgets.iter_mut().find(|w| w.id == id),
            None => l.widget_mut(id),
        };
        w.unwrap().opts.insert(k.into(), v.into());
    }

    #[test]
    fn undo_keeps_what_was_typed_since() {
        let widget = |id| Widget { id, kind: "notes".into(), ..Default::default() };
        let mut l = MonitorLayout { widgets: vec![widget(900)], ..Default::default() };
        l.sidebar.widgets.push(widget(901));
        let b = create_box(&mut l, Rect::new(0.0, 0.0, 100.0, 100.0), "x", BoxStyle::default());
        let text = |l: &MonitorLayout, id| all_widgets(l).find(|w| w.id == id).map(|w| w.opt("note").to_string()).unwrap();
        with_note(&mut l, 900, "note", "first");
        let mut h = History::default();
        // A box is moved, then notes are written: the move goes back, the notes stay.
        let before = l.clone();
        set_box_rect(&mut l, b, Rect::new(300.0, 0.0, 100.0, 100.0));
        h.record(before, &l);
        with_note(&mut l, 900, "note", "first, and more");
        with_note(&mut l, 901, "note", "new");
        h.undo(&mut l);
        assert_eq!((l.boxes[0].rect.x, text(&l, 900), text(&l, 901)), (0.0, "first, and more".into(), "new".into()));
        // And on the way forward.
        with_note(&mut l, 900, "note", "third");
        h.redo(&mut l);
        assert_eq!((l.boxes[0].rect.x, text(&l, 900), text(&l, 901)), (300.0, "third".into(), "new".into()));
        // On a page that is not shown.
        let p2 = crate::pages::new_page(&mut l, "", None);
        crate::pages::switch_to(&mut l, p2);
        with_note(&mut l, 900, "note", "from afar");
        h.undo(&mut l);
        assert_eq!(text(&l, 900), "from afar");
        // A widget taken away comes back with its text.
        let before = l.clone();
        l.remove_widget(901);
        h.record(before, &l);
        h.undo(&mut l);
        assert_eq!(text(&l, 901), "new");
    }

    #[test]
    fn undo_gives_tasks_back_among_those_added_since() {
        let mut l = MonitorLayout { widgets: vec![Widget { id: 900, kind: "todo".into(), ..Default::default() }], ..Default::default() };
        with_note(&mut l, 900, "items", "1\ta\n0\tb\n1\tc");
        let mut h = History::default();
        let before = l.clone();
        with_note(&mut l, 900, "items", "0\tb");
        h.record(before, &l);
        with_note(&mut l, 900, "items", "1\tb\n0\tnew");
        h.undo(&mut l);
        assert_eq!(l.widgets[0].opt("items"), "1\ta\n1\tb\n1\tc\n0\tnew");
        h.redo(&mut l);
        assert_eq!(l.widgets[0].opt("items"), "1\tb\n0\tnew");
        // Nothing done since: exactly as it was.
        h.undo(&mut l);
        assert_eq!(l.widgets[0].opt("items"), "1\ta\n1\tb\n1\tc\n0\tnew");
    }

    #[test]
    fn undo_steps_share_the_pages_they_did_not_change() {
        let g = grid();
        let mut l = MonitorLayout::default();
        let k = keys(3);
        reconcile(&mut l, &k, &g);
        let p2 = crate::pages::new_page(&mut l, "", None);
        crate::pages::move_items_to_page(&mut l, &k[1..], p2, &g);
        let mut h = History::default();
        h.record(l.clone(), &l);
        // A change on the page shown; the reconcile that follows a scan finds nothing gone there.
        create_box(&mut l, Rect::new(0.0, 0.0, 100.0, 100.0), "x", BoxStyle::default());
        assert!(!reconcile(&mut l, &k, &g));
        let Some(Entry::Layout(before, ..)) = h.undo.last() else { panic!() };
        assert!(std::sync::Arc::ptr_eq(&before.parked[&p2], &l.parked[&p2]));
        assert!(std::sync::Arc::ptr_eq(&before.loose.keys().next().unwrap().0, &l.loose.keys().next().unwrap().0));
        // An item there gone: that page is copied, the undo step keeps it as it was.
        reconcile(&mut l, &k[..2], &g);
        let Some(Entry::Layout(before, ..)) = h.undo.last() else { panic!() };
        assert!(!std::sync::Arc::ptr_eq(&before.parked[&p2], &l.parked[&p2]));
        assert_eq!(before.parked[&p2].loose.len(), 2);
        assert_eq!(l.parked[&p2].loose.len(), 1);
        assert!(h.undo(&mut l).is_some());
        assert_eq!(l.parked[&p2].loose.len(), 2);
        assert!(l.boxes.is_empty());
    }

    #[test]
    fn off_grid_icons_on_other_pages_come_back() {
        let g = grid(); // 10 x 5
        let mut l = MonitorLayout::default();
        let k = keys(2);
        reconcile(&mut l, &k, &g);
        let p2 = crate::pages::new_page(&mut l, "", None);
        crate::pages::move_items_to_page(&mut l, &k[1..], p2, &g);
        crate::pages::with_page(&mut l, p2, |l| {
            l.loose.insert(k[1].clone(), Cell { col: 4, row: 0 });
        });
        // The grid shrinks to two columns; the first page is the one reconciled.
        let small = Grid::new(Rect::new(0.0, 0.0, 150.0, 500.0), 75.0, 100.0);
        reconcile(&mut l, &k, &small);
        let c = l.parked[&p2].loose[&k[1]];
        assert!(c.col < small.cols && c.row < small.rows, "{c:?}");
    }

    fn recycled(paths: &[(&str, &str)]) -> FileOp {
        FileOp::Recycled(paths.iter().map(|(a, b)| FileMove::new(*a, *b, None)).collect())
    }

    fn step(op: FileOp) -> FileStep {
        FileStep { op, places: vec![] }
    }

    #[test]
    fn failed_file_undo_stays_undoable() {
        let mut h = History::default();
        let mut l = MonitorLayout::default();
        h.record_files(step(recycled(&[("C:\\d\\a.txt", "C:\\$R1")])));
        assert!(matches!(h.undo(&mut l), Some(Step::Files(_))));
        // In flight: nothing else until it is done.
        assert!(!h.can_undo() && !h.can_redo());
        assert!(h.undo(&mut l).is_none());
        h.files_done(true, None);
        assert!(h.can_undo());
        assert!(!h.can_redo(), "nothing was restored: no Redo Delete");
        // An empty result counts as nothing.
        h.undo(&mut l);
        h.files_done(true, Some(FileOp::Recycled(vec![])));
        assert!(h.can_undo() && !h.can_redo());
    }

    #[test]
    fn an_undo_that_never_can_be_makes_way_for_the_one_before() {
        let mut h = History::default();
        let mut l = MonitorLayout::default();
        h.record(l.clone(), &l);
        h.record_files(step(recycled(&[("C:\\d\\a.txt", "C:\\$R1")])));
        assert!(matches!(h.undo(&mut l), Some(Step::Files(_))));
        h.files_gone();
        assert!(h.can_undo() && !h.can_redo());
        assert!(matches!(h.undo(&mut l), Some(Step::Layout)));
    }

    #[test]
    fn partial_file_undo_redoes_only_what_came_back() {
        let mut h = History::default();
        let mut l = MonitorLayout::default();
        h.record_files(step(recycled(&[("C:\\d\\a.txt", "C:\\$Ra"), ("C:\\d\\b.txt", "C:\\$Rb")])));
        h.undo(&mut l);
        h.files_done(true, Some(recycled(&[("C:\\d\\b.txt", "")])));
        assert_eq!(h.next_redo(), Some(Some(&recycled(&[("C:\\d\\b.txt", "")]))));
        // Redone: the new bin file is what the next undo restores.
        h.redo(&mut l);
        h.files_done(false, Some(recycled(&[("C:\\d\\b.txt", "C:\\$Rb2")])));
        assert_eq!(h.next_undo(), Some(Some(&recycled(&[("C:\\d\\b.txt", "C:\\$Rb2")]))));
        assert!(!h.can_redo());
    }

    #[test]
    fn file_steps_are_done_one_at_a_time() {
        let mut h = History::default();
        let mut l = MonitorLayout::default();
        h.record_files(step(recycled(&[("C:\\d\\a.txt", "C:\\$Ra")])));
        h.record_files(step(recycled(&[("C:\\d\\b.txt", "C:\\$Rb")])));
        h.undo(&mut l);
        h.undo(&mut l); // refused while the first is in flight
        h.files_done(true, Some(recycled(&[("C:\\d\\b.txt", "")])));
        h.undo(&mut l);
        h.files_done(true, Some(recycled(&[("C:\\d\\a.txt", "")])));
        h.redo(&mut l);
        h.files_done(false, Some(recycled(&[("C:\\d\\a.txt", "C:\\$Ra2")])));
        h.redo(&mut l);
        h.files_done(false, Some(recycled(&[("C:\\d\\b.txt", "C:\\$Rb2")])));
        // Each entry kept its own new bin file.
        let Some(Step::Files(s)) = h.undo(&mut l) else { panic!("a file step") };
        assert_eq!(s.op, recycled(&[("C:\\d\\b.txt", "C:\\$Rb2")]));
        h.files_done(true, Some(recycled(&[("C:\\d\\b.txt", "")])));
        let Some(Step::Files(s)) = h.undo(&mut l) else { panic!("a file step") };
        assert_eq!(s.op, recycled(&[("C:\\d\\a.txt", "C:\\$Ra2")]));
    }

    #[test]
    fn new_change_during_a_file_undo_drops_its_redo() {
        let mut h = History::default();
        let mut l = MonitorLayout::default();
        h.record_files(step(recycled(&[("C:\\d\\a.txt", "C:\\$Ra")])));
        h.undo(&mut l);
        h.record(l.clone(), &l);
        h.files_done(true, Some(recycled(&[("C:\\d\\a.txt", "")])));
        assert!(!h.can_redo());
        assert_eq!(h.next_undo(), Some(None));
    }

    /// The ring walk finds what walking every cell of each square found.
    #[test]
    fn nearest_free_matches_the_full_square_walk() {
        fn reference(l: &MonitorLayout, g: &Grid, want: Cell, taken: &HashSet<Cell>) -> Option<Cell> {
            let want = Cell { col: want.col.clamp(0, g.cols - 1), row: want.row.clamp(0, g.rows - 1) };
            for ring in 0..=g.cols.max(g.rows) {
                let mut best: Option<(f32, Cell)> = None;
                for col in (want.col - ring)..=(want.col + ring) {
                    for row in (want.row - ring)..=(want.row + ring) {
                        if (col - want.col).abs() != ring && (row - want.row).abs() != ring {
                            continue;
                        }
                        if col < 0 || row < 0 || col >= g.cols || row >= g.rows {
                            continue;
                        }
                        let c = Cell { col, row };
                        if taken.contains(&c) || blocked_by_boxes(l, g, c) {
                            continue;
                        }
                        let (dx, dy) = ((col - want.col) as f32 * g.cell_w, (row - want.row) as f32 * g.cell_h);
                        let d = dx * dx + dy * dy;
                        if best.map(|(bd, _)| d < bd).unwrap_or(true) {
                            best = Some((d, c));
                        }
                    }
                }
                if let Some((_, c)) = best {
                    return Some(c);
                }
            }
            None
        }
        let mut seed = 12345u64;
        let mut rnd = |n: i32| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((seed >> 33) % n as u64) as i32
        };
        for (w, h) in [(10.0, 5.0), (3.0, 12.0), (7.0, 7.0), (1.0, 1.0)] {
            let g = Grid::new(Rect::new(0.0, 0.0, 75.0 * w, 100.0 * h), 75.0, 100.0);
            let mut l = MonitorLayout::default();
            if w > 3.0 {
                create_box(&mut l, Rect::new(150.0, 100.0, 150.0, 200.0), "B", BoxStyle::default());
            }
            for fill in [0, 30, 70, 95, 100] {
                let mut taken = HashSet::new();
                for col in 0..g.cols {
                    for row in 0..g.rows {
                        if rnd(100) < fill {
                            taken.insert(Cell { col, row });
                        }
                    }
                }
                for _ in 0..40 {
                    let want = Cell { col: rnd(g.cols + 4) - 2, row: rnd(g.rows + 4) - 2 };
                    assert_eq!(nearest_free(&l, &g, want, &taken), reference(&l, &g, want, &taken), "{w}x{h} {fill}% {want:?}");
                }
            }
        }
    }
}
