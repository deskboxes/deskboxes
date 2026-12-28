//! A–Z boxes: the icons in name order (Explorer's natural order: "File 2" before "File 10").
//! Two quiet helpers, each can be turned off (Settings › A–Z index):
//! - the letter bar: a row of the box's first letters under its title, set like the title (in
//!   the middle, or on the left). The letter you are at is bright with a short accent line under
//!   it that glides when you scroll; the others are dim. Click a letter, or drag along the row,
//!   to jump there.
//! - letter dividers: each letter's icons start on a row of their own, under a divider with the
//!   letter and a line across the box (as the Start menu's list of apps), so you can see where
//!   each letter starts while scrolling.
//! The icons keep the box's full width and even grid. Only the display is sorted: the box's own
//! order is kept for when A–Z is turned off.

use crate::app::{accent_on, ease_out, header_of, App, PAD};
use deskboxes_core::*;
use deskboxes_render::{self as r, rgba, Color, Dc, RectF};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

/// Height of the letter bar.
pub const AZ_BAR_H: f32 = 22.0;
/// Room for one letter (less when there are many; below `DENSE_STEP` every other one is a dot).
const STEP: f32 = 19.0;
const DENSE_STEP: f32 = 11.0;
/// The accent line gliding to another letter, s.
const IND_SLIDE_S: f32 = crate::pace::NORMAL;
/// Height of a letter divider.
pub const DIV_H: f32 = 26.0;

/// One letter's icons in an A–Z box with dividers: shown indexes `start..end`, its divider `y`
/// below the top of the icons (unscrolled).
#[derive(Clone, Copy, Debug)]
pub struct Section {
    pub letter: char,
    pub start: usize,
    pub end: usize,
    pub y: f32,
}

/// Lays out letter sections: `firsts` (letter, first index) of `n` icons, `cols` a row.
pub fn sections(firsts: &[(char, usize)], n: usize, cols: usize, cell_h: f32) -> Vec<Section> {
    let cols = cols.max(1);
    let mut y = 0.0;
    let mut v = Vec::with_capacity(firsts.len());
    for (i, (c, start)) in firsts.iter().enumerate() {
        let end = firsts.get(i + 1).map(|f| f.1).unwrap_or(n).max(*start);
        v.push(Section { letter: *c, start: *start, end, y });
        y += DIV_H + (end - start).div_ceil(cols) as f32 * cell_h;
    }
    v
}

/// The height of laid-out sections.
pub fn sections_h(s: &[Section], cols: usize, cell_h: f32) -> f32 {
    s.last().map(|l| l.y + DIV_H + (l.end - l.start).div_ceil(cols.max(1)) as f32 * cell_h).unwrap_or(0.0)
}

static BAR: AtomicBool = AtomicBool::new(true);

/// Settings › A–Z index › Letter bar.
pub fn set_bar(on: bool) {
    BAR.store(on, Ordering::Relaxed);
}

/// Room the letter bar takes under a box's title.
pub fn bar_h(b: &BoxModel) -> f32 {
    if b.az && BAR.load(Ordering::Relaxed) {
        AZ_BAR_H
    } else {
        0.0
    }
}

fn rf(x: Rect) -> RectF {
    RectF {
        left: x.x,
        top: x.y,
        right: x.right(),
        bottom: x.bottom(),
    }
}

/// What puts `name` in Explorer's order: Windows' sort key, compared byte by byte. (Not
/// StrCmpLogicalW: it has "m2" before "m10", "m10" before "m²" and "m²" before "m2", and Rust's
/// sort panics on an order that goes in a circle.)
fn explorer_key(name: &str) -> Vec<u8> {
    use windows::Win32::Globalization::*;
    let name: Vec<u16> = name.encode_utf16().collect();
    let map = |to: Option<&mut [u16]>| unsafe {
        LCMapStringEx(windows::core::PCWSTR::null(), LCMAP_SORTKEY | (SORT_DIGITSASNUMBERS | LINGUISTIC_IGNORECASE).0, &name, to, None, None, windows::Win32::Foundation::LPARAM(0))
    };
    if name.is_empty() {
        return vec![];
    }
    // (Its length is in bytes.)
    let mut key = vec![0u16; map(None).max(0) as usize];
    let n = map(Some(&mut key)).max(0) as usize;
    key.into_iter().flat_map(u16::to_le_bytes).take(n).collect()
}

