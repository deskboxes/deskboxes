//! A note and a to-do list, typed into on the desktop.
//!
//! A note is a header (an icon, its title, buttons while pointed at) over its text, formatted
//! (`notefmt`), on plain, sticky-note or lined paper; a long one scrolls. A click opens the
//! rich text box over it (see `edit.rs`); a click on the title renames it. A to-do list is a heading with how many are left, a row per
//! task (a round check box, the task, struck through once done; pointed at, a cross at its end
//! deletes it) and an "Add a task" row; the
//! wheel scrolls a long list. Tasks are kept in the widget's "items" option, one a line
//! (`tasks.rs`). One can be due: typed at its end ("tomorrow 18:00"), or from its menu; Windows
//! then shows a notification, whether the list is in view or not.

use std::rc::Rc;
use std::time::Instant;
use super::motion::{in_view, to_edge, Tween};
use super::edit::EditWhat;
use super::notefmt::{parse, toggle_line, Ink, Parsed};
use super::weather::clock_text;
use deskboxes_core::cal;
use deskboxes_core::tasks::{self, Due, Repeat, Task};
use serde_json::{json, Value};
use super::gfx::{alpha, mix, polyline, seg, Face};
use super::win::{self, Type, BUTTON, EDGE, HEADER, TEXT};
use super::{icons, on, size_of, Look, Part};
use deskboxes_core::Pt;
use crate::app::App;
use crate::scrollbar::{Bar, Track};
use deskboxes_core::{Rect, Widget};
use deskboxes_render::{self as r, rgba, Color, Dc, Paint, Recolored, TextLayout};
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Graphics::DirectWrite::*;

/// Use the same ink in the editor and on the desktop.
pub(super) fn ink_color(ink: Ink, light: bool) -> Color {
    let (r, g, b) = match (ink, light) {
        (Ink::Red, true) => (164, 32, 54),
        (Ink::Amber, true) => (131, 71, 0),
        (Ink::Green, true) => (0, 100, 64),
        (Ink::Blue, true) => (15, 77, 171),
        (Ink::Red, false) => (255, 142, 151),
        (Ink::Amber, false) => (255, 199, 100),
        (Ink::Green, false) => (112, 220, 168),
        (Ink::Blue, false) => (125, 188, 255),
    };
    rgba(r, g, b, 1.0)
}

const PAD: f32 = EDGE;
/// The plus of a list.
fn add_at(w: &Widget, rc: Rect) -> Rect {
    match size_of(w) {
        "m" if super::is_glass(w) => Rect::new(EDGE + 38.0, 19.0, BUTTON, BUTTON),
        "l" if super::is_glass(w) => Rect::new(rc.w - EDGE - 31.0 - 8.0 - BUTTON, 19.0, BUTTON, BUTTON),
        _ => win::head_button_on(rc, 0, super::is_glass(w)),
    }
}

/// Where the tasks of a list begin, from the left and from the top: under its header, or on glass beside its name
/// (medium) or under that (large).
fn list_at(w: &Widget) -> (f32, f32) {
    match size_of(w) {
        "m" if super::is_glass(w) => (110.0, 11.0),
        "l" if super::is_glass(w) => (0.0, 82.0),
        _ => (0.0, HEADER),
    }
}

/// A note's text begins this far under its header.
pub(super) const NOTE_TOP: f32 = 8.0;
const CHANGE_S: f32 = crate::pace::NORMAL;

#[derive(Clone, Copy, PartialEq, Debug)]
struct Count {
    left: usize,
    total: usize,
}

impl Count {
    fn read(items: &str) -> Self {
        let mut count = Self { left: 0, total: 0 };
        for (done, _) in task_lines(items) {
            count.total += 1;
            count.left += usize::from(!done);
        }
        count
    }

    fn progress(self) -> f32 {
        (self.total - self.left) as f32 / self.total.max(1) as f32
    }
}

#[derive(Clone, Copy)]
struct Meter {
    before: Count,
    after: Count,
    fill: Tween,
    badge_start: f32,
}

impl Meter {
    fn badge_phase(self, now: Instant) -> f32 {
        (self.badge_start + self.fill.phase(now)).min(1.0)
    }
}

#[derive(Default)]
pub(super) struct Feedback {
    meter: Option<Meter>,
    checks: std::collections::HashMap<usize, Tween>,
}

impl Feedback {
    fn update(&mut self, before: Count, after: Count, now: Instant) {
        if before == after {
            return;
        }
        if before.total != after.total {
            self.checks.clear();
        }
        let previous = self.meter.filter(|m| m.after == before);
        let start = previous.map_or(before.progress(), |m| m.fill.at(now));
        // A quick undo swaps the digits and reverses the existing slide in place.
        let badge_start = previous.filter(|m| m.before == after).map_or(0.0, |m| 1.0 - m.badge_phase(now));
        self.meter = Some(Meter { before, after, fill: Tween::new(start, after.progress(), now, CHANGE_S), badge_start });
    }

    fn check(&mut self, index: usize, done: bool, now: Instant) {
        self.checks.retain(|_, t| t.phase(now) < 1.0);
        let target = if done { 1.0 } else { 0.0 };
        self.checks.entry(index).and_modify(|v| v.retarget(target, now, CHANGE_S))
            .or_insert_with(|| Tween::new(1.0 - target, target, now, CHANGE_S));
    }
}

enum CheckShape {
    Task,
    Note(f32),
}

impl App {
    pub(super) fn tasks_changing(&mut self, id: u32, items: &str) {
        let Some(w) = self.widget_by_id(id).filter(|w| w.kind == "todo" && self.moves(w)) else { return };
        let before = Count::read(w.opt("items"));
        let after = Count::read(items);
        if before != after {
            self.wid.feedback.entry(id).or_default().update(before, after, crate::beat::now());
            self.anim_start(id, "meter", CHANGE_S);
        }
    }

    fn animate_check(&mut self, id: u32, index: usize, done: bool) {
        if self.widget_by_id(id).is_some_and(|w| self.moves(w)) {
            self.wid.feedback.entry(id).or_default().check(index, done, crate::beat::now());
            self.anim_start(id, "check", CHANGE_S);
        }
    }

    /// A note was written: its check boxes are others now.
    fn finish_edit(&mut self, id: u32, what: EditWhat) {
        if let Some(feedback) = self.wid.feedback.get_mut(&id).filter(|_| what == EditWhat::Note) {
            feedback.checks.clear();
        }
    }

    fn check_amount(&self, id: u32, index: usize, done: bool) -> f32 {
        let target = if done { 1.0 } else { 0.0 };
        self.wid.feedback.get(&id).and_then(|f| f.checks.get(&index))
            .filter(|t| t.to == target).map_or(target, |t| t.at(crate::beat::now()))
    }

    // The outline remains visible as the fill contracts. Both shapes use the
    // same stroke and tick, with a round checkbox for tasks and a square for notes.
    fn paint_check(&self, dc: &Dc, center: (f32, f32), shape: CheckShape, list: Option<Color>, (amount, hot): (f32, f32), look: &Look) -> r::R<()> {
        let (cx, cy) = center;
        let (side, corner) = match shape {
            CheckShape::Task => (20.0, 10.0),
            CheckShape::Note(side) => (side, if look.glass { side * 0.5 } else { 4.0 }),
        };
        let half = side * 0.5;
        if let (Some(c), CheckShape::Task) = (list, shape) {
            // (A ring, and once it is done a dot in it, both in the list's color.)
            let ring = mix(alpha(look.fg, if look.light { 0.30 } else { 0.36 } + 0.2 * hot), c, amount);
            dc.stroke(r::Shape::Circle(cx, cy, half - 0.75), ring, 1.5, None)?;
            if amount > 0.0 {
                dc.fill(r::Shape::Circle(cx, cy, (half - 3.5) * (0.4 + 0.6 * crate::app::ease_out(amount))), alpha(c, c.a * amount))?;
            }
            return Ok(());
        }
        if amount < 1.0 {
            let ring = alpha(mix(win::strong(look.light), look.fg2, hot), 1.0 - amount);
            r::stroke_round(dc, r::rect(cx - half + 0.5, cy - half + 0.5, side - 1.0, side - 1.0), corner - 0.5, ring, 1.0)?;
        }
        if amount > 0.0 {
            let k = 0.5 + 0.5 * crate::app::ease_out(amount);
            let h = half * k;
            r::fill_round(dc, r::rect(cx - h, cy - h, 2.0 * h, 2.0 * h), corner * k, alpha(look.accent, amount * (1.0 - 0.1 * hot)))?;
            let s = side / 17.0 * k;
            let tick = [(cx - 4.0 * s, cy + 0.2 * s), (cx - 1.2 * s, cy + 3.0 * s), (cx + 4.2 * s, cy - 3.0 * s)];
            let g = polyline(&self.gpu.factory, &tick, false)?;
            super::gfx::stroke_c(dc, &g, alpha(look.on_accent, amount * amount), 1.6, &self.shapes()?.round)?;
        }
        Ok(())
    }
}
/// Room at a task's end for the cross that deletes it.
const DEL_W: f32 = 28.0;

/// The room a note's lines leave for the scroll bar, always, or they would wrap anew as it comes: a note
/// from the left ends unevenly there anyway. (`edit`: the editor's lines are as wide.)
pub(super) fn note_bar(w: &Widget) -> f32 {
    if matches!(w.opt("align"), "center" | "right") { 0.0 } else { 8.0 }
}

// Hover and check animations redraw the rows frequently. Filtering, counting and
// painting can all borrow the stored task names. Only edits need owned strings.
fn task_lines(items: &str) -> impl Iterator<Item = (bool, &str)> {
    items.split('\n').filter(|l| !l.trim().is_empty()).map(|l| match l.split_once('\t') {
        Some((d, t)) => (d == "1", t.split('\t').next().unwrap_or(t)),
        None => (false, l),
    })
}

pub fn items(w: &Widget) -> Vec<Task> {
    tasks::read(w.opt("items"))
}

/// The user's clock, in minutes since 1970.
fn wall_minute() -> i64 {
    let n = super::data::now_in("");
    n.day() * 1440 + i64::from(n.h * 60 + n.mi)
}

pub(super) fn task_summary(w: &Widget) -> (usize, bool) {
    let count = Count::read(w.opt("items"));
    (count.left, count.total > count.left)
}

/// The `i`th task if it still has that text, or wherever it is by now.
fn place_of(v: &[Task], i: usize, text: &str) -> Option<usize> {
    if v.get(i).is_some_and(|t| t.text == text) { Some(i) } else { v.iter().position(|t| t.text == text) }
}

