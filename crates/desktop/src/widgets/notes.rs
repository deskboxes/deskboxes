//! A note and a to-do list, typed into on the desktop.
//!
//! A note is a header (an icon, its title, buttons while pointed at) over its text, formatted
//! (`notefmt`), on plain, sticky-note or lined paper; a long one scrolls. A click opens the
//! rich text box over it (see `edit.rs`); a click on the title renames it. A to-do list is a heading with how many are left, a row per
//! task (a round check box, the task, struck through once done; pointed at, a cross at its end
//! deletes it) and an "Add a task" row; the
//! wheel scrolls a long list. Tasks are kept in the widget's "items" option, one a line:
//! "1\t…" done, "0\t…" not.

use super::edit::EditWhat;
use super::notefmt::{parse, toggle_line, Ink, Parsed};
use super::gfx::{alpha, mix, polyline, seg, Face};
use super::{ease_out_back, on, size_of, Look, Part};
use deskboxes_core::Pt;
use crate::app::App;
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

const PAD: f32 = 16.0;
/// The to-do list's heading, and each row.
const HEAD: f32 = 44.0;
const POP_S: f32 = 0.32;
/// Room at a task's end for the cross that deletes it.
const DEL_W: f32 = 24.0;

pub fn items(w: &Widget) -> Vec<(bool, String)> {
    w.opt("items")
        .split('\n')
        .filter(|l| !l.trim().is_empty())
        .map(|l| match l.split_once('\t') {
            Some((d, t)) => (d == "1", t.to_string()),
            None => (false, l.to_string()),
        })
        .collect()
}

pub fn store(v: &[(bool, String)]) -> String {
    v.iter().map(|(d, t)| format!("{}\t{}", if *d { 1 } else { 0 }, t.replace(['\t', '\n', '\r'], " ").trim())).collect::<Vec<_>>().join("\n")
}

/// The list without the task pressed: the `i`th if it still has that text, or wherever it is by
/// now (what was being typed may have taken a task above it out). None: it is gone.
fn without(mut v: Vec<(bool, String)>, i: usize, text: &str) -> Option<Vec<(bool, String)>> {
    let at = if v.get(i).is_some_and(|t| t.1 == text) { i } else { v.iter().position(|t| t.1 == text)? };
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
    pub y: f32,
    /// Where in its row it was held.
    grab: f32,
}