/// The index letter of a name: its first character when that is a letter (without accents:
/// "Ł" → "L"), else "#" (digits and symbols: "2025 plan", "#tags").
pub fn initial(name: &str) -> char {
    let Some(c) = name.chars().next().filter(|c| c.is_alphabetic()) else { return '#' };
    let f = crate::search::fold(&c.to_string());
    f.chars().next().map(|c| c.to_uppercase().next().unwrap_or(c)).filter(|c| c.is_alphabetic()).unwrap_or('#')
}

/// A tab's shown order, cached until its items or any item's name change: an A–Z box sorts
/// hundreds of names, and that order is needed several times per frame and per pointer move.
pub struct Shown {
    /// What it was made for: the icons' generation, A–Z, the search filter's generation, and
    /// the tab's items then (compared key by key: no hashing of every name on each look).
    pub meta: (u64, bool, Option<u64>),
    pub src: std::rc::Rc<Vec<ItemKey>>,
    pub keys: std::rc::Rc<Vec<ItemKey>>,
    /// Each letter and the index of its first icon (A–Z boxes).
    pub firsts: std::rc::Rc<Vec<(char, usize)>>,
}

impl App {
    fn shown(&self, b: &BoxModel, tab: &Tab) -> (std::rc::Rc<Vec<ItemKey>>, std::rc::Rc<Vec<(char, usize)>>) {
        if let Some(m) = self.paint_memo.borrow().as_ref() {
            if let Some(r) = m.get(&tab.id) {
                return r.clone();
            }
        }
        let r = self.shown_checked(b, tab);
        if let Some(m) = self.paint_memo.borrow_mut().as_mut() {
            m.insert(tab.id, r.clone());
        }
        r
    }

    fn shown_checked(&self, b: &BoxModel, tab: &Tab) -> (std::rc::Rc<Vec<ItemKey>>, std::rc::Rc<Vec<(char, usize)>>) {
        // "Hide the others" while searching: only the matches, closed up.
        let only = self.search_shown_filter(b);
        let meta = (self.items_gen, b.az, only.map(|(g, _)| g));
        if let Some(s) = self.shown_cache.borrow().get(&tab.id) {
            // (Same length first; equal keys compare as bytes, far cheaper than hashing them.)
            if s.meta == meta && s.src.len() == tab.items.len() && *s.src == tab.items {
                return (s.keys.clone(), s.firsts.clone());
            }
        }
        let mut v: Vec<ItemKey> = tab.items.iter().filter(|k| self.items.contains_key(*k) && only.is_none_or(|(_, set)| set.contains(*k))).cloned().collect();
        let mut firsts = vec![];
        if b.az {
            v.sort_by_cached_key(|k| explorer_key(&self.items[k].display_name));
            for (i, k) in v.iter().enumerate() {
                let c = initial(&self.items[k].display_name);
                if !firsts.iter().any(|l: &(char, usize)| l.0 == c) {
                    firsts.push((c, i));
                }
            }
        }
        let keys = std::rc::Rc::new(v);
        // (An ordinary tab whose icons are all there shows its items as they are: one copy.)
        let src = if *keys == tab.items { keys.clone() } else { std::rc::Rc::new(tab.items.clone()) };
        let s = Shown { meta, src, keys, firsts: std::rc::Rc::new(firsts) };
        let out = (s.keys.clone(), s.firsts.clone());
        self.shown_cache.borrow_mut().insert(tab.id, s);
        out
    }

    /// A tab's icons as shown: present on disk, by name in an A–Z box.
    pub fn shown_items(&self, b: &BoxModel, tab: &Tab) -> std::rc::Rc<Vec<ItemKey>> {
        self.shown(b, tab).0
    }

    /// Each letter of the active tab and the index of its first icon.
    fn az_firsts(&self, b: &BoxModel) -> Vec<(char, usize)> {
        let Some(tab) = b.active() else { return vec![] };
        if !b.az {
            return vec![];
        }
        (*self.shown(b, tab).1).clone()
    }

    /// An A–Z box's letter sections when it shows dividers (Settings › A–Z index).
    pub fn az_sections(&self, b: &BoxModel) -> Option<Vec<Section>> {
        if !b.az || !self.settings.az.letter_tags {
            return None;
        }
        let tab = b.active()?;
        let (items, firsts) = self.shown(b, tab);
        let items = match &self.box_room {
            Some((id, _, order)) if *id == b.id => order.clone(),
            _ => items,
        };
        if firsts.is_empty() {
            return None;
        }
        Some(sections(&firsts, items.len(), self.box_cols(b), self.metrics(Some(b)).cell_h))
    }

