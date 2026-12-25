//! Lining up what is dragged (a box, a widget, the search field, a widget carried out of the
//! gallery) with the screen and with everything else on the page, and the lines that show to
//! what. The one place for it: all of them snap alike.

use crate::geom::*;

/// How close (DIPs) a line catches what is dragged.
pub const REACH: f32 = 8.0;
/// And how far it has to be taken from the line it is on to come off it. (Dragged back and forth
/// at the catching distance it caught and let go at once, by turns.)
pub const HOLD: f32 = 16.0;
/// Another line takes it from the one it is on only when closer by this much.
const KEEP: f32 = 3.0;
/// The gap kept from the screen's edges and beside other things.
pub const GAP: f32 = 16.0;
/// Two lines this close are the same one (places are rounded to whole pixels).
const SAME: f32 = 0.75;

/// A line something is on, for drawing while it is dragged: x of a vertical one, y of a
/// horizontal one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Guide {
    V(f32),
    H(f32),
}

/// What there is to line up with.
#[derive(Clone, Debug, Default)]
pub struct Scene {
    /// Where the thing may go.
    pub bounds: Rect,
    /// Whether it may sit right against the edges of `bounds` (else only a gap from them).
    pub flush: bool,
    /// The whole screen's work area: its middle is what "the middle" is, beside a sidebar too.
    pub screen: Rect,
    /// The other things on the page, as they are seen.
    pub others: Vec<Rect>,
    /// The icon grid (boxes): it catches as the others do but shows no line. It is so close that
    /// lines would flash all along the way.
    pub grid: Option<Grid>,
    /// Pixels per DIP: a middle is put on whole pixels.
    pub scale: f32,
}

/// One place to go, along one axis.
#[derive(Clone, Copy, Debug)]
struct Stop {
    /// Where the thing's start (left, top) goes.
    to: f32,
    line: f32,
    shown: bool,
}

/// A span along one axis.
type Span = (f32, f32);

impl Scene {
    /// The places a rect could go to along one axis (`x`, or y), given where it is.
    fn stops(&self, r: &Rect, x: bool) -> Vec<Stop> {
        let along = |r: &Rect| -> Span { if x { (r.x, r.w) } else { (r.y, r.h) } };
        let across = |r: &Rect| -> Span { if x { (r.y, r.bottom()) } else { (r.x, r.right()) } };
        let len = along(r).1;
        let px = if self.scale.is_finite() && self.scale > 0.0 { self.scale } else { 1.0 };
        let mut v: Vec<Stop> = vec![];
        let mut start = |line: f32, shown: bool| v.push(Stop { to: line, line, shown });
        let (lo, blen) = along(&self.bounds);
        let hi = lo + blen;
        let (slo, slen) = along(&self.screen);
        let mid = slo + slen / 2.0;
        // Its start on a line.
        start(lo + GAP, true);
        start(mid, true);
        if self.flush {
            start(lo, true);
        }
        let mine = across(r);
        // (Beside it, not above or below: only there is there a gap between the two.)
        let beside = |o: &Rect| {
            let t = across(o);
            mine.0 < t.1 + GAP && t.0 < mine.1 + GAP
        };
        for o in &self.others {
            let (a, l) = along(o);
            start(a, true);
            start(a + l, true);
            if beside(o) {
                start(a + l + GAP, true);
            }
        }
        let grid: Vec<f32> = self.grid.map(|g| {
            let (at, cell, n) = if x { (g.origin.x, g.cell_w, g.cols) } else { (g.origin.y, g.cell_h, g.rows) };
            (0..=n).map(|i| at + i as f32 * cell).collect()
        }).unwrap_or_default();
        for g in &grid {
            start(*g, false);
        }
        // Its end on a line.
        let mut end = |line: f32, shown: bool| v.push(Stop { to: line - len, line, shown });
        end(hi - GAP, true);
        end(mid, true);
        if self.flush {
            end(hi, true);
        }
        for o in &self.others {
            let (a, l) = along(o);
            end(a, true);
            end(a + l, true);
            if beside(o) {
                end(a - GAP, true);
            }
        }
        for g in &grid {
            end(*g, false);
        }
        // Its middle on the screen's, or on another thing's (not one as long as it is: their edges
        // are in line then, and a third line would say it again).
        let middles = self.others.iter().map(along).filter(|o| (o.1 - len).abs() >= SAME).map(|o| o.0 + o.1 / 2.0);
        for m in std::iter::once(mid).chain(middles) {
            v.push(Stop { to: ((m - len / 2.0) * px).round() / px, line: m, shown: true });
        }
        // (Not where it could not stay.)
        v.retain(|s| s.to.is_finite() && s.to >= lo - 0.01 && s.to + len <= hi + 0.01);
        v
    }