/// The list with the task at `from` put at `slot` among the `shown` others (the tasks shown,
/// without it; the end: after the last of them). None: it stays where it is.
fn reordered(mut v: Vec<(bool, String)>, from: usize, shown: &[usize], slot: usize) -> Option<Vec<(bool, String)>> {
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
pub const HEAD_H: f32 = 40.0;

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
#[derive(Clone)]
pub struct NoteLay {
    pub l: TextLayout,
    pub p: Parsed,
    pub h: f32,
    pub size: f32,
    /// Lined paper: each line's height (0: as the text's).
    pub pitch: f32,
}

fn line_metrics(l: &TextLayout) -> Vec<DWRITE_LINE_METRICS> {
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

/// A note's own text size (DIPs), for the widget's size.
pub fn note_base_size(w: &Widget) -> f32 {
    match size_of(w) {
        "s" => 13.0,
        "l" => 15.0,
        _ => 14.0,
    }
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
    if size_of(w) == "s" {
        30.0
    } else {
        34.0
    }
}

impl App {
    // ---------------------------------------------------------------- the note

    /// A note laid out `width` wide (kept until its text or look changes).
    fn note_lay(&self, w: &Widget, width: f32) -> Option<NoteLay> {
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
                let _ = l.SetFontWeight(DWRITE_FONT_WEIGHT(weight.max(if *level == 1 { 650 } else { 600 })), range(r));
            }
            for r in &p.bold {
                let _ = l.SetFontWeight(DWRITE_FONT_WEIGHT(weight.max(700)), range(r));
            }
            for r in &p.italic {
                let _ = l.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, range(r));
            }
            for r in p.strike.iter().chain(p.checks.iter().filter(|c| c.done).map(|c| &c.text)).filter(|r| r.end > r.start) {
                let _ = l.SetStrikethrough(true, range(r));
            }
            l
        };
        let h = r::text_height(&l);
        let nl = NoteLay { l, p, h, size, pitch: if lined { pitch } else { 0.0 } };
        self.wid.note_lays.borrow_mut().insert(w.id, (key, nl.clone()));
        Some(nl)
    }

    /// Where a note's text goes in `rc`: its layout, the part of the widget it shows through
    /// (under the header), the text's top (scrolled), and how far it scrolls.
    fn note_view(&self, w: &Widget, rc: Rect) -> Option<(NoteLay, Rect, f32, f32)> {
        if w.opt("note").trim().is_empty() {
            return None;
        }
        let nl = self.note_lay(w, rc.w - 2.0 * PAD)?;
        let view = Rect::new(0.0, HEAD_H + 1.0, rc.w, rc.h - HEAD_H - 1.0 - 6.0);
        let max = (nl.h - (view.h - 14.0)).max(0.0);
        let off = self.wid.note_scroll.get(&w.id).copied().unwrap_or(0.0).clamp(0.0, max);
        Some((nl, view, view.y + 8.0 - off, max))
    }

    /// A note's check boxes laid out: (its line, centre x, centre y, side, ticked).
    fn note_boxes(nl: &NoteLay, top: f32) -> Vec<(usize, f32, f32, f32, bool)> {
        let lines = line_metrics(&nl.l);
        nl.p.checks
            .iter()
            .filter_map(|c| {
                let (mut x, mut y, mut m) = (0.0f32, 0.0f32, DWRITE_HIT_TEST_METRICS::default());
                unsafe { nl.l.HitTestTextPosition(c.at, false, &mut x, &mut y, &mut m) }.ok()?;
                // The line it is on: its baseline.
                let (mut ly, mut pos) = (0.0f32, 0u32);
                let mut base = y + m.height * 0.78;
                for lm in &lines {
                    if c.at < pos + lm.length {
                        base = ly + lm.baseline;
                        break;
                    }
                    pos += lm.length;
                    ly += lm.height;
                }
                let side = (nl.size * 0.98).round();
                Some((c.line, PAD + x + nl.size * 0.5, top + base - nl.size * 0.34, side, c.done))
            })
            .collect()
    }

    /// "Edited 5 min ago", when the note shows when it was last written in.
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
    fn note_tools(rc: Rect) -> [(Rect, u8, &'static str); 2] {
        let (s, y) = (28.0, (HEAD_H - 28.0) / 2.0);
        let x = rc.w - PAD + 6.0 - 2.0 * s - 2.0;
        [(Rect::new(x, y, s, s), 0, "\u{E70F}"), (Rect::new(x + s + 2.0, y, s, s), 1, "\u{E8C8}")]
    }

    fn note_title<'a>(&self, w: &'a Widget) -> &'a str {
        if w.opt("title").trim().is_empty() { deskboxes_i18n::t(self.lang, deskboxes_i18n::S::WNote) } else { w.opt("title") }
    }

    pub(super) fn paint_note(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        let paper = paper(w);
        let black = rgba(0, 0, 0, 1.0);
        let sh = self.shapes()?;
        // The header: a band (a darker strip of a sticky note's paper), a hairline under it.
        if look.bg != super::Bg::None {
            let band = match paper {
                Some(p) => mix(p, black, 0.055),
                None => alpha(look.fg, if look.light { 0.035 } else { 0.05 }),
            };
            super::gfx::round_clipped(dc, &self.gpu.factory, rc, super::widget_radius(w), || r::fill_rect(dc, r::rect(0.0, 0.0, rc.w, HEAD_H), band))?;
        }
        let hair = if paper.is_some() { rgba(0, 0, 0, 0.09) } else { alpha(look.fg, 0.1) };
        r::fill_rect(dc, r::rect(0.0, HEAD_H, rc.w, 1.0), hair)?;
        // A sticky note's folded corner.
        if let Some(p) = paper {
            let (x, y) = (rc.w - EAR, rc.h - EAR);
            let flap = polyline(&self.gpu.factory, &[(x, rc.h), (x, y + 3.0), (x + 3.0, y), (rc.w, y)], true)?;
            let shade = Paint::linear(x, y, x + EAR * 0.5, y + EAR * 0.5, &[(0.0, mix(p, black, 0.06)), (1.0, mix(p, black, 0.2))]);
            super::gfx::fill(dc, &flap, &shade)?;
            seg(dc, x + 0.5, rc.h - 0.5, rc.w - 0.5, y + 0.5, rgba(0, 0, 0, 0.12), 1.0, &sh.round)?;
        }
        let editing = self.editing(w.id);
        let hovered = self.wid.hover.is_some_and(|(h, _)| h == w.id);
        let hov = self.wid.hover.filter(|(h, _)| *h == w.id).and(self.wid.hover_part);
        // Its title, after a note's icon; on the right, while pointed at, its buttons, else when
        // it was edited.
        if editing != Some(EditWhat::Title) {
            let icon = match paper {
                Some(p) => mix(p, black, 0.5),
                None => look.accent,
            };
            self.glyph(dc, "\u{E70B}", 14.0, PAD + 6.0, HEAD_H / 2.0, icon)?;
            if hov == Some(Part::Title) {
                r::fill_round(dc, super::gfx::rf(Rect::new(PAD + 16.0, 7.0, (self.text_width(self.note_title(w), Face::Text, 13.5, 600) + 14.0).min(rc.w - 2.0 * PAD - 80.0), HEAD_H - 14.0)), 5.0, alpha(look.fg, 0.07))?;
            }
            self.text(dc, self.note_title(w), Face::Text, 13.5, 600, PAD + 23.0, HEAD_H / 2.0 + 4.8, 0.0, rc.w - 2.0 * PAD - 96.0, look.fg)?;
        }
        if hovered {
            for (b, k, g) in Self::note_tools(rc) {
                let lit = hov == Some(Part::Tool(k));
                if lit {
                    r::fill_round(dc, super::gfx::rf(b), 6.0, alpha(look.fg, 0.08))?;
                }
                self.glyph(dc, g, 14.0, b.x + b.w / 2.0, b.y + b.h / 2.0, if lit { look.fg } else { look.fg2 })?;
            }
        } else if let Some(t) = self.note_stamp(w) {
            self.text(dc, &t, Face::Small, 11.0, 400, rc.w - PAD, HEAD_H / 2.0 + 4.0, 1.0, rc.w / 2.0 - PAD, look.fg3)?;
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
        let Some((nl, view, top, max)) = self.note_view(w, rc) else {
            if lined {
                let size = note_size(w);
                rules(HEAD_H + 9.0, size, (size * 1.75).round(), rc.h - 4.0)?;
            }
            let t = deskboxes_i18n::t(self.lang, deskboxes_i18n::S::WClickToWriteANote);
            let cy = HEAD_H + (rc.h - HEAD_H) / 2.0;
            if !lined {
                self.widget_mark(dc, "\u{E70F}", rc.w / 2.0, cy - 15.0, look)?;
            }
            self.text(dc, t, Face::Text, 12.5, 500, rc.w / 2.0, cy + if lined { 4.0 } else { 29.0 }, 0.5, rc.w - 24.0, look.fg2)?;
            return Ok(());
        };
        let off = view.y + 8.0 - top;
        super::gfx::faded(dc, view, 18.0, off > 0.5, off < max - 0.5, || {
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
            let done: Vec<(u32, u32)> = nl.p.checks.iter().filter(|c| c.done && c.text.end > c.text.start).map(|c| (c.text.start, c.text.end - c.text.start)).collect();
            if !done.is_empty() {
                groups.push((look.fg3, done));
            }
            let colors = (!groups.is_empty()).then(|| std::rc::Rc::new(Recolored { groups }));
            dc.text(&nl.l, PAD, top, look.fg, false, colors)?;
            let pop = self.wid.todo_pop.get(&w.id).copied();
            let pop_t = if self.moves(w) { self.anim_t(w.id, "check") } else { 1.0 };
            for (line, cx, cy, side, done) in Self::note_boxes(&nl, top) {
                let half = side / 2.0;
                if done {
                    let k = if pop == Some(line) { ease_out_back(pop_t) } else { 1.0 };
                    let hk = half * k.max(0.0);
                    r::fill_round(dc, r::rect(cx - hk, cy - hk, 2.0 * hk, 2.0 * hk), 4.0 * k.max(0.0), look.accent)?;
                    let s = side / 17.0;
                    let tick = [(cx - 4.0 * s, cy + 0.2 * s), (cx - 1.2 * s, cy + 3.0 * s), (cx + 4.2 * s, cy - 3.0 * s)];
                    let g = polyline(&self.gpu.factory, &tick, false)?;
                    super::gfx::stroke_c(dc, &g, alpha(look.on_accent, k.clamp(0.0, 1.0)), 1.6, &sh.round)?;
                } else {
                    let ring = if hov == Some(Part::Check(line)) { look.fg } else { look.fg2 };
                    r::stroke_round(dc, r::rect(cx - half + 0.7, cy - half + 0.7, side - 1.4, side - 1.4), 3.5, ring, 1.4)?;
                }
            }
            Ok(())
        })
    }

    /// A note's title and header buttons, its check boxes, then the rest of it (a click there
    /// writes in it).
    pub(super) fn note_parts(&self, w: &Widget, rc: Rect) -> Vec<(Rect, Part)> {
        let mut v: Vec<(Rect, Part)> = Self::note_tools(rc).iter().map(|(b, k, _)| (*b, Part::Tool(*k))).collect();
        let tw = (self.text_width(self.note_title(w), Face::Text, 13.5, 600) + 14.0).min(rc.w - 2.0 * PAD - 80.0);
        v.push((Rect::new(PAD + 16.0, 4.0, tw, HEAD_H - 8.0), Part::Title));
        if let Some((nl, view, top, _)) = self.note_view(w, rc) {
            for (line, cx, cy, side, _) in Self::note_boxes(&nl, top) {
                let b = Rect::new(cx - side / 2.0 - 5.0, cy - side / 2.0 - 5.0, side + 10.0, side + 10.0);
                if b.y >= view.y - 2.0 && b.bottom() <= view.bottom() + 2.0 {
                    v.push((b, Part::Check(line)));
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
                if ticked {
                    self.wid.todo_pop.insert(w.id, line);
                    self.anim_start(w.id, "check", POP_S);
                }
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
        let field = Rect::new(at.x + PAD + 14.0, at.y + 6.0, at.w - 2.0 * PAD - 14.0 - 64.0, HEAD_H - 12.0);
        let title = w.opt("title").to_string();
        self.widget_edit_open(&w, EditWhat::Title, field, (6.0, 0.0), &title, 13.5, &look);
    }

    /// The wheel over a long note: it scrolls. False: it can't (any further).
    pub(super) fn note_scroll(&mut self, id: u32, by: f32) -> bool {
        let Some(w) = self.widget_by_id(id).cloned() else { return false };
        let (dw, dh) = super::dims(&w);
        self.set_font(w.opt("font"));
        let Some((_, view, top, max)) = self.note_view(&w, Rect::new(0.0, 0.0, dw, dh)) else { return false };
        if max <= 0.0 {
            return false;
        }
        let off = view.y + 8.0 - top;
        let to = (off + by * 48.0).clamp(0.0, max);
        if (to - off).abs() < 0.01 {
            return false;
        }
        self.wid.note_scroll.insert(id, to);
        self.widget_redraw();
        true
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
        self.widget_edit_open(&w, EditWhat::Note, at, (PAD, 9.0), &text, note_size(&w), &look);
    }

    /// What was typed into widget `id`'s text box, kept.
    pub(super) fn widget_typed(&mut self, id: u32, what: EditWhat, text: &str) {
        match what {
            EditWhat::Note => {
                let t = text.trim_end().replace("\r\n", "\n");
                if self.widget_by_id(id).is_some_and(|w| w.opt("note") != t) {
                    self.widget_set_opt(id, "edited", &unix_now().to_string());
                }
                self.widget_set_opt(id, "note", &t);
            }
            EditWhat::Title => {
                let t = text.split_whitespace().collect::<Vec<_>>().join(" ");
                self.widget_set_opt(id, "title", &t);
            }
            EditWhat::Task(i) => {
                let Some(w) = self.widget_by_id(id) else { return };
                let mut v = items(w);
                let t = text.trim().to_string();
                match i {
                    // (Emptied: the task goes.)
                    Some(i) if i < v.len() => {
                        if t.is_empty() {
                            v.remove(i);
                        } else {
                            v[i].1 = t;
                        }
                    }
                    None if !t.is_empty() => v.push((false, t)),
                    _ => return,
                }
                self.widget_set_opt(id, "items", &store(&v));
                if i.is_none() {
                    // (The new one in view.)
                    let shown = self.todo_shown(id);
                    let fit = self.todo_fit(id);
                    self.wid.todo_scroll.insert(id, (shown.len() + 1).saturating_sub(fit));
                }
            }
        }
    }

    // ---------------------------------------------------------------- the to-do list

    /// The tasks shown (by their index in the list): all, or those not done.
    fn todo_shown(&self, id: u32) -> Vec<usize> {
        let Some(w) = self.widget_by_id(id) else { return vec![] };
        let hide = on(w, "hidedone", false);
        items(w).iter().enumerate().filter(|(_, (d, _))| !(hide && *d)).map(|(i, _)| i).collect()
    }

    /// How many rows fit (the "Add a task" row among them).
    fn todo_fit(&self, id: u32) -> usize {
        let Some(w) = self.widget_by_id(id) else { return 1 };
        let h = super::dims(w).1;
        (((h - HEAD - 6.0) / row_h(w)).floor() as usize).max(1)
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

    /// The rows in view: (row's top, the task's index or None for "Add a task").
    fn todo_rows(&self, w: &Widget) -> Vec<(f32, Option<usize>)> {
        let shown = self.todo_order(w.id);
        let fit = self.todo_fit(w.id);
        let all: Vec<Option<usize>> = shown.into_iter().map(Some).chain(std::iter::once(None)).collect();
        let off = self.wid.todo_scroll.get(&w.id).copied().unwrap_or(0).min(all.len().saturating_sub(fit));
        all.into_iter().skip(off).take(fit).enumerate().map(|(k, i)| (HEAD + k as f32 * row_h(w), i)).collect()
    }

    pub(super) fn todo_parts(&self, w: &Widget, rc: Rect) -> Vec<(Rect, Part)> {
        let rh = row_h(w);
        let mut v = vec![];
        for (y, i) in self.todo_rows(w) {
            match i {
                Some(i) => {
                    v.push((Rect::new(PAD - 6.0, y, 30.0, rh), Part::Check(i)));
                    v.push((Rect::new(rc.w - PAD - DEL_W, y, DEL_W + 6.0, rh), Part::Del(i)));
                    v.push((Rect::new(PAD + 24.0, y, rc.w - 2.0 * PAD - 24.0 - DEL_W, rh), Part::Row(i)));
                }
                None => v.push((Rect::new(PAD - 6.0, y, rc.w - 2.0 * PAD + 12.0, rh), Part::Setup)),
            }
        }
        v
    }

    pub(super) fn paint_todo(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        let l = self.lang;
        let all = items(w);
        let left = all.iter().filter(|(d, _)| !d).count();
        let title = if w.opt("title").is_empty() { deskboxes_i18n::t(l, deskboxes_i18n::S::WToDo) } else { w.opt("title") };
        let count = left > 0 && on(w, "count", true);
        let width = rc.w - 2.0 * PAD - if count { 40.0 } else { 0.0 };
        let icon = if width >= 160.0 {
            self.glyph(dc, "\u{E8FD}", 16.0, PAD + 8.0, 24.0, look.accent)?;
            24.0
        } else {
            0.0
        };
        self.text(dc, title, Face::Text, 15.0, 600, PAD + icon, 29.0, 0.0, width - icon, look.fg)?;
        if count {
            let n = left.to_string();
            let tw = self.text_width(&n, Face::Text, 11.5, 600);
            let pw = (tw + 14.0).max(22.0);
            let pill = Rect::new(rc.w - PAD - pw, 15.0, pw, 20.0);
            r::fill_round(dc, super::gfx::rf(pill), 10.0, look.accent)?;
            self.text(dc, &n, Face::Text, 11.5, 600, pill.x + pw / 2.0, 29.0, 0.5, pw, look.on_accent)?;
        }
        if !all.is_empty() {
            let done = (all.len() - left) as f32 / all.len() as f32;
            super::widget_bar(dc, Rect::new(PAD, 40.0, rc.w - 2.0 * PAD, 3.0), done, look.accent, look)?;
        }
        let rh = row_h(w);
        let fs = if size_of(w) == "s" { 13.0 } else { 13.5 };
        let hov = self.wid.hover.filter(|(h, _)| *h == w.id).and(self.wid.hover_part);
        let editing = self.editing(w.id);
        let pop = self.wid.todo_pop.get(&w.id).copied();
        let pop_t = if self.moves(w) { self.anim_t(w.id, "check") } else { 1.0 };
        let sh = self.shapes()?;
        let rows = self.todo_rows(w);
        // A dragged task: its place is left open, and it is drawn last, where the pointer has it.
        let dragged = self.todo_dragged(w.id).cloned();
        let lowest = HEAD + rows.len().saturating_sub(2) as f32 * rh;
        let draw: Vec<(f32, Option<usize>, bool)> = rows
            .iter()
            .filter(|(_, i)| dragged.as_ref().is_none_or(|t| *i != Some(t.from)))
            .map(|(y, i)| (*y, *i, false))
            .chain(dragged.as_ref().filter(|t| t.from < all.len()).map(|t| (t.y.clamp(HEAD, lowest.max(HEAD)), Some(t.from), true)))
            .collect();
        for (y, i, held) in &draw {
            let (y, mid) = (*y, *y + rh / 2.0);
            let row = Rect::new(PAD - 6.0, y + 2.0, rc.w - 2.0 * PAD + 12.0, rh - 4.0);
            let lit = !*held && dragged.is_none() && match (i, hov) {
                (Some(i), Some(Part::Row(j) | Part::Check(j) | Part::Del(j))) => *i == j,
                (None, Some(Part::Setup)) => true,
                _ => false,
            };
            if *held {
                // Lifted: a card of the list's own glass, a little lighter, with a hairline.
                r::fill_round(dc, super::gfx::rf(row), 6.0, {
                    let base = Color { a: 0.96, ..look.tint };
                    mix(base, if look.light { rgba(255, 255, 255, 0.96) } else { Color { a: 0.96, ..look.fg } }, if look.light { 0.7 } else { 0.14 })
                })?;
                r::stroke_round(dc, super::gfx::rf(row.inflate(-0.5)), 6.0, alpha(look.fg, 0.16), 1.0)?;
            } else if lit {
                r::fill_round(dc, super::gfx::rf(row), 6.0, alpha(look.fg, 0.07))?;
            }
            let cx = PAD + 9.0;
            match i {
                None => {
                    if editing == Some(EditWhat::Task(None)) {
                        continue;
                    }
                    self.glyph(dc, "\u{E710}", 12.0, cx, mid, look.accent)?;
                    self.text(dc, deskboxes_i18n::t(l, deskboxes_i18n::S::WAddATask), Face::Text, fs, 400, PAD + 26.0, mid + fs * 0.36, 0.0, rc.w - 2.0 * PAD - 26.0, look.accent)?;
                }
                Some(i) => {
                    let (done, t) = &all[*i];
                    // The check box: a ring, or filled with a tick (springing in once ticked).
                    let k = if pop == Some(*i) { ease_out_back(pop_t) } else { 1.0 };
                    if *done {
                        let rad = 9.0 * k.max(0.0);
                        r::fill_round(dc, r::rect(cx - rad, mid - rad, 2.0 * rad, 2.0 * rad), rad, look.accent)?;
                        let tick = [(cx - 4.0, mid + 0.2), (cx - 1.2, mid + 3.0), (cx + 4.2, mid - 3.0)];
                        let g = polyline(&self.gpu.factory, &tick, false)?;
                        super::gfx::stroke_c(dc, &g, alpha(look.on_accent, k.clamp(0.0, 1.0)), 1.6, &sh.round)?;
                    } else {
                        let ring = if lit && matches!(hov, Some(Part::Check(_))) { look.fg } else { look.fg2 };
                        r::stroke_round(dc, r::rect(cx - 8.5, mid - 8.5, 17.0, 17.0), 8.5, ring, 1.4)?;
                    }
                    if editing == Some(EditWhat::Task(Some(*i))) {
                        continue;
                    }
                    let c = if *done { look.fg3 } else { look.fg };
                    let x = PAD + 26.0;
                    let room = rc.w - x - PAD - if lit { DEL_W } else { 0.0 };
                    let tw = self.text(dc, t, Face::Text, fs, 400, x, mid + fs * 0.36, 0.0, room, c)?;
                    if *done {
                        seg(dc, x, mid - 0.5, x + tw * if pop == Some(*i) { pop_t.min(1.0) } else { 1.0 }, mid - 0.5, look.fg3, 1.2, &sh.round)?;
                    }
                    // Pointed at: a cross at its end deletes it.
                    if lit {
                        let on_it = matches!(hov, Some(Part::Del(_)));
                        let b = Rect::new(rc.w - PAD - DEL_W + 5.0, mid - 11.0, 22.0, 22.0);
                        if on_it {
                            r::fill_round(dc, super::gfx::rf(b), 5.0, alpha(look.fg, 0.1))?;
                        }
                        self.glyph(dc, "\u{E711}", 10.0, b.x + b.w / 2.0, mid, if on_it { look.fg } else { look.fg2 })?;
                    }
                }
            }
        }
        // More above or below: a thin line at that edge.
        let shown = self.todo_shown(w.id).len() + 1;
        if shown > rows.len() {
            let off = self.wid.todo_scroll.get(&w.id).copied().unwrap_or(0).min(shown - rows.len());
            if off > 0 {
                r::fill_rect(dc, r::rect(PAD, HEAD - 1.0, rc.w - 2.0 * PAD, 1.0), look.line)?;
            }
            if off + rows.len() < shown {
                let y = HEAD + rows.len() as f32 * rh;
                r::fill_rect(dc, r::rect(PAD, y.min(rc.h - 4.0), rc.w - 2.0 * PAD, 1.0), look.line)?;
            }
        }
        Ok(())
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
            Some(Part::Row(i) | Part::Check(i) | Part::Del(i)) if w.kind == "todo" => items(w).get(i).map(|t| (w.id, i, t.1.clone())),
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
        self.wid.todo_pop.remove(&id);
        let s = store(&v);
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
        t.0 = !t.0;
        let done = t.0;
        self.widget_set_opt(id, "items", &store(&v));
        if done {
            self.wid.todo_pop.insert(id, i);
            self.anim_start(id, "check", POP_S);
        }
    }

    /// Type a new task (at the list's end, scrolled into view).
    pub(super) fn todo_add(&mut self, id: u32) {
        let shown = self.todo_shown(id).len() + 1;
        let fit = self.todo_fit(id);
        self.wid.todo_scroll.insert(id, shown.saturating_sub(fit));
        self.todo_edit(id, None);
    }

    fn todo_edit(&mut self, id: u32, i: Option<usize>) {
        let Some(w) = self.widget_by_id(id).cloned() else { return };
        let Some((y, _)) = self.todo_rows(&w).into_iter().find(|(_, j)| *j == i) else { return };
        let at = self.widget_rect(&w);
        let look = self.look(&w);
        let text = i.and_then(|i| items(&w).get(i).map(|t| t.1.clone())).unwrap_or_default();
        let fs = if size_of(&w) == "s" { 13.0 } else { 13.5 };
        // The whole row, as wide as its highlight.
        let field = Rect::new(at.x + PAD - 6.0, at.y + y + 2.0, at.w - 2.0 * PAD + 12.0, row_h(&w) - 4.0);
        self.widget_edit_open(&w, EditWhat::Task(i), field, (10.0, 0.0), &text, fs, &look);
    }

    /// The pointer moved while a task is held: past a few pixels it is dragged, its row following
    /// the pointer and the others making room where it would go. False: no task is held.
    pub(super) fn todo_drag_move(&mut self, p: Pt) -> bool {
        let Some((id, start, part, held)) = self.wid.press.as_ref().filter(|pr| pr.resize.is_none() && pr.moving.is_none()).map(|pr| (pr.id, pr.start, pr.part, pr.task.clone())) else { return false };
        let Some(w) = self.widget_by_id(id).filter(|w| w.kind == "todo").cloned() else { return false };
        let at = self.widget_rect(&w);
        let rh = row_h(&w);
        let task = match (held, part) {
            (Some(t), _) => t,
            (None, Some(Part::Row(i) | Part::Check(i))) => {
                if (p.x - start.x).abs().max((p.y - start.y).abs()) <= 4.0 {
                    return true;
                }
                let Some(text) = items(&w).get(i).map(|t| t.1.clone()) else { return false };
                let Some((top, _)) = self.todo_rows(&w).into_iter().find(|(_, j)| *j == Some(i)) else { return false };
                let Some(slot) = self.todo_shown(w.id).iter().position(|j| *j == i) else { return false };
                // (Typing in the list ends first: it knows its task by its place.)
                if self.editing(w.id).is_some() {
                    self.widget_edit_close(true);
                }
                self.wid.hover_part = None;
                TaskDrag { from: i, text, slot, y: top, grab: start.y - at.y - top }
            }
            _ => return false,
        };
        let y = p.y - at.y - task.grab;
        let shown = self.todo_shown(w.id);
        let others = shown.len().saturating_sub(1);
        let off = self.wid.todo_scroll.get(&w.id).copied().unwrap_or(0).min((shown.len() + 1).saturating_sub(self.todo_fit(w.id)));
        let slot = (((y - HEAD) / rh).round().max(0.0) as usize + off).min(others);
        let changed = slot != task.slot;
        if let Some(pr) = self.wid.press.as_mut() {
            pr.task = Some(TaskDrag { slot, y, ..task });
        }
        if changed {
            log::debug!("widget {}: task to {slot}", w.id);
        }
        self.widget_redraw();
        true
    }

    /// Put the task taken from `from` (if it still has `text`) at `slot` among the tasks shown.
    /// One step of Undo.
    pub(super) fn todo_reorder(&mut self, id: u32, from: usize, text: &str, slot: usize) {
        let Some(w) = self.widget_by_id(id) else { return };
        let v = items(w);
        let from = if v.get(from).is_some_and(|t| t.1 == text) { from } else {
            match v.iter().position(|t| t.1 == text) {
                Some(i) => i,
                None => return,
            }
        };
        let shown = self.todo_shown(id);
        let Some(v) = reordered(v, from, &shown, slot) else {
            self.widget_changed();
            return;
        };
        if self.editing(id).is_some() {
            self.widget_edit_close(true);
        }
        self.wid.todo_pop.remove(&id);
        let s = store(&v);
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

    pub(super) fn todo_clear_done(&mut self, id: u32) {
        let Some(w) = self.widget_by_id(id) else { return };
        let v: Vec<(bool, String)> = items(w).into_iter().filter(|(d, _)| !d).collect();
        self.wid.todo_scroll.remove(&id);
        self.widget_set_opt(id, "items", &store(&v));
    }

    /// The wheel over a to-do list, turned by `by` notches toward its end (`down`) or start: its
    /// rows scroll. False: they can't (any further).
    pub(super) fn todo_scroll(&mut self, id: u32, by: i32, down: bool) -> bool {
        let shown = self.todo_shown(id).len() + 1;
        let fit = self.todo_fit(id);
        if shown <= fit {
            return false;
        }
        let cur = self.wid.todo_scroll.get(&id).copied().unwrap_or(0).min(shown - fit) as i32;
        let last = (shown - fit) as i32;
        if (down && cur >= last) || (!down && cur <= 0) {
            return false;
        }
        if by != 0 {
            self.wid.todo_scroll.insert(id, (cur + by).clamp(0, last) as usize);
            self.widget_changed();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(v: &[&str]) -> Vec<(bool, String)> {
        v.iter().map(|t| (false, t.to_string())).collect()
    }

    #[test]
    fn a_task_moves_among_those_shown() {
        let v = list(&["a", "b", "c", "d"]);
        let all = [0, 1, 2, 3];
        let names = |v: Vec<(bool, String)>| v.into_iter().map(|t| t.1).collect::<Vec<_>>().join("");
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
        let v = vec![(false, "a".into()), (true, "a".into())];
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
}