    /// The letter dividers in view: the letter, then a thin line across the box.
    pub fn paint_az_dividers(&self, dc: &Dc, b: &BoxModel, vis: Rect, dy: f32, text: Color, shadow: bool, alpha: f32) -> r::R<()> {
        let Some(secs) = self.az_sections(b) else { return Ok(()) };
        let c = App::content_rect(b);
        let top = c.y + 2.0 - self.shown_scroll(b.id) + dy;
        let x0 = c.x + PAD + 4.0;
        let x1 = c.right() - PAD - 4.0;
        for s in &secs {
            let y = top + s.y;
            if y + DIV_H < vis.y || y > vis.bottom() {
                continue;
            }
            let mid = y + DIV_H / 2.0;
            let mut lx = x0;
            // Privacy mode: the line only (no first letters of the names).
            if !self.hides_names() {
                if let Ok(l) = self.gpu.label(&self.az_bar_on_tf, &s.letter.to_string(), 40.0, DIV_H, 0, true) {
                    let h = r::text_height(&l);
                    let w = r::text_width(&l);
                    let col = Color { a: text.a * 0.9 * alpha * self.privacy_opacity(self.settings.privacy.names).0, ..text };
                    // (The label is centered in its 40: the letter itself starts at x0.)
                    let x = x0 - (40.0 - w) / 2.0;
                    if shadow {
                        r::draw_text_soft(dc, &l, x, mid - h / 2.0 - 1.0, col)?;
                    } else {
                        r::draw_text(dc, &l, x, mid - h / 2.0 - 1.0, col)?;
                    }
                    lx = x0 + w + 8.0;
                }
            }
            if x1 > lx {
                r::fill_rect(dc, rf(Rect::new(lx, mid - 0.5, x1 - lx, 1.0)), Color { a: text.a * 0.28 * alpha, ..text })?;
            }
        }
        Ok(())
    }

    /// The letter bar of an open A–Z box (in the box as it is laid out).
    fn az_bar(&self, b: &BoxModel) -> Option<Rect> {
        (bar_h(b) > 0.0 && self.fully_open(b) && b.rect.h >= header_of(b) + AZ_BAR_H).then(|| Rect::new(b.rect.x + PAD, b.rect.y + header_of(b), b.rect.w - 2.0 * PAD, AZ_BAR_H))
    }

    /// The bar's letters, the first icon having each, and the room each takes: evenly spaced,
    /// set like the title (in the middle, or level with the icons on the left).
    pub(crate) fn az_letters(&self, b: &BoxModel) -> Vec<(char, usize, Rect)> {
        let Some(bar) = self.az_bar(b) else { return vec![] };
        let letters = self.az_firsts(b);
        if letters.is_empty() {
            return vec![];
        }
        let n = letters.len() as f32;
        let step = (bar.w / n).min(STEP);
        let left = if self.look_of(b).align == "left" { bar.x + 2.0 } else { bar.x + (bar.w - step * n) / 2.0 };
        letters.into_iter().enumerate().map(|(i, (c, ix))| (c, ix, Rect::new(left + i as f32 * step, bar.y, step, bar.h))).collect()
    }

    /// The box whose letter bar is under `p`.
    pub fn az_bar_at(&self, p: Pt) -> Option<u32> {
        let (b, _) = self.box_at(p, 0.0, None)?;
        let bar = self.az_bar(b)?;
        let letters = self.az_letters(b);
        let (first, last) = (letters.first()?.2, letters.last()?.2);
        (bar.contains(p) && p.x >= first.x - 4.0 && p.x <= last.right() + 4.0).then_some(b.id)
    }

    /// Jump to the letter nearest to `x` on the bar (a click, or dragging along it).
    pub fn az_jump(&mut self, id: u32, x: f32) {
        let Some(b) = self.box_by_id(id) else { return };
        let letters = self.az_letters(b);
        let Some((c, ix, _)) = letters.iter().min_by(|a, b| (a.2.x + a.2.w / 2.0 - x).abs().total_cmp(&(b.2.x + b.2.w / 2.0 - x).abs())).copied() else { return };
        let cols = self.box_cols(b);
        let max = self.max_scroll(b);
        let s = match self.az_sections(b).and_then(|v| v.into_iter().find(|s| s.start == ix)) {
            Some(sec) => sec.y.clamp(0.0, max),
            None => ((ix / cols) as f32 * self.metrics(Some(b)).cell_h).clamp(0.0, max),
        };
        self.scroll_to(id, s);
        self.set_az_letter(id, c);
        self.invalidate();
    }