    /// Where a rect the pointer took to `raw` goes, and whether a line caught it (each axis).
    /// `held`: where a line held it on the last move. A line that shows comes before the grid.
    pub fn snap(&self, raw: &Rect, held: [Option<f32>; 2]) -> (Rect, [bool; 2]) {
        let axis = |x: bool| -> Option<f32> {
            let (at, held) = if x { (raw.x, held[0]) } else { (raw.y, held[1]) };
            self.stops(raw, x)
                .into_iter()
                .filter_map(|s| {
                    let on = held.is_some_and(|h| (h - s.to).abs() < 0.01);
                    let d = (s.to - at).abs();
                    (d <= if on { HOLD } else { REACH }).then_some((!s.shown, if on { d - KEEP } else { d }, s.to))
                })
                .min_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)))
                .map(|s| s.2)
        };
        let (x, y) = (axis(true), axis(false));
        (Rect::new(x.unwrap_or(raw.x), y.unwrap_or(raw.y), raw.w, raw.h), [x.is_some(), y.is_some()])
    }

    /// The lines `r` is on. Asked where it ended up, so a line never shows for a place it is not
    /// at.
    pub fn guides(&self, r: &Rect) -> Vec<Guide> {
        let axis = |x: bool| {
            let at = if x { r.x } else { r.y };
            let mut lines: Vec<f32> = self.stops(r, x).into_iter().filter(|s| s.shown && (s.to - at).abs() < SAME).map(|s| s.line).collect();
            lines.sort_by(f32::total_cmp);
            lines.dedup_by(|a, b| (*a - *b).abs() < SAME);
            lines
        };
        axis(true).into_iter().map(Guide::V).chain(axis(false).into_iter().map(Guide::H)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene(others: &[Rect]) -> Scene {
        let b = Rect::new(0.0, 0.0, 1000.0, 800.0);
        Scene { bounds: b, flush: true, screen: b, others: others.to_vec(), grid: None, scale: 1.0 }
    }

    const FREE: [Option<f32>; 2] = [None, None];

    #[test]
    fn the_middle_the_edges_and_the_gap_from_them() {
        let s = scene(&[]);
        let (r, on) = s.snap(&Rect::new(397.0, 700.0, 200.0, 34.0), FREE);
        assert_eq!((r.x, on), (400.0, [true, false]));
        assert_eq!(s.guides(&r), [Guide::V(500.0)]);
        // A gap from the bottom.
        let (r, _) = s.snap(&Rect::new(100.0, 752.0, 200.0, 34.0), FREE);
        assert_eq!((r.y, s.guides(&r)), (750.0, vec![Guide::H(784.0)]));
        // Right against an edge, and not where that is not wanted.
        let near = Rect::new(3.0, 300.0, 200.0, 34.0);
        let (r, _) = s.snap(&near, FREE);
        assert_eq!((r.x, s.guides(&r)), (0.0, vec![Guide::V(0.0)]));
        let mut s = s;
        s.flush = false;
        assert_eq!(s.snap(&near, FREE), (near, [false, false]));
        // Its edge at the middle: two side by side share the screen.
        let (r, _) = s.snap(&Rect::new(505.0, 300.0, 300.0, 34.0), FREE);
        assert_eq!((r.x, s.guides(&r)), (500.0, vec![Guide::V(500.0)]));
    }

    #[test]
    fn other_things_edges_middles_and_a_gap_beside_them() {
        let s = scene(&[Rect::new(300.0, 100.0, 150.0, 100.0)]);
        // Left edges in line.
        let (r, _) = s.snap(&Rect::new(305.0, 300.0, 190.0, 34.0), FREE);
        assert_eq!((r.x, s.guides(&r)), (300.0, vec![Guide::V(300.0)]));
        // Middles in line.
        let (r, _) = s.snap(&Rect::new(322.0, 300.0, 100.0, 34.0), FREE);
        assert_eq!((r.x, s.guides(&r)), (325.0, vec![Guide::V(375.0)]));
        // Beside it: touching, or a gap away.
        let (r, _) = s.snap(&Rect::new(452.0, 130.0, 200.0, 34.0), FREE);
        assert_eq!(r.x, 450.0);
        let (r, _) = s.snap(&Rect::new(463.0, 122.0, 200.0, 34.0), FREE);
        assert_eq!((r.x, r.y), (466.0, 122.0));
        // Far below it there is no gap to keep.
        let below = Rect::new(463.0, 600.0, 200.0, 34.0);
        assert_eq!(s.snap(&below, FREE), (below, [false, false]));
    }

    #[test]
    fn nothing_close_nothing_happens() {
        let s = scene(&[]);
        let r = Rect::new(130.0, 330.0, 200.0, 34.0);
        assert_eq!(s.snap(&r, FREE), (r, [false, false]));
        assert!(s.guides(&r).is_empty());
    }

    #[test]
    fn the_same_place_is_on_all_its_lines() {
        let s = scene(&[Rect::new(300.0, 100.0, 200.0, 100.0)]);
        let r = Rect::new(300.0, 330.0, 200.0, 34.0);
        // (Its right edge is the screen's middle as well: that line once. As wide as the other: no
        // line through their middles.)
        assert_eq!(s.guides(&r), [Guide::V(300.0), Guide::V(500.0)]);
    }

    #[test]
    fn the_grid_catches_without_a_line_and_gives_way_to_what_shows_one() {
        let mut s = scene(&[Rect::new(306.0, 100.0, 150.0, 100.0)]);
        s.grid = Some(Grid { origin: Pt { x: 0.0, y: 0.0 }, cell_w: 100.0, cell_h: 100.0, cols: 10, rows: 8 });
        let (r, on) = s.snap(&Rect::new(203.0, 330.0, 47.0, 34.0), FREE);
        assert_eq!((r.x, on, s.guides(&r)), (200.0, [true, false], vec![]));
        // The grid's line (300) is closer than the other thing's (306).
        let (r, _) = s.snap(&Rect::new(301.0, 330.0, 47.0, 34.0), FREE);
        assert_eq!((r.x, s.guides(&r)), (306.0, vec![Guide::V(306.0)]));
    }

    #[test]
    fn a_line_lets_go_only_when_it_is_taken_clearly_away() {
        let s = scene(&[]);
        let on = [Some(400.0), None];
        assert_eq!(s.snap(&Rect::new(386.0, 330.0, 200.0, 34.0), on).0.x, 400.0);
        assert_eq!(s.snap(&Rect::new(386.0, 330.0, 200.0, 34.0), FREE).0.x, 386.0);
        assert_eq!(s.snap(&Rect::new(383.0, 330.0, 200.0, 34.0), on).0.x, 383.0);
        // Between the edge and the gap from it: not back and forth.
        let at = |x: f32, held: Option<f32>| s.snap(&Rect::new(x, 330.0, 200.0, 34.0), [held, None]).0.x;
        assert_eq!((at(7.5, Some(16.0)), at(8.5, Some(0.0))), (16.0, 0.0));
        assert_eq!((at(3.0, Some(16.0)), at(13.0, Some(0.0))), (0.0, 16.0));
    }

    #[test]
    fn never_out_of_bounds_and_always_where_its_lines_say() {
        // (Every place around a page with a few things on it, two sizes and scales.)
        let others = [Rect::new(20.0, 40.0, 252.0, 250.0), Rect::new(610.5, 200.25, 344.0, 164.0), Rect::new(-30.0, 790.0, 90.0, 60.0)];
        for scale in [1.0, 1.25, 1.5] {
            for (w, h) in [(252.0, 251.0), (177.0, 33.0)] {
                let mut s = scene(&others);
                s.scale = scale;
                s.grid = Some(Grid { origin: Pt { x: 4.0, y: 6.0 }, cell_w: 76.0, cell_h: 98.0, cols: 13, rows: 8 });
                let mut held = FREE;
                for i in 0..4000 {
                    let (x, y) = ((i as f32 * 1.7) % (1000.0 - w), (i as f32 * 0.9) % (800.0 - h));
                    let raw = Rect::new(x, y, w, h);
                    let (r, on) = s.snap(&raw, held);
                    assert!((r.x - x).abs() <= HOLD && (r.y - y).abs() <= HOLD);
                    assert!(r.x >= -0.02 && r.y >= -0.02 && r.right() <= 1000.02 && r.bottom() <= 800.02, "{r:?}");
                    assert!(on[0] || r.x == x);
                    assert!(on[1] || r.y == y);
                    held = [on[0].then_some(r.x), on[1].then_some(r.y)];
                }
            }
        }
    }

    #[test]
    fn numbers_that_are_none_do_no_harm() {
        let mut s = scene(&[Rect::new(f32::NAN, 0.0, f32::INFINITY, 10.0)]);
        s.scale = 0.0;
        let (r, _) = s.snap(&Rect::new(100.0, 100.0, 50.0, 50.0), FREE);
        assert!(r.x.is_finite() && r.y.is_finite());
        s.guides(&r);
    }
}