/// The list without the task pressed: the `i`th if it still has that text, or wherever it is by
/// now (what was being typed may have taken a task above it out). None: it is gone.
fn without(mut v: Vec<Task>, i: usize, text: &str) -> Option<Vec<Task>> {
    let at = place_of(&v, i, text)?;
    v.remove(at);
    Some(v)
}

/// A task being dragged: which (its place when taken, and its text), the place it would go to
/// among the tasks shown, and where its row is drawn (the pointer's, from the widget's top).
#[derive(Clone)]
pub(super) struct TaskDrag {
    pub from: usize,
    pub text: String,
    pub slot: usize,
    gap: Tween,
    pub y: f32,
    /// Where in its row it was held.
    grab: f32,
}

// Only the surrounding rows ease into place. Drop logic uses the actual slot,
// and the lifted row always stays under the pointer.
fn gap_offset(position: usize, slot: usize, gap: f32) -> f32 {
    let after = if position > slot { 1.0 } else { 0.0 };
    let other = position as f32 - after;
    (other + 1.0 - gap).clamp(0.0, 1.0) - after
}

/// The list with the task at `from` put at `slot` among the `shown` others (the tasks shown,
/// without it; the end: after the last of them). None: it stays where it is.
fn reordered(mut v: Vec<Task>, from: usize, shown: &[usize], slot: usize) -> Option<Vec<Task>> {
    if from >= v.len() {
        return None;
    }
    let others: Vec<usize> = shown.iter().copied().filter(|j| *j != from && *j < v.len()).collect();
    let adj = |j: usize| if j > from { j - 1 } else { j };
    let t = v.remove(from);
    let dest = match others.get(slot) {
        Some(&j) => adj(j),
        None => others.last().map(|&j| adj(j) + 1).unwrap_or(v.len()),
    };
    if dest == from {
        return None;
    }
    v.insert(dest.min(v.len()), t);
    Some(v)
}

/// A sticky note's folded corner.
pub const EAR: f32 = 18.0;
/// A note's header (its title, its buttons).
pub const HEAD_H: f32 = HEADER;

/// Where a note's title begins and how it is written: after its icon, or on glass, which has none, at the edge.
fn note_title_at(w: &Widget) -> (f32, Type) {
    if super::is_glass(w) && paper(w).is_none() && super::bg_of(w) != super::Bg::None { (TEXT + 4.0, Type::Strong) } else if super::is_glass(w) { (EDGE, Type::Strong) } else { (TEXT, Type::Caption) }
}

/// A sticky note's paper, when the note is one.
pub fn paper(w: &Widget) -> Option<Color> {
    if w.kind != "notes" || w.opt("notestyle") != "sticky" {
        return None;
    }
    let (r, g, b) = match w.opt("paper") {
        "pink" => (0xFF, 0xD3, 0xE2),
        "green" => (0xCF, 0xF0, 0xC6),
        "blue" => (0xC9, 0xE4, 0xFF),
        "purple" => (0xE3, 0xD7, 0xFF),
        "orange" => (0xFF, 0xDD, 0xB5),
        _ => (0xFF, 0xEF, 0xA6),
    };
    Some(rgba(r, g, b, 1.0))
}

/// A note laid out: the text shown, what its marks made, its height, its text size.
pub struct NoteLay {
    boxes: Vec<NoteBox>,
    pub l: TextLayout,
    pub p: Parsed,
    pub h: f32,
    pub size: f32,
    /// Lined paper: each line's height (0: as the text's).
    pub pitch: f32,
}

// Positions relative to the top of the text, shared by hit testing and paint.
struct NoteBox {
    line: usize,
    done: bool,
    x: f32,
    y: f32,
    strikes: Vec<DWRITE_HIT_TEST_METRICS>,
}

impl NoteBox {
    fn strike(&self, dc: &Dc, top: f32, amount: f32, ink: Color, view: Rect) -> r::R<()> {
        // Reveal in reading order, including wrapped lines and RTL runs.
        let mut left = self.strikes.iter().map(|h| h.width).sum::<f32>() * amount;
        for h in &self.strikes {
            if left <= 0.0 {
                break;
            }
            let width = left.min(h.width);
            left -= width;
            let y = top + h.top + h.height * 0.5;
            if width > 0.0 && y >= view.y && y <= view.bottom() {
                let x = PAD + h.left + if h.bidiLevel & 1 == 1 { h.width - width } else { 0.0 };
                r::fill_rect(dc, r::rect(x, y - 0.6, width, 1.2), alpha(ink, amount))?;
            }
        }
        Ok(())
    }
}