    /// The letter you are at changed: the accent line glides there from where it is drawn now.
    fn set_az_letter(&mut self, id: u32, c: char) {
        if self.az_current(id) == Some(c) {
            return;
        }
        let from = self.box_by_id(id).and_then(|b| self.az_ind_x(b));
        self.az_at = Some((id, c));
        self.az_ind = from.map(|x| (id, x, Instant::now()));
        crate::anim::set(true);
    }

    /// The letter the box is at: the last one jumped or scrolled to, else the one at the top.
    fn az_current(&self, id: u32) -> Option<char> {
        if let Some((b, c)) = self.az_at {
            if b == id {
                return Some(c);
            }
        }
        self.az_top_letter(id)
    }

    fn az_top_letter(&self, id: u32) -> Option<char> {
        let b = self.box_by_id(id)?;
        let tab = b.active()?;
        let s = self.scroll.get(&id).copied().unwrap_or(0.0);
        if let Some(secs) = self.az_sections(b) {
            return secs.iter().rev().find(|x| x.y <= s + DIV_H / 2.0).or(secs.first()).map(|x| x.letter);
        }
        let ch = self.metrics(Some(b)).cell_h.max(1.0);
        let row = ((s + ch * 0.5) / ch).floor() as usize;
        let items = self.shown_items(b, tab);
        items.get((row * self.box_cols(b)).min(items.len().saturating_sub(1))).map(|k| initial(&self.items[k].display_name))
    }

    /// Where the accent line is drawn (its center), gliding.
    fn az_ind_x(&self, b: &BoxModel) -> Option<f32> {
        let cur = self.az_current(b.id)?;
        let to = self.az_letters(b).iter().find(|l| l.0 == cur).map(|l| l.2.x + l.2.w / 2.0)?;
        Some(match self.az_ind {
            Some((id, from, t0)) if id == b.id => from + (to - from) * ease_out(t0.elapsed().as_secs_f32() / IND_SLIDE_S),
            _ => to,
        })
    }

    /// After a scroll: the letter at the top of the box is the one you are at.
    pub fn az_after_scroll(&mut self, id: u32) {
        if !self.box_by_id(id).map(|b| b.az).unwrap_or(false) {
            return;
        }
        if let Some(c) = self.az_top_letter(id) {
            self.set_az_letter(id, c);
        }
    }

    pub fn az_animating(&self) -> bool {
        self.az_ind.map(|(_, _, t0)| t0.elapsed().as_secs_f32() < IND_SLIDE_S).unwrap_or(false)
    }

    /// The letter bar, `dy` below where the box is laid out (a box rolling open), at `alpha`.
    pub fn paint_az_bar(&self, dc: &Dc, b: &BoxModel, text: Color, dy: f32, alpha: f32) -> r::R<()> {
        let letters = self.az_letters(b);
        if letters.is_empty() {
            return Ok(());
        }
        let hover = self.cursor_dip();
        let hover = (self.shown_rect(b).contains(hover) && self.az_bar_at(hover) == Some(b.id)).then_some(hover.x);
        let cur = self.az_current(b.id);
        let dense = letters[0].2.w < DENSE_STEP;
        let (ar, ag, ab) = accent_on(text.r < 0.5);
        for (i, (c, _, rct)) in letters.iter().enumerate() {
            let rct = rct.offset(0.0, dy);
            let cx = rct.x + rct.w / 2.0;
            let on = cur == Some(*c);
            let near = hover.map(|x| (x - cx).abs() < rct.w.max(DENSE_STEP) * 0.5).unwrap_or(false);
            // Privacy mode: dots, so the first letters of the names don't show.
            if self.hides_names() || (dense && i % 2 == 1 && !on && !near) {
                let d = 2.5;
                r::fill_round(dc, rf(Rect::new(cx - d / 2.0, rct.y + rct.h / 2.0 - d / 2.0 - 1.0, d, d)), d / 2.0, Color { a: text.a * 0.4 * alpha, ..text })?;
                continue;
            }
            let a = if on { 1.0 } else if near { 0.85 } else { 0.5 };
            let tf = if on { &self.az_bar_on_tf } else { &self.az_bar_tf };
            if let Ok(l) = self.gpu.label(tf, &c.to_string(), rct.w.max(14.0), rct.h, 1, true) {
                let h = r::text_height(&l);
                let w = rct.w.max(14.0);
                r::draw_text(dc, &l, cx - w / 2.0, rct.y + (rct.h - h) / 2.0 - 1.0, Color { a: text.a * a * alpha, ..text })?;
            }
        }
        // You are here: a short accent line under the letter.
        if let Some(x) = self.az_ind_x(b) {
            let w = 10.0;
            let y = b.rect.y + header_of(b) + AZ_BAR_H - 4.0 + dy;
            r::fill_round(dc, rf(Rect::new(x - w / 2.0, y, w, 3.0)), 1.5, rgba(ar, ag, ab, alpha))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn windows_order(a: &str, b: &str) -> std::cmp::Ordering {
        let w = |s: &str| windows::core::HSTRING::from(s);
        unsafe { windows::Win32::UI::Shell::StrCmpLogicalW(&w(a), &w(b)) }.cmp(&0)
    }

    const NAMES: &str = "a-1|a1|a 1|co-op|coop|CO-OP 2|żółć|zolc|Żółć|zółc|'a|a'a|_x|(1)|1.|01|1|10|2|ß|ss|日本|-|--|!|~|file (2)|file 2|File 10|file2|file10|file 02|\
        File 2.txt|file 2 (1).txt|New folder|New folder (2)|New folder (10)|new_folder|new-folder|New.folder|é|e|É|Łódź|Lodz|łódź|A|B|b|Z|ź|ż|ą|IMG_0042.JPG|IMG_42.JPG|\
        IMG_0100.JPG|IMG-7|1.10.2024|1.2.2024|2024-01-05|2024-1-06|v1.10|v1.9|#x|@x|$1|100%|a b|ab|a_b|a.b|a+b|a,b|a;b|a&b|a=b|x (copy)|x - Copy|x - Copy (2)|x";

    #[test]
    fn names_are_in_explorers_order() {
        let names: Vec<&str> = NAMES.split('|').collect();
        for a in &names {
            for b in &names {
                assert_eq!(explorer_key(a).cmp(&explorer_key(b)), windows_order(a, b), "{a:?} {b:?}");
            }
        }
    }

    #[test]
    fn square_meters_do_not_stop_the_sort() {
        // (What StrCmpLogicalW says: a circle.)
        assert!(windows_order("m2 x", "m10 y").is_lt() && windows_order("m10 y", "m² plan").is_lt() && windows_order("m² plan", "m2 x").is_lt());
        let names: Vec<String> = (0..40).map(|i| format!("Flat {} {}", 10 + i * 7 % 40, ["m2", "m10", "m²"][i % 3])).chain(["m2 x", "m10 y", "m² plan"].map(String::from)).collect();
        for first in 0..names.len() {
            let mut v = names.clone();
            v.rotate_left(first);
            v.sort_by_cached_key(|n| explorer_key(n));
            assert!(v.windows(2).all(|w| explorer_key(&w[0]) <= explorer_key(&w[1])));
        }
    }

    /// A box in A–Z order, whatever its files are called: no crash, and Explorer's order where
    /// that is one.
    #[test]
    fn fuzz_explorer_order() {
        deskboxes_fuzz::Fuzz::bytes("explorer_order").seed(NAMES.replace('|', "\n")).seed("m2 x\nm10 y\nm² plan").words(&["-", "'", "_", " ", "0", "1", "²", "½", "\u{ad}", "\u{200b}", "\n"]).max_len(1500).run(|b| {
            let s = String::from_utf8_lossy(b).replace('\0', "");
            let mut v: Vec<&str> = s.split('\n').collect();
            v.sort_by_cached_key(|n| explorer_key(n));
            let plain = |s: &str| s.chars().all(|c| c.is_ascii_alphanumeric() || c == ' ' || c == '.');
            for w in v.windows(2).filter(|w| plain(w[0]) && plain(w[1])) {
                assert!(windows_order(w[0], w[1]).is_le(), "{:?} before {:?}", w[0], w[1]);
            }
            for n in v {
                let c = initial(n);
                assert!(c == '#' || c.is_alphabetic());
            }
        });
    }
}