pub(super) fn line_metrics(l: &TextLayout) -> Vec<DWRITE_LINE_METRICS> {
    unsafe {
        let mut n = 0u32;
        let _ = l.GetLineMetrics(None, &mut n);
        let mut v = vec![DWRITE_LINE_METRICS::default(); n as usize];
        if l.GetLineMetrics(Some(&mut v), &mut n).is_err() {
            return vec![];
        }
        v.truncate(n as usize);
        v
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// A note's own text size (DIPs): Windows' for text.
pub fn note_base_size(_: &Widget) -> f32 {
    14.0
}

/// A note's text size: its "fsize" option (DIPs; "s" and "l" from older settings), else its own.
pub fn note_size(w: &Widget) -> f32 {
    let base = note_base_size(w);
    match w.opt("fsize") {
        "s" => base - 1.5,
        "l" => base + 4.0,
        v => v.parse::<f32>().ok().filter(|s| s.is_finite()).map_or(base, |s| s.clamp(10.0, 28.0)),
    }
}

fn note_weight(w: &Widget) -> i32 {
    match w.opt("weight") {
        "light" => 300,
        "semibold" => 600,
        "bold" => 700,
        _ => 400,
    }
}

fn row_h(w: &Widget) -> f32 {
    let (width, h) = super::dims(w);
    win::row_h(Rect::new(0.0, 0.0, width, h))
}

impl App {
    // ---------------------------------------------------------------- the note

    /// A note laid out `width` wide (kept until its text or look changes).
    fn note_lay(&self, w: &Widget, width: f32) -> Option<Rc<NoteLay>> {
        let text = w.opt("note");
        let size = note_size(w);
        let weight = note_weight(w);
        let fam = self.family(Face::Text);
        let lined = w.opt("notestyle") == "lined";
        let key = format!("{text}|{fam}|{size}|{weight}|{}|{width}|{lined}", w.opt("align"));
        if let Some((k, nl)) = self.wid.note_lays.borrow().get(&w.id) {
            if *k == key {
                return Some(nl.clone());
            }
        }
        let p = parse(text);
        let range = |r: &std::ops::Range<u32>| DWRITE_TEXT_RANGE { startPosition: r.start, length: r.end - r.start };
        let pitch = (size * 1.75).round();
        let l = unsafe {
            let f = HSTRING::from(fam.as_str());
            let tf = self.gpu.dwrite.CreateTextFormat(PCWSTR(f.as_ptr()), None, DWRITE_FONT_WEIGHT(weight), DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, windows::core::w!("")).ok()?;
            // Lined paper: every line the same height, the text sitting on its rule.
            if lined {
                let _ = tf.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, pitch, (pitch * 0.7).round());
            }
            let w16: Vec<u16> = p.shown.encode_utf16().collect();
            let l = self.gpu.dwrite.CreateTextLayout(&w16, &tf, width.max(1.0), 100_000.0).ok()?;
            let _ = l.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
            let _ = l.SetTextAlignment(match w.opt("align") {
                "center" => DWRITE_TEXT_ALIGNMENT_CENTER,
                "right" => DWRITE_TEXT_ALIGNMENT_TRAILING,
                _ => DWRITE_TEXT_ALIGNMENT_LEADING,
            });
            for (r, level) in &p.heads {
                let _ = l.SetFontSize(size * if *level == 1 { super::edit::H1 } else { super::edit::H2 }, range(r));
                let _ = l.SetFontWeight(DWRITE_FONT_WEIGHT(weight.max(600)), range(r));
            }
            for r in &p.bold {
                let _ = l.SetFontWeight(DWRITE_FONT_WEIGHT(weight.max(700)), range(r));
            }
            for r in &p.italic {
                let _ = l.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, range(r));
            }
            for r in p.strike.iter().filter(|r| r.end > r.start) {
                let _ = l.SetStrikethrough(true, range(r));
            }
            l
        };
        let h = r::text_height(&l);
        let boxes = Self::note_boxes(&l, &p, size);
        let nl = Rc::new(NoteLay { l, p, h, size, boxes, pitch: if lined { pitch } else { 0.0 } });
        self.wid.note_lays.borrow_mut().insert(w.id, (key, nl.clone()));
        Some(nl)
    }

    /// Where a note's text goes in `rc`: its layout, the part of the widget it shows through
    /// (under the header), the text's top (scrolled), and how far it scrolls.
    fn note_view(&self, w: &Widget, rc: Rect) -> Option<(Rc<NoteLay>, Rect, f32, f32)> {
        if w.opt("note").trim().is_empty() {
            return None;
        }
        let nl = self.note_lay(w, rc.w - 2.0 * PAD - note_bar(w))?;
        let view = Rect::new(0.0, HEAD_H, rc.w, rc.h - HEAD_H - EDGE / 2.0);
        let max = (nl.h - (view.h - NOTE_TOP - EDGE / 2.0)).max(0.0);
        let off = self.scrolled(w.id, max);
        Some((nl, view, view.y + NOTE_TOP - off, max))
    }

    /// The scroll bar of a note or a list of tasks, where there is more than fits.
    pub(super) fn notes_track(&self, w: &Widget, rc: Rect) -> Option<Track> {
        if self.widget_hidden(w) || self.editing(w.id) == Some(EditWhat::Note) {
            return None;
        }
        let (view, max) = if w.kind == "todo" { (self.todo_view(w), self.todo_max(w.id)) } else { self.note_view(w, rc).map(|v| (v.1, v.3))? };
        win::track(w, rc, false, (view.y, view.h), max, self.scrolled(w.id, max))
    }

    fn paint_notes_bar(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        match self.notes_track(w, rc) {
            Some(t) => self.paint_scroll(dc, &t, self.bar_grown(Bar::Widget(w.id)), look.fg, self.bar_there(w.id, look), 0.0),
            None => Ok(()),
        }
    }

    /// Measure each checkbox and its lines once per text layout, in a single pass.
    fn note_boxes(layout: &TextLayout, parsed: &Parsed, size: f32) -> Vec<NoteBox> {
        if parsed.checks.is_empty() {
            return vec![];
        }
        let lines = line_metrics(layout);
        let mut lines = lines.iter().peekable();
        let (mut ly, mut pos) = (0.0f32, 0u32);
        parsed.checks.iter().filter_map(|c| {
            let (mut x, mut y, mut m) = (0.0f32, 0.0f32, DWRITE_HIT_TEST_METRICS::default());
            unsafe { layout.HitTestTextPosition(c.at, false, &mut x, &mut y, &mut m) }.ok()?;
            while let Some(lm) = lines.next_if(|lm| c.at >= pos + lm.length) {
                pos += lm.length;
                ly += lm.height;
            }
            let base = lines.peek().map_or(y + m.height * 0.78, |lm| ly + lm.baseline);
            let mut strikes = Vec::new();
            if !c.text.is_empty() {
                let mut count = 0;
                let hit = |out: &mut [_], n: &mut u32| unsafe {
                    layout.HitTestTextRange(c.text.start, c.text.end - c.text.start, 0.0, 0.0, Some(out), n)
                };
                strikes.resize(1, Default::default());
                if hit(&mut strikes, &mut count).is_err() {
                    strikes.resize(count as usize, Default::default());
                    if count <= 1 || hit(&mut strikes, &mut count).is_err() {
                        count = 0;
                    }
                }
                strikes.truncate(count as usize);
            }
            Some(NoteBox { line: c.line, done: c.done, x: PAD + x + size * 0.5, y: base - size * 0.34, strikes })
        }).collect()
    }

    /// "Edited 5 min ago", when the note shows when it was last written in.
    /// When it was edited, in as many words as fit in `room`: first "Edited" goes.
    fn note_stamp_in(&self, w: &Widget, room: f32) -> Option<String> {
        let whole = self.note_stamp(w)?;
        let short = whole.strip_prefix(deskboxes_i18n::t(self.lang, deskboxes_i18n::S::WEdited)).map(|s| super::data::cap(s.trim()));
        Some(if self.win_width(&whole, Type::Caption) <= room { whole } else { short.unwrap_or(whole) })
    }

    fn note_stamp(&self, w: &Widget) -> Option<String> {
        if !on(w, "stamp", false) {
            return None;
        }
        let at = w.opt("edited").parse::<i64>().ok()?;
        let ago = (unix_now() - at).max(0);
        let l = self.lang;
        let m = ago / 60;
        let (h, d) = (m / 60, m / (60 * 24));
        Some(match (m, h, d) {
            (0, _, _) => deskboxes_i18n::t(l, deskboxes_i18n::S::WEditedJustNow).to_string(),
            (m, 0, _) => format!("{} {m} {}", deskboxes_i18n::t(l, deskboxes_i18n::S::WEdited), deskboxes_i18n::t(l, deskboxes_i18n::S::WMinAgo)),
            (_, h, 0) => format!("{} {h} {}", deskboxes_i18n::t(l, deskboxes_i18n::S::WEdited), deskboxes_i18n::t(l, deskboxes_i18n::S::WHAgo)),
            (_, _, 1) => deskboxes_i18n::t(l, deskboxes_i18n::S::WEditedYesterday).to_string(),
            (_, _, d) => format!("{} {d} {}", deskboxes_i18n::t(l, deskboxes_i18n::S::WEdited), deskboxes_i18n::t(l, deskboxes_i18n::S::WDaysAgo)),
        })
    }

    /// The header's buttons (shown while pointed at): write in it, copy it.
    fn note_tools(rc: Rect, glass: bool) -> [(Rect, u8, &'static icons::Icon); 2] {
        [(win::head_button_on(rc, 1, glass), 0, &icons::EDIT), (win::head_button_on(rc, 0, glass), 1, &icons::COPY)]
    }

    /// What they are on in the style Glass.
    pub(super) fn note_tray(rc: Rect) -> Rect {
        let [a, b] = Self::note_tools(rc, true);
        win::tray(a.0, b.0)
    }

    /// Where its title is (`Part::Title`), as wide as it takes.
    fn note_title_rect(&self, w: &Widget, rc: Rect) -> Rect {
        let (x, t) = note_title_at(w);
        let room = win::head_button(rc, 1).x - 4.0 - (x - 8.0);
        Rect::new(x - 8.0, (HEAD_H - BUTTON) / 2.0, (self.win_width(self.note_title(w), t) + 16.0).min(room), BUTTON)
    }

    fn note_title<'a>(&self, w: &'a Widget) -> &'a str {
        if w.opt("title").trim().is_empty() { deskboxes_i18n::t(self.lang, deskboxes_i18n::S::WNote) } else { w.opt("title") }
    }

    pub(super) fn paint_note(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        let paper = paper(w);
        let black = rgba(0, 0, 0, 1.0);
        let sh = self.shapes()?;
        // Its header is a strip of its own, as a Sticky Notes window's title bar and the date over the
        // calendar under Windows' clock: the title is not read as part of the note. (While it is
        // written in, the same: `edit::Colors::head`.)
        let (head_x, head_type) = note_title_at(w);
        let strip = match paper {
            Some(p) => Some((mix(p, black, 0.055), None)),
            None if look.bg == super::Bg::None || look.glass => None,
            None => Some((alpha(look.fg, 0.05), Some(alpha(look.fg, 0.08)))),
        };
        // On glass a bar over it, yellow where there is color: a folder and the name, in white.
        let bar = look.glass && paper.is_none() && look.bg != super::Bg::None;
        if bar {
            let at = Rect::new(0.0, 0.0, rc.w, HEAD_H);
            super::gfx::round_clipped(dc, &self.gpu.factory, rc, super::widget_radius(w), || {
                if look.mono {
                    r::fill_rect(dc, super::gfx::rf(at), alpha(look.fg, 0.17))
                } else {
                    let (a, b) = (rgba(0xFC, 0xCC, 0x00, 1.0), rgba(0xF8, 0xB2, 0x00, 1.0));
                    super::gfx::fill_round_b(dc, at, 0.0, &Paint::linear(0.0, 0.0, 0.0, HEAD_H, &[(0.0, a), (1.0, b)]))
                }
            })?;
            let mut x = 8.0;
            while x < rc.w - 6.0 {
                r::fill_rect(dc, r::rect(x, HEAD_H + 4.0, 1.0, 1.0), alpha(look.fg, 0.28))?;
                x += 4.0;
            }
        }
        let on_bar = if bar && !look.mono { rgba(255, 255, 255, 1.0) } else { look.fg };
        if let Some((fill, line)) = strip {
            super::gfx::round_clipped(dc, &self.gpu.factory, rc, super::widget_radius(w), || {
                r::fill_rect(dc, r::rect(0.0, 0.0, rc.w, HEAD_H), fill)?;
                match line {
                    Some(line) => r::fill_rect(dc, r::rect(0.0, HEAD_H - 1.0, rc.w, 1.0), line),
                    None => Ok(()),
                }
            })?;
        }
        // A sticky note's folded corner.
        if let Some(p) = paper {
            let (x, y) = (rc.w - EAR, rc.h - EAR);
            let flap = polyline(&self.gpu.factory, &[(x, rc.h), (x, y + 3.0), (x + 3.0, y), (rc.w, y)], true)?;
            let shade = Paint::linear(x, y, x + EAR * 0.5, y + EAR * 0.5, &[(0.0, mix(p, black, 0.06)), (1.0, mix(p, black, 0.2))]);
            super::gfx::fill(dc, &flap, &shade)?;
            seg(dc, x + 0.5, rc.h - 0.5, rc.w - 0.5, y + 0.5, rgba(0, 0, 0, 0.12), 1.0, &sh.round)?;
        }
        let reveal = self.paint_editor_exit(dc, w)?;
        let editing = self.editing(w.id);
        let hovered = self.hover_alpha(w.id);
        // Its title, after a note's icon; on the right, while pointed at, its buttons, else when
        // it was edited.
        if !look.glass {
            self.head_icon(dc, &icons::NOTE, HEAD_H / 2.0, &Look { icon: Some(alpha(look.icon.unwrap_or(look.fg), reveal)), ..look.clone() })?;
        }
        if bar {
            let (x, y, c) = (EDGE + 11.0, HEAD_H / 2.0, alpha(on_bar, reveal));
            let pts = [(-10.0, 7.5), (-10.0, -6.0), (-8.5, -7.5), (-3.5, -7.5), (-1.5, -5.2), (8.5, -5.2), (10.0, -3.7), (10.0, 6.0), (8.5, 7.5)].map(|(a, b)| (x + a, y + b));
            dc.stroke(r::Shape::Path(polyline(&self.gpu.factory, &pts, true)?), c, 1.5, Some(&sh.round))?;
            seg(dc, x - 10.0, y - 1.6, x + 10.0, y - 1.6, c, 1.5, &sh.round)?;
        }
        if editing != Some(EditWhat::Title) {
            let hot = self.widget_hot(w.id, Part::Title);
            if hot > 0.0 {
                r::fill_round(dc, super::gfx::rf(self.note_title_rect(w, rc)), look.button_rad(self.note_title_rect(w, rc)), alpha(look.fg, 0.06 * hot * reveal))?;
            }
            // (As much of it as there is room for: less of it while its buttons are there.)
            let (title, less) = (self.note_title(w), self.note_title_rect(w, rc).w - 12.0);
            let whole = self.win_width(title, head_type);
            let more = rc.w - PAD - head_x - self.note_stamp_in(w, rc.w / 2.0 - PAD).map_or(0.0, |t| self.win_width(&t, Type::Caption).min(rc.w / 2.0 - PAD) + 8.0);
            if whole > less && more > less && hovered < 1.0 {
                self.win_text(dc, title, head_type, head_x, HEAD_H / 2.0, 0.0, more, alpha(on_bar, reveal * (1.0 - hovered)))?;
                self.win_text(dc, title, head_type, head_x, HEAD_H / 2.0, 0.0, less, alpha(on_bar, reveal * hovered))?;
            } else {
                self.win_text(dc, title, head_type, head_x, HEAD_H / 2.0, 0.0, less, alpha(on_bar, reveal))?;
            }
        }
        if hovered > 0.0 {
            let tools = Self::note_tools(rc, look.glass);
            if look.glass {
                // (On one tray, in the color of what is on the bar.)
                let on = Look { fg: on_bar, fg2: on_bar, light: bar && look.light, ..look.clone() };
                r::push_layer(dc, super::gfx::rf(Rect::new(0.0, 0.0, rc.w, HEAD_H).inflate(16.0)), hovered * reveal)?;
                let done = self.glass_tray(dc, w.id, tools[0].0, tools[1].0, 1.0, &on, || tools.iter().try_for_each(|(b, k, g)| self.win_sign(dc, (w.id, Part::Tool(*k)), *b, g, win::Sign::Tray(false), &on)));
                r::pop_layer(dc);
                done?;
            }
            for (b, k, g) in tools.into_iter().filter(|_| !look.glass) {
                let hot = self.widget_hot(w.id, Part::Tool(k)) * hovered;
                r::fill_round(dc, super::gfx::rf(b), look.button_rad(b), alpha(look.fg, 0.06 * hot * reveal))?;
                self.icon(dc, g, b.x + b.w / 2.0, b.y + b.h / 2.0, alpha(on_bar, hovered * reveal))?;
            }
        }
        if hovered < 1.0 {
            if let Some(t) = self.note_stamp_in(w, rc.w / 2.0 - PAD) {
                self.win_text(dc, &t, Type::Caption, rc.w - PAD, HEAD_H / 2.0, 1.0, rc.w / 2.0 - PAD, alpha(if bar { alpha(on_bar, 0.8) } else { look.fg2 }, reveal * (1.0 - hovered)))?;
            }
        }
        if editing == Some(EditWhat::Note) {
            return Ok(());
        }
        let lined = w.opt("notestyle") == "lined";
        let rule = alpha(look.fg, if look.light || paper.is_some() { 0.12 } else { 0.1 });
        let rules = |top: f32, size: f32, pitch: f32, bottom: f32| -> r::R<()> {
            // Ruled paper: a rule under each line's baseline, on down the page.
            let mut y = top + (pitch * 0.7).round() + (size * 0.3).round();
            while y < bottom {
                r::fill_rect(dc, r::rect(PAD - 4.0, y, rc.w - 2.0 * PAD + 8.0, 1.0), rule)?;
                y += pitch;
            }
            Ok(())
        };
        let Some((nl, view, top, _)) = self.note_view(w, rc) else {
            if lined {
                let size = note_size(w);
                rules(HEAD_H + NOTE_TOP, size, (size * 1.75).round(), rc.h - 4.0)?;
            }
            let t = deskboxes_i18n::t(self.lang, deskboxes_i18n::S::WClickToWriteANote);
            // (Where the first words will be.)
            return self.win_text(dc, t, Type::Body, PAD, HEAD_H + NOTE_TOP + 10.0, 0.0, rc.w - 2.0 * PAD, look.fg2).map(|_| ());
        };
        let view = to_edge(view, rc.h);
        super::gfx::cut_off(dc, view, || {
            if lined {
                rules(top, nl.size, nl.pitch, view.bottom())?;
            }
            let mut groups = Vec::new();
            for ink in Ink::ALL {
                let ranges: Vec<_> = nl.p.inks.iter().filter(|(i, _)| *i == ink).map(|(_, r)| (r.start, r.end - r.start)).collect();
                if !ranges.is_empty() {
                    groups.push((ink_color(ink, paper.is_some() || look.light), ranges));
                }
            }
            // Ticked items: their words faded.
            let mut done = Vec::new();
            for c in nl.p.checks.iter().filter(|c| c.text.end > c.text.start) {
                let amount = self.check_amount(w.id, c.line, c.done);
                let range = (c.text.start, c.text.end - c.text.start);
                if amount >= 1.0 {
                    done.push(range);
                } else if amount > 0.0 {
                    groups.push((mix(look.fg, look.fg3, amount), vec![range]));
                }
            }
            if !done.is_empty() {
                groups.push((look.fg3, done));
            }
            let colors = (!groups.is_empty()).then(|| std::rc::Rc::new(Recolored { groups }));
            dc.text(&nl.l, PAD, top, look.fg, false, colors)?;
            let side = (nl.size * 0.98).round();
            for b in &nl.boxes {
                let amount = self.check_amount(w.id, b.line, b.done);
                if amount > 0.0 {
                    b.strike(dc, top, amount, look.fg3, view)?;
                }
                let cy = top + b.y;
                if cy + side >= view.y && cy - side <= view.bottom() {
                    self.paint_check(dc, (b.x, cy), CheckShape::Note(side), None, (amount, self.widget_hot(w.id, Part::Check(b.line))), look)?;
                }
            }
            Ok(())
        })?;
        self.paint_notes_bar(dc, w, rc, look)
    }

    /// A note's title and header buttons, its check boxes, then the rest of it (a click there
    /// writes in it).
    pub(super) fn note_parts(&self, w: &Widget, rc: Rect) -> Vec<(Rect, Part)> {
        let mut v: Vec<(Rect, Part)> = Self::note_tools(rc, super::is_glass(w)).iter().map(|(b, k, _)| (*b, Part::Tool(*k))).collect();
        v.push((self.note_title_rect(w, rc), Part::Title));
        if let Some((nl, view, top, _)) = self.note_view(w, rc) {
            let side = (nl.size * 0.98).round() + 10.0;
            for check in &nl.boxes {
                let b = Rect::new(check.x - side / 2.0, top + check.y - side / 2.0, side, side);
                if b.y >= view.y - 2.0 && b.bottom() <= view.bottom() + 2.0 {
                    v.push((b, Part::Check(check.line)));
                }
            }
        }
        v.push((rc, Part::Setup));
        v
    }

    pub(super) fn note_click(&mut self, w: &Widget, part: Part) {
        match part {
            Part::Check(line) => {
                let new = toggle_line(w.opt("note"), line);
                let ticked = parse(&new).checks.iter().any(|c| c.line == line && c.done);
                self.widget_set_opt(w.id, "note", &new);
                self.animate_check(w.id, line, ticked);
            }
            Part::Title => self.note_title_edit(w.id),
            Part::Tool(1) => self.note_copy(w.id),
            _ => self.note_edit(w.id),
        }
    }

    fn note_title_edit(&mut self, id: u32) {
        let Some(w) = self.widget_by_id(id).cloned() else { return };
        let at = self.widget_rect(&w);
        let look = self.look(&w);
        let right = win::head_button(Rect::new(0.0, 0.0, at.w, at.h), 1).x - 4.0;
        let (x, t) = note_title_at(&w);
        let field = Rect::new(at.x + x - 6.0, at.y + (HEAD_H - 28.0) / 2.0, right - x + 6.0, 28.0);
        let title = w.opt("title").to_string();
        self.widget_edit_open(&w, EditWhat::Title, field, (6.0, 0.0), &title, if t == Type::Strong { 14.0 } else { 12.0 }, &look);
    }

    /// The wheel over a long note: it scrolls. False: it can't (any further).
    pub(super) fn note_wheel(&mut self, id: u32, notches: f32) -> bool {
        let Some(w) = self.widget_by_id(id).cloned() else { return false };
        let (dw, dh) = super::dims(&w);
        self.set_font(w.opt("font"));
        let Some((_, _, _, max)) = self.note_view(&w, Rect::new(0.0, 0.0, dw, dh)) else { return false };
        self.wheel_widget(id, notches * 48.0, max)
    }

    /// The note's text on the clipboard, as it reads (lines as Windows writes them).
    pub(super) fn note_copy(&self, id: u32) {
        let Some(w) = self.widget_by_id(id) else { return };
        let t = super::notefmt::plain(w.opt("note")).replace('\n', "\r\n");
        let _ = deskboxes_shell::view::set_clipboard_text(self.hwnd.0 as isize, &t);
    }

    pub(super) fn note_edit(&mut self, id: u32) {
        let Some(w) = self.widget_by_id(id).cloned() else { return };
        let at = self.widget_rect(&w);
        let look = self.look(&w);
        let text = w.opt("note").to_string();
        self.widget_edit_open(&w, EditWhat::Note, at, (PAD, NOTE_TOP), &text, note_size(&w), &look);
    }

    /// What was typed into widget `id`'s text box, kept.
    pub(super) fn widget_typed(&mut self, id: u32, what: EditWhat, text: &str) {
        match what {
            EditWhat::Note => {
                let t = text.trim_end().replace("\r\n", "\n");
                if self.widget_by_id(id).is_some_and(|w| w.opt("note") != t) {
                    self.widget_set_opt(id, "edited", &unix_now().to_string());
                    self.widget_set_opt(id, "note", &t);
                    self.finish_edit(id, what);
                }
            }
            EditWhat::Title => {
                let t = text.split_whitespace().collect::<Vec<_>>().join(" ");
                if self.widget_by_id(id).is_some_and(|w| w.opt("title") != t) {
                    self.widget_set_opt(id, "title", &t);
                    self.finish_edit(id, what);
                }
            }
            EditWhat::Task(i) => {
                let Some(w) = self.widget_by_id(id) else { return };
                let mut v = items(w);
                // (When it is due, said at its end. Not said: as it was.)
                let (t, when) = tasks::split_when(text, wall_minute());
                match i {
                    // (Emptied: the task goes.)
                    Some(i) if i < v.len() => {
                        if t.is_empty() {
                            v.remove(i);
                        } else {
                            v[i].text = t;
                            if let Some((due, repeat)) = when {
                                v[i].set_due(Some(due), repeat);
                            }
                        }
                    }
                    None if !t.is_empty() => {
                        let mut task = Task::new(t);
                        if let Some((due, repeat)) = when {
                            task.set_due(Some(due), repeat);
                        }
                        v.push(task);
                    }
                    _ => return,
                }
                let updated = tasks::write(&v);
                if updated == w.opt("items") {
                    return;
                }
                self.widget_set_opt(id, "items", &updated);
                if !text.trim().is_empty() {
                    let row = i.unwrap_or_else(|| v.len() - 1);
                    self.finish_edit(id, EditWhat::Task(Some(row)));
                }
                if i.is_none() {
                    // (The new one in view.)
                    let end = self.todo_max(id);
                    self.scroll_widget(id, end);
                }
            }
        }
    }

    // ---------------------------------------------------------------- the to-do list

    /// The tasks shown (by their index in the list): all, or those not done.
    fn todo_shown(&self, id: u32) -> Vec<usize> {
        let Some(w) = self.widget_by_id(id) else { return vec![] };
        let hide = on(w, "hidedone", false);
        task_lines(w.opt("items")).enumerate().filter(|(_, (d, _))| !(hide && *d)).map(|(i, _)| i).collect()
    }

    /// Where its rows come to rest (the "Add a task" row among them).
    fn todo_stops(&self, id: u32) -> Vec<f32> {
        self.todo_stops_with(id, self.todo_adds(id))
    }

    fn todo_stops_with(&self, id: u32, adds: bool) -> Vec<f32> {
        let Some(w) = self.widget_by_id(id) else { return vec![0.0] };
        super::motion::list_stops(std::iter::repeat_n(row_h(w), self.todo_shown(id).len() + usize::from(adds)), self.todo_view(w).h)
    }

    /// Whether there is a row for a new task under the others: while one is typed. (Not in an empty list, too: the
    /// plus is there, and two buttons did the same.)
    pub(super) fn todo_adds(&self, id: u32) -> bool {
        self.editing(id) == Some(EditWhat::Task(None))
    }

    /// How far its rows scroll.
    fn todo_max(&self, id: u32) -> f32 {
        self.todo_stops(id).pop().unwrap_or(0.0)
    }

    /// Where a task's room ends: at the frame, or before the scroll bar.
    fn todo_right(&self, w: &Widget, rc: Rect) -> f32 {
        rc.w - PAD - if self.todo_max(w.id) > 0.0 && !super::is_glass(w) { win::BAR_ROOM } else { 0.0 }
    }

    /// Where its rows show.
    fn todo_view(&self, w: &Widget) -> Rect {
        let (width, h) = super::dims(w);
        let top = list_at(w).1;
        Rect::new(0.0, top, width, h - top - if top < HEADER { 8.0 } else { EDGE })
    }

    /// The task dragged in this list, if one is.
    fn todo_dragged(&self, id: u32) -> Option<&TaskDrag> {
        self.wid.press.as_ref().filter(|p| p.id == id).and_then(|p| p.task.as_ref())
    }

    /// The tasks shown, in order: a dragged one where it would go.
    fn todo_order(&self, id: u32) -> Vec<usize> {
        let mut shown = self.todo_shown(id);
        if let Some(t) = self.todo_dragged(id) {
            if let Some(at) = shown.iter().position(|j| *j == t.from) {
                shown.remove(at);
                shown.insert(t.slot.min(shown.len()), t.from);
            }
        }
        shown
    }

    /// The rows in view as drawn now, the first and last maybe in part: (row's top, the task's
    /// index or None for "Add a task").
    fn todo_rows(&self, w: &Widget) -> Vec<(f32, Option<usize>)> {
        let (rh, view) = (row_h(w), to_edge(self.todo_view(w), super::dims(w).1));
        let off = self.scrolled(w.id, self.todo_max(w.id));
        let drag = self.todo_dragged(w.id).map(|d| (d.slot, d.gap.at(crate::beat::now())));
        let all = self.todo_order(w.id).into_iter().map(Some).chain(self.todo_adds(w.id).then_some(None));
        all.enumerate().map(|(k, i)| {
            let shift = drag.filter(|(slot, _)| i.is_some() && *slot != k)
                .map_or(0.0, |(slot, gap)| gap_offset(k, slot, gap))
                + i.and_then(|i| self.task_from(w, i)).map_or(0.0, |(from, left)| (from as f32 - k as f32) * left);
            (list_at(w).1 + (k as f32 + shift) * rh - off, i)
        }).filter(|(y, _)| y + rh > view.y + 0.01 && *y < view.bottom() - 0.01).collect()
    }

    /// Where task `i` was before others came or went (its place in the list), and how much of the way is left.
    fn task_from(&self, w: &Widget, i: usize) -> Option<(usize, f32)> {
        let t = self.anim_t(w.id, "tasks");
        let was = self.wid.tasks_was.get(&w.id).filter(|_| t < 1.0)?;
        let texts: Vec<&str> = task_lines(w.opt("items")).map(|l| l.1).collect();
        // (Of several with the same words, each its own.)
        let nth = texts[..i].iter().filter(|x| *x == texts.get(i).unwrap_or(&"")).count();
        let from = was.iter().enumerate().filter(|(_, x)| x == texts.get(i).unwrap_or(&"")).nth(nth)?.0;
        Some((from, 1.0 - crate::app::ease_out(t)))
    }

    /// Tasks came or went: the others go to their new places. (One only written differently has its place.)
    pub(crate) fn tasks_moved(&mut self, before: &deskboxes_core::MonitorLayout) {
        let shown = |w: &Widget| -> Vec<String> {
            let hide = on(w, "hidedone", false);
            task_lines(w.opt("items")).filter(|(d, _)| !(hide && *d)).map(|l| l.1.to_string()).collect()
        };
        let all = |l: &deskboxes_core::MonitorLayout| l.widgets.iter().chain(&l.sidebar.widgets).filter(|w| w.kind == "todo").map(|w| (w.id, self.moves(w), shown(w))).collect::<Vec<_>>();
        let (was, is) = (all(before), all(&self.layout));
        for (id, moves, now) in is {
            let Some((_, _, then)) = was.iter().find(|w| w.0 == id) else { continue };
            if moves && then.len() != now.len() && !then.is_empty() {
                self.wid.tasks_was.insert(id, then.clone());
                self.anim_start(id, "tasks", CHANGE_S);
            }
        }
    }

    pub(super) fn todo_parts(&self, w: &Widget, rc: Rect) -> Vec<(Rect, Part)> {
        let (rh, lx) = (row_h(w), list_at(w).0);
        let mut v = vec![];
        let end = self.todo_right(w, rc);
        let rows = self.todo_rows(w);
        let view = to_edge(self.todo_view(w), super::dims(w).1);
        for (y, i) in rows {
            match i {
                Some(i) => {
                    v.push((Rect::new(lx + 4.0, y, TEXT - 8.0, rh), Part::Check(i)));
                    v.push((Rect::new(end - DEL_W + 8.0, y, DEL_W + 4.0, rh), Part::Del(i)));
                    v.push((Rect::new(lx + TEXT - 4.0, y, end - lx - TEXT - DEL_W + 12.0, rh), Part::Row(i)));
                }
                // (Written in: no button.)
                None => {}
            }
        }
        let mut v: Vec<_> = v.into_iter().filter_map(|(r, p)| in_view(r, view).map(|r| (r, p))).collect();
        v.push((add_at(w, rc), Part::Setup));
        v
    }

    /// On glass: the list's name in its color, how many tasks are open, large, and its sign.
    fn paint_list_head(&self, dc: &Dc, w: &Widget, rc: Rect, title: &str, left: usize, look: &Look) -> r::R<()> {
        use super::gfx::Face;
        let c = super::glass::list_color(w, look);
        let say = |s: &str, size: f32, weight: i32, x: f32, cy: f32, align: f32, wide: f32, c: Color| self.text(dc, s, if size > 20.0 { Face::Display } else { Face::Text }, size, weight, x, cy + size * 0.352, align, wide, c);
        let sign = |x: f32, y: f32| -> r::R<()> {
            r::fill_round(dc, r::rect(x - 15.5, y - 15.5, 31.0, 31.0), 15.5, if look.mono { alpha(look.fg, 0.16) } else { c })?;
            let ink = if look.mono { look.fg } else { rgba(255, 255, 255, 1.0) };
            let round = &self.shapes()?.round;
            for i in 0..3 {
                let yy = y - 4.8 + i as f32 * 4.8;
                r::fill_round(dc, r::rect(x - 7.6, yy - 1.1, 2.2, 2.2), 1.1, ink)?;
                seg(dc, x - 2.8, yy, x + 6.6, yy, ink, 1.8, round)?;
            }
            Ok(())
        };
        let n = left.to_string();
        let count = on(w, "count", true);
        match size_of(w) {
            "s" => {
                let here = self.hover_alpha(w.id);
                let used = if count { say(&n, 20.0, 700, rc.w - EDGE, HEADER / 2.0, 1.0, 50.0, alpha(look.fg, 1.0 - here))? } else { 0.0 };
                say(title, 15.0, 600, EDGE, HEADER / 2.0, 0.0, rc.w - 2.0 * EDGE - used.max(26.0) - 6.0, c).map(|_| ())
            }
            "m" => {
                sign(EDGE + 15.5, 33.0)?;
                if count {
                    say(&n, 28.0, 700, EDGE, rc.h - 48.0, 0.0, 80.0, look.fg)?;
                }
                say(title, 15.0, 600, EDGE, rc.h - 23.0, 0.0, list_at(w).0 - EDGE + 6.0, c).map(|_| ())
            }
            _ => {
                sign(rc.w - EDGE - 15.5, 33.0)?;
                if count {
                    say(&n, 28.0, 700, EDGE, 30.0, 0.0, 120.0, look.fg)?;
                }
                say(title, 15.0, 600, EDGE, 56.0, 0.0, rc.w - 120.0, c)?;
                r::fill_rect(dc, r::rect(EDGE, 74.0, rc.w - 2.0 * EDGE, 1.0 / self.scale.max(1.0)), alpha(look.fg, 0.2))
            }
        }
    }

    pub(super) fn paint_todo(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        self.paint_editor_exit(dc, w)?;
        let l = self.lang;
        let all: Vec<_> = task_lines(w.opt("items")).collect();
        let tasks = items(w);
        let clock_now = wall_minute();
        let left = all.iter().filter(|(d, _)| !d).count();
        let title = match w.opt("title") {
            "" if size_of(w) == "s" => self.widget_label("wTodoShort"),
            "" => deskboxes_i18n::t(l, deskboxes_i18n::S::WToDo),
            own => own,
        };
        let count = Count { left, total: all.len() };
        let end = self.todo_right(w, rc);
        let now = crate::beat::now();
        let meter = self.wid.feedback.get(&w.id).and_then(|f| f.meter)
            .filter(|m| m.after == count && m.fill.phase(now) < 1.0 && self.moves(w));
        let (old, phase) = meter.map_or((count, 1.0), |m| (m.before, m.badge_phase(now)));
        let add = add_at(w, rc);
        if look.glass {
            self.paint_list_head(dc, w, rc, title, left, look)?;
        }
        let mut right = add.x - 4.0;
        // How many are done: the numbers before roll away as these come.
        if !look.glass && on(w, "count", true) && (count.total > 0 || old.total > 0) {
            let say = |c: Count| match c.total {
                0 => String::new(),
                n if size_of(w) == "s" => format!("{}/{n}", n - c.left),
                n => self.widget_label("wDoneOf").replace("{a}", &(n - c.left).to_string()).replace("{n}", &n.to_string()),
            };
            let (label, t) = (say(count), super::ease_in_out(phase));
            let up = if count.left <= old.left { 1.0 } else { -1.0 };
            let draw = |s: &str, off: f32| self.win_text(dc, s, Type::Caption, right, HEADER / 2.0 + 8.0 * off * up, 1.0, 140.0, alpha(look.fg2, 1.0 - off.abs()));
            if t < 1.0 && old != count {
                draw(&say(old), -t)?;
                draw(&label, 1.0 - t)?;
            } else {
                draw(&label, 0.0)?;
            }
            right -= self.win_width(&label, Type::Caption) + 8.0;
        }
        // (On glass the plus is there while the list is pointed at.)
        let here = if look.glass { self.hover_alpha(w.id) } else { 1.0 };
        if here > 0.0 {
            r::push_layer(dc, super::gfx::rf(add.inflate(4.0)), here)?;
            let done = if look.glass {
                self.win_sign(dc, (w.id, Part::Setup), add, &icons::ADD, win::Sign::Disc, look)
            } else {
                self.win_button(dc, add, &icons::ADD, if self.todo_adds(w.id) { 0.0 } else { self.widget_hot(w.id, Part::Setup) }, false, look)
            };
            r::pop_layer(dc);
            done?;
        }
        if !look.glass {
            self.win_header(dc, &icons::TASKS, title, right, look)?;
        }
        let rh = row_h(w);
        let editing = self.editing(w.id);
        let sh = self.shapes()?;
        let rows = self.todo_rows(w);
        if rows.is_empty() && self.todo_shown(w.id).is_empty() {
            return self.widget_empty(dc, &icons::TASKS, "wTodoNone", rc, look);
        }
        // A dragged task: its place is left open, and it is drawn last, where the pointer has it.
        let dragged = self.todo_dragged(w.id).cloned();
        let (view, max) = (self.todo_view(w), self.todo_max(w.id));
        let off = self.scrolled(w.id, max);
        // (A dragged task goes no lower than the last one's place.)
        let (lx, ly) = list_at(w);
        let whole = rc;
        let (rc, end) = (Rect::new(rc.x, rc.y, rc.w - lx, rc.h), end - lx);
        let lowest = (ly + self.todo_shown(w.id).len().saturating_sub(1) as f32 * rh - off).min(view.bottom() - rh);
        let draw: Vec<(f32, Option<usize>, bool)> = rows
            .iter()
            .filter(|(_, i)| dragged.as_ref().is_none_or(|t| *i != Some(t.from)))
            .map(|(y, i)| (*y, *i, false))
            .chain(dragged.as_ref().filter(|t| t.from < all.len()).map(|t| (t.y.clamp(ly, lowest.max(ly)), Some(t.from), true)))
            .collect();
        let list = look.glass.then(|| super::glass::list_color(w, look));
        r::translated(dc, lx, 0.0, || self.scrolling(dc, to_edge(view, super::dims(w).1), whole.h, off, max, look, || draw.iter().try_for_each(|(y, i, held)| -> r::R<()> {
            let (y, mid) = (*y, *y + rh / 2.0);
            let row = Rect::new(4.0, y + 1.0, rc.w - 8.0, rh - 2.0);
            let hot = if dragged.is_some() { 0.0 } else { self.widget_hot(w.id, i.map_or(Part::Setup, Part::Row)) };
            if *held {
                // Lifted: a card of the list's own glass, a little lighter, with a hairline.
                let base = Color { a: 0.97, ..look.tint };
                let rad = look.button_rad(row);
                r::fill_round(dc, super::gfx::rf(row), rad, if look.light { mix(base, rgba(255, 255, 255, 0.97), 0.7) } else { mix(base, rgba(255, 255, 255, 0.97), 0.1) })?;
                r::stroke_round(dc, super::gfx::rf(row.inflate(-0.5)), (rad - 0.5).max(0.0), rgba(0x75, 0x75, 0x75, 0.4), 1.0)?;
            } else if hot > 0.0 {
                self.win_row(dc, row, hot, false, look)?;
            }
            match i {
                None => {
                    // (The task being added: its box, and its words are typed beside that.)
                    self.paint_check(dc, (PAD + 10.0, mid), CheckShape::Task, list, (0.0, 0.0), look)?;
                }
                Some(i) => {
                    let (done, t) = all[*i];
                    let amount = self.check_amount(w.id, *i, done);
                    // (The circle starts where the icons do, and is wider.)
                    self.paint_check(dc, (PAD + 10.0, mid), CheckShape::Task, list, (amount, self.widget_hot(w.id, Part::Check(*i))), look)?;
                    if editing == Some(EditWhat::Task(Some(*i))) {
                        return Ok(());
                    }
                    let c = mix(look.fg, look.fg3, amount);
                    let x = TEXT;
                    // Reserve the delete button so long labels don't rewrap on hover.
                    let mut room = end - x - DEL_W + 8.0;
                    if let Some(task) = tasks.get(*i).filter(|t| !t.done) {
                        if let Some(due) = task.due {
                            // When it is due, before the cross: red once late.
                            let ink = if due.late(clock_now) { look.red } else if due.day <= clock_now.div_euclid(1440) { look.fg } else { look.fg2 };
                            // (The small list has no room for words: a clock in that color.)
                            let wide = size_of(w) != "s";
                            if !wide {
                                self.icon(dc, &icons::CLOCK_SMALL, x + room - 8.0, mid, ink)?;
                                room -= 20.0;
                            }
                            let label = if wide { self.due_label(due, clock_now, true) } else { String::new() };
                            let lw = self.win_width(&label, Type::Caption).min(room * 0.6);
                            let right = x + room;
                            self.win_text(dc, &label, Type::Caption, right - lw, mid, 0.0, lw + 1.0, ink)?;
                            if wide {
                                room -= lw + 8.0;
                            }
                            if wide && task.repeat != Repeat::Never {
                                self.icon(dc, &icons::REPEAT, right - lw - 12.0, mid, ink)?;
                                room -= 20.0;
                            }
                        }
                    }
                    let tw = self.win_text(dc, t, Type::Body, x, mid, 0.0, room, c)?;
                    if amount > 0.0 {
                        seg(dc, x, mid + 0.5, x + tw.min(room) * amount, mid + 0.5, alpha(look.fg3, amount), 1.0, &sh.round)?;
                    }
                    if hot > 0.0 {
                        let cross = self.widget_hot(w.id, Part::Del(*i));
                        let b = Rect::new(end - DEL_W + 12.0, mid - 12.0, 24.0, 24.0);
                        r::fill_round(dc, super::gfx::rf(b), look.button_rad(b), alpha(look.fg, 0.06 * cross * hot))?;
                        self.icon(dc, &icons::DISMISS, b.x + 12.0, mid, alpha(look.fg2, hot))?;
                    }
                }
            }
            Ok(())
        })))?;
        self.paint_notes_bar(dc, w, whole, look)
    }

    pub(super) fn todo_click(&mut self, w: &Widget, part: Part) {
        match part {
            Part::Check(i) => self.todo_toggle(w.id, i),
            Part::Row(i) => self.todo_edit(w.id, Some(i)),
            Part::Del(_) => self.todo_remove(w.id),
            Part::Setup => self.todo_add(w.id),
            _ => {}
        }
    }

    /// The task under the pointer as its cross is pressed, or its menu opened: what
    /// `todo_remove` deletes.
    pub(super) fn todo_aim(&mut self, w: &Widget, part: Option<Part>) -> bool {
        self.wid.todo_aim = match part {
            Some(Part::Row(i) | Part::Check(i) | Part::Del(i)) if w.kind == "todo" => items(w).get(i).map(|t| (w.id, i, t.text.clone())),
            _ => None,
        };
        self.wid.todo_aim.is_some()
    }

    /// Delete the task aimed at (Undo brings it back).
    pub(super) fn todo_remove(&mut self, id: u32) {
        let Some((_, i, text)) = self.wid.todo_aim.take().filter(|a| a.0 == id) else { return };
        // (Typing in the list ends first: it knows its task by its place in the list.)
        if self.editing(id).is_some() {
            self.widget_edit_close(true);
        }
        let Some(v) = self.widget_by_id(id).and_then(|w| without(items(w), i, &text)) else { return };
        let s = tasks::write(&v);
        self.tasks_changing(id, &s);
        self.change_layout(|l, _| {
            if let Some(w) = l.widget_mut(id) {
                if s.is_empty() {
                    w.opts.remove("items");
                } else {
                    w.opts.insert("items".into(), s);
                }
            }
        });
        log::info!("widget {id}: a task deleted");
        self.widget_changed();
    }

    fn todo_toggle(&mut self, id: u32, i: usize) {
        let Some(w) = self.widget_by_id(id) else { return };
        let mut v = items(w);
        let Some(t) = v.get_mut(i) else { return };
        let again = t.check(wall_minute());
        let done = t.done;
        self.widget_set_opt(id, "items", &tasks::write(&v));
        if again {
            // (It repeats: there again with its next time, which lights up.)
            self.finish_edit(id, EditWhat::Task(Some(i)));
        } else {
            self.animate_check(id, i, done);
        }
    }

    /// The task aimed at (its menu) changed by `f`.
    fn todo_change(&mut self, id: u32, f: impl FnOnce(&mut Task, i64)) {
        let Some((_, i, text)) = self.wid.todo_aim.take().filter(|a| a.0 == id) else { return };
        if self.editing(id).is_some() {
            self.widget_edit_close(true);
        }
        let Some(mut v) = self.widget_by_id(id).map(items) else { return };
        let Some(i) = place_of(&v, i, &text) else { return };
        f(&mut v[i], wall_minute());
        self.widget_set_opt(id, "items", &tasks::write(&v));
        self.finish_edit(id, EditWhat::Task(Some(i)));
    }

    /// The task aimed at is due at one of the menu's times ("" none).
    pub(super) fn todo_remind(&mut self, id: u32, when: &str) {
        self.todo_change(id, |t, now| {
            let due = remind_choices(now).into_iter().find(|c| c.0 == when).map(|c| c.1);
            let repeat = due.map_or(Repeat::Never, |d| Repeat::named(t.repeat.name(), d.day));
            t.set_due(due, repeat);
        });
    }

    /// The task aimed at repeats so ("" does not). One not due yet is from the next morning on.
    pub(super) fn todo_repeat(&mut self, id: u32, how: &str) {
        self.todo_change(id, |t, now| {
            let due = match t.due {
                Some(d) => d,
                None if how.is_empty() => return,
                None => Due { day: now.div_euclid(1440) + 1, min: Some(tasks::MORNING) },
            };
            t.set_due(Some(due), Repeat::named(how, due.day));
        });
    }

    /// The menu's entries for the task aimed at: when it reminds, how it repeats.
    pub(super) fn todo_time_menu(&self, w: &Widget, c: &dyn Fn(&str) -> String) -> Vec<Value> {
        let Some(task) = self.wid.todo_aim.as_ref().filter(|a| a.0 == w.id).and_then(|a| items(w).into_iter().nth(a.1)) else { return vec![] };
        let now = wall_minute();
        let mut when: Vec<Value> = remind_choices(now)
            .into_iter()
            .map(|(id, due, key)| json!({ "id": c(&format!("remind.{id}")), "text": format!("{} ({})", self.widget_label(key), due.min.map(clock_text).unwrap_or_default()) }))
            .collect();
        if task.due.is_some() {
            when.push(json!({ "separator": true }));
            when.push(json!({ "id": c("remind."), "text": self.widget_label("wRemindOff"), "glyph": "\u{E711}" }));
        }
        let how: Vec<Value> = [("", "wRepeatNever"), ("day", "wRepeatDay"), ("workdays", "wRepeatWorkdays"), ("week", "wRepeatWeek"), ("month", "wRepeatMonth"), ("year", "wRepeatYear")]
            .iter()
            .map(|(id, key)| json!({ "id": c(&format!("repeat.{id}")), "text": self.widget_label(key), "radio": true, "checked": task.repeat.name() == *id }))
            .collect();
        vec![
            json!({ "id": c("remindmenu"), "text": self.widget_label("wRemind"), "glyph": "\u{EA8F}", "children": when }),
            json!({ "id": c("repeatmenu"), "text": self.widget_label("wRepeat"), "glyph": "\u{E8EE}", "children": how }),
        ]
    }

    /// When a task is due, in a few words: its time today, else its day (and, with room, its time).
    fn due_label(&self, due: Due, now: i64, room: bool) -> String {
        let (y, mo, d) = cal::date(due.day);
        let time = due.min.map(clock_text);
        let day = match due.day - now.div_euclid(1440) {
            0 => return time.unwrap_or_else(|| deskboxes_i18n::t(self.lang, deskboxes_i18n::S::WToday2).to_string()),
            1 => self.widget_label("wTomorrow").to_string(),
            2..=6 => super::data::day_name(cal::weekday(y, mo, d), false),
            _ => super::data::date_text(&super::data::Now { y, mo, d, ..Default::default() }, "d MMM"),
        };
        match time {
            Some(t) if room => format!("{day} {t}"),
            _ => day,
        }
    }

    /// Reminders whose time has come (or passed while Deskboxes was not running) are shown, for
    /// every list, on any page. Returns when the next one is.
    pub(super) fn todo_reminders(&mut self) -> Option<Instant> {
        let now = wall_minute();
        // (Looked through once a minute, and whenever something changed: this runs every second.)
        if self.wid.remind_next.is_some_and(|(seen, at, _)| (seen, at) == (self.wid.gen, now)) {
            return self.remind_deadline(now);
        }
        let hidden = self.settings.privacy.on && self.settings.privacy.hides_kind("todo");
        let (mut next, mut due) = (i64::MAX, vec![]);
        let l = &mut self.layout;
        for w in l.widgets.iter_mut().chain(&mut l.sidebar.widgets).filter(|w| w.kind == "todo") {
            remind_in(w, now, &mut next, &mut due);
        }
        // (Pages not shown are shared until changed: only a list with something to say is.)
        for page in l.parked.values_mut() {
            if page.widgets.iter().any(|w| w.kind == "todo" && items(w).iter().any(|t| t.reminds().is_some_and(|m| m <= now))) {
                for w in std::sync::Arc::make_mut(page).widgets.iter_mut().filter(|w| w.kind == "todo") {
                    remind_in(w, now, &mut next, &mut due);
                }
            } else {
                next = page.widgets.iter().filter(|w| w.kind == "todo").flat_map(items).filter_map(|t| t.reminds()).fold(next, i64::min);
            }
        }
        self.wid.remind_next = Some((self.wid.gen, now, next));
        if !due.is_empty() {
            log::info!("to-do: {} reminders", due.len());
            // (A long time off: the first few by name, and how many more.)
            let more = due.len().saturating_sub(MOST_AT_ONCE);
            for (list, t) in due.iter().take(MOST_AT_ONCE) {
                let when = t.due.map(|d| self.due_label(d, now, true)).unwrap_or_default();
                let list = if list.is_empty() { deskboxes_i18n::t(self.lang, deskboxes_i18n::S::WToDo) } else { list };
                let title = if hidden { self.widget_label("wRemindHidden") } else { &t.text };
                self.notify(title, &if hidden { when } else { format!("{list} · {when}") });
            }
            if more > 0 {
                self.notify(&self.widget_label("wRemindMore").replace("{n}", &more.to_string()), "");
            }
            self.save_soon();
            self.widget_redraw();
            self.wid.remind_next = Some((self.wid.gen, now, next));
        }
        self.remind_deadline(now)
    }

    fn remind_deadline(&self, now: i64) -> Option<Instant> {
        let next = self.wid.remind_next.map(|n| n.2).filter(|n| *n != i64::MAX)?;
        let s = u64::from(super::data::now_in("").s.min(59));
        // (Looked at again within the hour: the clock can be set, and the PC can sleep.)
        let ahead = (((next - now).clamp(0, 60) * 60) as u64).saturating_sub(s);
        Some(Instant::now() + std::time::Duration::from_secs(ahead.max(1)))
    }

    /// A Windows notification (in a test, only said in the log).
    fn notify(&self, title: &str, text: &str) {
        if self.args.desktop_dir.is_some() {
            log::info!("to-do: would remind");
            return;
        }
        let snooze = ["wSnooze10", "wSnooze60", "wSnoozeDay"].map(|k| self.widget_label(k));
        crate::notify::reminder(title, text, snooze);
    }

    /// Type a new task (at the list's end, scrolled into view).
    pub(super) fn todo_add(&mut self, id: u32) {
        self.todo_edit(id, None);
    }

    fn todo_edit(&mut self, id: u32, i: Option<usize>) {
        let Some(w) = self.widget_by_id(id).cloned() else { return };
        // Its row whole in view: the text box is where that glides to.
        let shown = self.todo_shown(id);
        let Some(k) = i.map_or(Some(shown.len()), |i| shown.iter().position(|j| *j == i)) else { return };
        let (rh, max) = (row_h(&w), self.todo_stops_with(id, i.is_none() || shown.is_empty()).pop().unwrap_or(0.0));
        let (top, was) = (k as f32 * rh, self.scrolled_to(id, max));
        let off = was.min(top).max(top + rh - self.todo_view(&w).h).clamp(0.0, max);
        if off != was {
            self.scroll_widget(id, off);
        }
        let (lx, ly) = list_at(&w);
        let y = ly + top - off;
        let at = self.widget_rect(&w);
        let look = self.look(&w);
        let text = i.and_then(|i| items(&w).get(i).map(|t| t.text.clone())).unwrap_or_default();
        // Keep the text baseline and leading edge in place, leaving the check visible.
        let field = Rect::new(at.x + lx + TEXT - 6.0, at.y + y + 1.0, at.w - lx - TEXT + 6.0 - PAD / 2.0, row_h(&w) - 2.0);
        self.widget_edit_open(&w, EditWhat::Task(i), field, (6.0, 0.0), &text, 14.0, &look);
    }

    /// The pointer moved while a task is held: past a few pixels it is dragged, its row following
    /// the pointer and the others making room where it would go. False: no task is held.
    pub(super) fn todo_drag_move(&mut self, p: Pt) -> bool {
        let Some((id, start, part, held)) = self.wid.press.as_ref().filter(|pr| pr.resize.is_none() && pr.moving.is_none()).map(|pr| (pr.id, pr.start, pr.part, pr.task.clone())) else { return false };
        let Some(w) = self.widget_by_id(id).filter(|w| w.kind == "todo").cloned() else { return false };
        let at = self.widget_rect(&w);
        let rh = row_h(&w);
        let mut task = match (held, part) {
            (Some(t), _) => t,
            (None, Some(Part::Row(i) | Part::Check(i))) => {
                if (p.x - start.x).abs().max((p.y - start.y).abs()) <= 4.0 {
                    return true;
                }
                let Some(text) = items(&w).get(i).map(|t| t.text.clone()) else { return false };
                let Some((top, _)) = self.todo_rows(&w).into_iter().find(|(_, j)| *j == Some(i)) else { return false };
                let Some(slot) = self.todo_shown(w.id).iter().position(|j| *j == i) else { return false };
                // (Typing in the list ends first: it knows its task by its place.)
                if self.editing(w.id).is_some() {
                    self.widget_edit_close(true);
                }
                self.set_widget_hover(Some((id, None)));
                let gap = Tween::new(slot as f32, slot as f32, Instant::now(), 0.0);
                TaskDrag { from: i, text, slot, gap, y: top, grab: start.y - at.y - top }
            }
            _ => return false,
        };
        let y = p.y - at.y - task.grab;
        let shown = self.todo_shown(w.id);
        let others = shown.len().saturating_sub(1);
        let off = self.scrolled(w.id, self.todo_max(w.id));
        let slot = (((y - list_at(&w).1).max(0.0) + off) / rh).round().max(0.0) as usize;
        let slot = slot.min(others);
        if slot != task.slot {
            let duration = if self.moves(&w) { super::HOVER_S } else { 0.0 };
            task.gap.retarget(slot as f32, Instant::now(), duration);
            if duration > 0.0 {
                self.anim_start(id, "gap", duration);
            }
            log::debug!("widget {}: task to {slot}", w.id);
        }
        if let Some(pr) = self.wid.press.as_mut() {
            pr.task = Some(TaskDrag { slot, y, ..task });
        }
        self.widget_redraw();
        true
    }

    /// Put the task taken from `from` (if it still has `text`) at `slot` among the tasks shown.
    /// One step of Undo.
    pub(super) fn todo_reorder(&mut self, id: u32, from: usize, text: &str, slot: usize) {
        let Some(w) = self.widget_by_id(id) else { return };
        let v = items(w);
        let Some(from) = place_of(&v, from, text) else { return };
        let shown = self.todo_shown(id);
        let Some(v) = reordered(v, from, &shown, slot) else {
            self.widget_changed();
            return;
        };
        if self.editing(id).is_some() {
            self.widget_edit_close(true);
        }
        self.wid.feedback.remove(&id);
        let s = tasks::write(&v);
        self.change_layout(|l, _| {
            if let Some(w) = l.widget_mut(id) {
                w.opts.insert("items".into(), s);
            }
        });
        log::info!("widget {id}: a task moved");
        self.widget_changed();
    }

    /// Whether the task aimed at can go up, and down, among those shown.
    pub(super) fn todo_can_step(&self, w: &Widget) -> (bool, bool) {
        let Some((_, i, _)) = self.wid.todo_aim.as_ref().filter(|a| a.0 == w.id) else { return (false, false) };
        let shown = self.todo_shown(w.id);
        match shown.iter().position(|j| j == i) {
            Some(at) => (at > 0, at + 1 < shown.len()),
            None => (false, false),
        }
    }

    /// The task aimed at (its menu) one place up or down.
    pub(super) fn todo_step(&mut self, id: u32, up: bool) {
        let Some((_, i, text)) = self.wid.todo_aim.take().filter(|a| a.0 == id) else { return };
        let shown = self.todo_shown(id);
        let Some(at) = shown.iter().position(|j| *j == i) else { return };
        let slot = if up { at.saturating_sub(1) } else { at + 1 };
        self.todo_reorder(id, i, &text, slot);
    }

    /// Clear the completed tasks: one step, with Undo offered.
    pub(super) fn todo_clear_done(&mut self, id: u32) {
        // (Typing in the list ends first, with what was typed.)
        if self.editing(id).is_some() {
            self.widget_edit_close(true);
        }
        let Some(w) = self.widget_by_id(id) else { return };
        let v: Vec<Task> = items(w).into_iter().filter(|t| !t.done).collect();
        let left = tasks::write(&v);
        if w.opt("items") == left {
            return;
        }
        self.scroll_widget(id, 0.0);
        self.tasks_changing(id, &left);
        self.change_layout(|l, _| {
            if let Some(w) = l.widget_mut(id) {
                if left.is_empty() {
                    w.opts.remove("items");
                } else {
                    w.opts.insert("items".into(), left);
                }
            }
        });
        self.widget_changed();
        self.hist.label_last("done");
        self.offer_undo("done");
    }

    /// The wheel over a to-do list, a row a notch. False: it can't scroll (any further).
    pub(super) fn todo_wheel(&mut self, id: u32, notches: f32) -> bool {
        let max = self.todo_max(id);
        let at = self.scrolled_to(id, max);
        // (A text box open over a row would stay behind.)
        if self.editing(id).is_some() && (at + notches).clamp(0.0, max) != at {
            self.widget_edit_close(true);
        }
        let rh = self.widget_by_id(id).map_or(0.0, row_h);
        self.wheel_rows(id, notches, &self.todo_stops(id), rh)
    }
}

/// How many reminders are shown one by one when many come at once.
const MOST_AT_ONCE: usize = 3;

/// The times a task's menu offers at `now`: its command, when, its text.
fn remind_choices(now: i64) -> Vec<(&'static str, Due, &'static str)> {
    let today = now.div_euclid(1440);
    let evening = Due { day: today, min: Some(18 * 60) };
    let hour = now + 60;
    let mut v = vec![("hour", Due { day: hour.div_euclid(1440), min: Some(hour.rem_euclid(1440) as u32) }, "wRemindHour")];
    if evening.at() > hour {
        v.push(("evening", evening, "wRemindEvening"));
    }
    v.push(("tomorrow", Due { day: today + 1, min: Some(tasks::MORNING) }, "wRemindTomorrow"));
    v.push(("week", Due { day: today + 7, min: Some(tasks::MORNING) }, "wRemindWeek"));
    v
}

/// The reminders of list `w` that are due at `now` (marked shown), and the next one's minute.
fn remind_in(w: &mut Widget, now: i64, next: &mut i64, due: &mut Vec<(String, Task)>) {
    let mut v = items(w);
    let had = due.len();
    for t in &mut v {
        match t.reminds() {
            Some(m) if m <= now => {
                t.told = true;
                due.push((w.opt("title").to_string(), t.clone()));
            }
            Some(m) => *next = (*next).min(m),
            None => {}
        }
    }
    if due.len() > had {
        w.opts.insert("items".into(), tasks::write(&v));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reminder_is_shown_once_and_the_next_is_known() {
        let now = cal::days(2026, 12, 23) * 1440 + 600;
        let task = |text: &str, day: i64, min: u32| Task { due: Some(Due { day: now.div_euclid(1440) + day, min: Some(min) }), ..Task::new(text) };
        let done = Task { done: true, ..task("done", 0, 0) };
        let mut w = Widget { kind: "todo".into(), ..Default::default() };
        w.opts.insert("title".into(), "Home".into());
        w.opts.insert("items".into(), tasks::write(&[task("late", -3, 60), task("now", 0, 600), task("later", 0, 660), task("tomorrow", 1, 0), done, Task::new("any time")]));
        let (mut next, mut due) = (i64::MAX, vec![]);
        remind_in(&mut w, now, &mut next, &mut due);
        assert_eq!(due.iter().map(|(l, t)| (l.as_str(), t.text.as_str())).collect::<Vec<_>>(), [("Home", "late"), ("Home", "now")]);
        assert_eq!(next, now + 60);
        let (mut next, mut due) = (i64::MAX, vec![]);
        remind_in(&mut w, now, &mut next, &mut due);
        assert!(due.is_empty());
        assert_eq!(next, now + 60);
        assert_eq!(items(&w).len(), 6);
    }

    #[test]
    fn the_menu_offers_only_times_to_come() {
        let day = cal::days(2026, 12, 23) * 1440;
        let ids = |now: i64| remind_choices(now).iter().map(|c| c.0).collect::<Vec<_>>();
        assert_eq!(ids(day + 600), ["hour", "evening", "tomorrow", "week"]);
        assert_eq!(ids(day + 17 * 60 + 30), ["hour", "tomorrow", "week"]);
        assert!(remind_choices(day + 23 * 60 + 30).iter().all(|c| c.1.at() > day + 23 * 60 + 30));
    }

    #[test]
    fn checking_and_unchecking_interrupted_tasks_is_continuous() {
        use std::time::Duration;
        let start = Instant::now();
        let mid = start + Duration::from_millis(60);
        let end = mid + Duration::from_millis(250);
        let partial = Count::read("0\tfirst\n1\tsecond\n");
        let done = Count::read("1\tfirst\n1\tsecond");
        assert_eq!(partial, Count { left: 1, total: 2 });
        assert_eq!(done.progress(), 1.0);
        let mut f = Feedback::default();
        f.update(partial, done, start);
        f.check(0, true, start);
        let bar = f.meter.unwrap().fill.at(mid);
        let badge = super::super::ease_in_out(f.meter.unwrap().badge_phase(mid));
        let tick = f.checks[&0].at(mid);
        assert!(bar > 0.5 && bar < 1.0);
        assert!(tick > 0.0 && tick < 1.0);
        f.update(done, partial, mid);
        f.check(0, false, mid);
        assert_eq!(super::super::ease_in_out(f.meter.unwrap().badge_phase(mid)), 1.0 - badge);
        assert_eq!(f.meter.unwrap().fill.at(mid), bar);
        assert_eq!(f.checks[&0].at(mid), tick);
        assert_eq!(f.meter.unwrap().fill.at(end), 0.5);
        assert_eq!(f.checks[&0].at(end), 0.0);
    }

    #[test]
    fn changing_the_task_list_clears_old_row_motion() {
        let now = Instant::now();
        let mut f = Feedback::default();
        f.check(0, false, now);
        f.check(1, true, now);
        assert_eq!(f.checks.len(), 2);
        let empty = Count::read(" \n");
        assert_eq!(empty.progress(), 0.0);
        f.update(Count::read("first\n1\tsecond"), empty, now);
        assert!(f.checks.is_empty());
        assert_eq!(f.meter.unwrap().fill.to, 0.0);
    }

    fn list(v: &[&str]) -> Vec<Task> {
        v.iter().map(|t| Task::new(*t)).collect()
    }

    #[test]
    fn only_rows_crossed_by_the_dragged_task_slide() {
        // Moving the gap down from slot 1 to 2, then reversing halfway.
        assert_eq!(gap_offset(0, 2, 1.0), 0.0);
        assert_eq!(gap_offset(1, 2, 1.0), 1.0);
        assert_eq!(gap_offset(3, 2, 1.0), 0.0);
        assert_eq!(1.0 + gap_offset(1, 2, 1.5), 2.0 + gap_offset(2, 1, 1.5));
        assert_eq!(gap_offset(2, 1, 1.0), 0.0);
    }

    #[test]
    fn a_task_moves_among_those_shown() {
        let v = list(&["a", "b", "c", "d"]);
        let all = [0, 1, 2, 3];
        let names = |v: Vec<Task>| v.into_iter().map(|t| t.text).collect::<Vec<_>>().join("");
        assert_eq!(names(reordered(v.clone(), 0, &all, 2).unwrap()), "bcad");
        assert_eq!(names(reordered(v.clone(), 3, &all, 0).unwrap()), "dabc");
        assert_eq!(names(reordered(v.clone(), 1, &all, 3).unwrap()), "acdb");
        assert!(reordered(v.clone(), 2, &all, 2).is_none());
        // (Done ones hidden: "b" is not shown; "d" goes before "c", the second shown.)
        assert_eq!(names(reordered(v.clone(), 3, &[0, 2, 3], 1).unwrap()), "abdc");
        assert_eq!(names(reordered(v, 0, &[0, 2, 3], 2).unwrap()), "bcda");
    }

    #[test]
    fn the_task_pressed_goes() {
        assert_eq!(without(list(&["a", "b", "c"]), 1, "b"), Some(list(&["a", "c"])));
        assert_eq!(without(list(&["a"]), 0, "a"), Some(vec![]));
        // Two alike: the one pressed.
        let v = vec![Task::new("a"), Task { done: true, ..Task::new("a") }];
        assert_eq!(without(v, 1, "a"), Some(list(&["a"])));
    }

    #[test]
    fn never_another_task() {
        // One above it went meanwhile: still the one pressed.
        assert_eq!(without(list(&["b", "c"]), 1, "b"), Some(list(&["c"])));
        // It went itself: nothing does.
        assert_eq!(without(list(&["a", "c"]), 1, "b"), None);
        assert_eq!(without(vec![], 0, "a"), None);
    }

    #[test]
    fn fuzz_todo() {
        deskboxes_fuzz::Fuzz::bytes("todo").seed("0\tmilk\n1\tbread\nold line").seed("0\tdentist\t2026-12-24 09:30\tmonth31\t1").words(&["\t", "\n", "\r", "1\t", "0\t", "daily", "year29", "2028-02-29", "-9999-01-01", " 23:59"]).max_len(300).run(|b| {
            let s = String::from_utf8_lossy(b);
            let w = Widget { opts: [("items".to_string(), s.to_string())].into(), ..Default::default() };
            let v = items(&w);
            assert_eq!(Count::read(&s).total, v.len());
            let kept = tasks::write(&v);
            let w = Widget { opts: [("items".to_string(), kept.clone())].into(), ..Default::default() };
            let again = items(&w);
            assert_eq!(again.len(), v.len(), "a task lost: {kept:?}");
            assert_eq!(tasks::write(&again), kept, "stored again, another list");
            let pick = |i: usize| b.get(i).copied().unwrap_or(0) as usize;
            let shown: Vec<usize> = (0..v.len()).filter(|i| pick(*i) % 3 != 0).collect();
            if let Some(r) = reordered(v.clone(), pick(1) % 9, &shown, pick(2) % 9) {
                let sorted = |v: Vec<Task>| { let mut v: Vec<String> = v.iter().map(Task::write).collect(); v.sort(); v };
                assert_eq!(sorted(r), sorted(v.clone()), "a task lost while moved");
            }
            if let Some(t) = v.first() {
                assert_eq!(without(v.clone(), pick(3) % 9, &t.text).map(|l| l.len()), Some(v.len() - 1));
            }
            // Ticked, at any time: one that repeats is due after that.
            let now = i64::from_le_bytes(std::array::from_fn(|i| pick(i) as u8)).rem_euclid(50_000_000);
            for mut t in v {
                if t.check(now) {
                    assert!(t.due.is_some_and(|d| d.at() > now), "{t:?} at {now}");
                }
            }
        });
    }
}
