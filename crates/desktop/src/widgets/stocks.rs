//! Stock prices: a symbol's price, its change today and a line of the day's prices (small),
//! three rows (medium), or one large with its chart over the others (large). A click on a row
//! makes it the large one.

use super::gfx::{alpha, linear, polyline, Face};
use super::{data, size_of, tr, Look, Part};
use crate::app::App;
use deskboxes_core::{Rect, Widget};
use deskboxes_render::{self as r, rgba, Color, Dc};
use windows::core::Interface;

pub const DEFAULT: &str = "^GSPC,^IXIC,AAPL,MSFT,NVDA";

pub fn symbols(w: &Widget) -> Vec<String> {
    let s = if w.opt("symbols").is_empty() { DEFAULT } else { w.opt("symbols") };
    s.split(',').map(|x| x.trim().to_uppercase()).filter(|x| !x.is_empty()).take(8).collect()
}

/// A price with the user's decimal sign and digit grouping.
fn price(x: f64) -> String {
    let dec = if x.abs() >= 10_000.0 { 0 } else { 2 };
    let s = format!("{:.*}", dec, x.abs());
    let (int, frac) = s.split_once('.').map(|(a, b)| (a.to_string(), Some(b.to_string()))).unwrap_or((s.clone(), None));
    let (sep, point) = data::number_signs();
    let mut g = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            g.push_str(&sep);
        }
        g.push(c);
    }
    let mut out = if x < 0.0 { format!("\u{2212}{g}") } else { g };
    if let Some(f) = frac {
        out.push_str(&point);
        out.push_str(&f);
    }
    out
}

fn pct(q: &data::Quote) -> String {
    let p = q.pct();
    let s = format!("{:.2}%", p.abs()).replace('.', &data::number_signs().1);
    if p >= 0.0 {
        format!("+{s}")
    } else {
        format!("\u{2212}{s}")
    }
}

/// An index by its name, a stock by its symbol.
fn title(q: &data::Quote) -> &str {
    if q.symbol.starts_with('^') {
        &q.name
    } else {
        &q.symbol
    }
}

/// Where a large widget's rows of the other symbols start: under the chart, low enough that
/// the rows end at its bottom (three at most).
fn rows_top(n: usize) -> f32 {
    226.0 + (3 - n.saturating_sub(1).min(3)) as f32 * 38.0
}

impl App {
    fn quotes_of(&self, w: &Widget) -> (Option<&Vec<data::Quote>>, Option<&str>) {
        match self.wid.quotes.get(&symbols(w).join(",")) {
            Some(f) => (f.got.as_ref(), f.err.as_deref()),
            None => (None, None),
        }
    }

    fn picked(&self, w: &Widget, n: usize) -> usize {
        w.opt("pick").parse::<usize>().unwrap_or(0).min(n.saturating_sub(1))
    }

    pub(super) fn stocks_parts(&self, w: &Widget, rc: Rect) -> Vec<(Rect, Part)> {
        let (Some(q), _) = self.quotes_of(w) else { return vec![] };
        match size_of(w) {
            "l" => {
                let sel = self.picked(w, q.len());
                let top = rows_top(q.len());
                (0..q.len()).filter(|i| *i != sel).take(3).enumerate().map(|(k, i)| (Rect::new(0.0, top + k as f32 * 38.0, rc.w, 38.0), Part::Row(i))).collect()
            }
            _ => vec![],
        }
    }

    pub(super) fn paint_stocks(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        let l = self.lang;
        let (got, err) = self.quotes_of(w);
        let Some(qs) = got.filter(|q| !q.is_empty()) else {
            let t = if err.is_some() { tr(l, "Can't get prices", "Nie można pobrać notowań") } else { tr(l, "Getting prices…", "Pobieranie notowań…") };
            self.glyph(dc, "\u{E9D2}", 24.0, rc.w / 2.0, rc.h / 2.0 - 12.0, look.fg3)?;
            self.text(dc, t, Face::Text, 13.0, 400, rc.w / 2.0, rc.h / 2.0 + 22.0, 0.5, rc.w - 24.0, look.fg2)?;
            return Ok(());
        };
        let p = 16.0;
        let color = |q: &data::Quote| if q.change() >= 0.0 { look.up } else { look.down };
        match size_of(w) {
            "s" => {
                let q = &qs[self.picked(w, qs.len())];
                self.text(dc, title(q), Face::Text, 14.0, 600, p, 30.0, 0.0, rc.w - 2.0 * p - 14.0, look.fg)?;
                if !q.symbol.starts_with('^') {
                    self.text(dc, &q.name, Face::Text, 12.0, 400, p, 47.0, 0.0, rc.w - 2.0 * p, look.fg2)?;
                }
                self.text(dc, &price(q.price), Face::Display, 26.0, 600, p, 84.0, 0.0, rc.w - 2.0 * p, look.fg)?;
                self.text(dc, &pct(q), Face::Text, 13.0, 600, p, 104.0, 0.0, rc.w - 2.0 * p, color(q))?;
                self.spark(dc, q, Rect::new(p, 116.0, rc.w - 2.0 * p, 34.0), color(q), true, look)
            }
            "m" => {
                let rh = (rc.h - 16.0) / 3.0;
                for (i, q) in qs.iter().take(3).enumerate() {
                    let y = 8.0 + i as f32 * rh;
                    if i > 0 {
                        r::fill_rect(dc, r::rect(p, y, rc.w - 2.0 * p, 1.0), look.line)?;
                    }
                    self.quote_row(dc, q, Rect::new(p, y, rc.w - 2.0 * p, rh), look)?;
                }
                Ok(())
            }
            _ => {
                let sel = self.picked(w, qs.len());
                let q = &qs[sel];
                self.text(dc, title(q), Face::Text, 15.0, 600, p, 32.0, 0.0, rc.w - 2.0 * p - 30.0, look.fg)?;
                if !q.symbol.starts_with('^') {
                    self.text(dc, &q.name, Face::Text, 12.0, 400, p, 49.0, 0.0, rc.w / 2.0, look.fg2)?;
                }
                let pw = self.text(dc, &price(q.price), Face::Display, 30.0, 600, p, 86.0, 0.0, rc.w / 2.0, look.fg)?;
                let ch = format!("{}{}  {}", if q.change() >= 0.0 { "+" } else { "\u{2212}" }, price(q.change().abs()), pct(q));
                self.text(dc, &ch, Face::Text, 13.0, 600, p + pw + 10.0, 86.0, 0.0, rc.w - pw - 2.0 * p, color(q))?;
                self.text(dc, &q.currency, Face::Small, 11.0, 400, rc.w - p, 86.0, 1.0, 60.0, look.fg3)?;
                // (Fewer than three others: the chart takes their room.)
                let top = rows_top(qs.len());
                self.spark(dc, q, Rect::new(p, 100.0, rc.w - 2.0 * p, top - 114.0), color(q), true, look)?;
                let hov = self.wid.hover.filter(|(h, _)| *h == w.id).and(self.wid.hover_part);
                for (k, (i, q)) in qs.iter().enumerate().filter(|(i, _)| *i != sel).take(3).enumerate() {
                    let y = top + k as f32 * 38.0;
                    r::fill_rect(dc, r::rect(p, y, rc.w - 2.0 * p, 1.0), look.line)?;
                    if hov == Some(Part::Row(i)) {
                        r::fill_round(dc, r::rect(p - 6.0, y + 2.0, rc.w - 2.0 * p + 12.0, 34.0), 6.0, alpha(look.fg, 0.06))?;
                    }
                    self.quote_row(dc, q, Rect::new(p, y, rc.w - 2.0 * p, 38.0), look)?;
                }
                Ok(())
            }
        }
    }

    /// A row: the symbol and name, the day's line, the price over a pill with the change.
    fn quote_row(&self, dc: &Dc, q: &data::Quote, row: Rect, look: &Look) -> r::R<()> {
        let up = q.change() >= 0.0;
        let c = if up { look.up } else { look.down };
        let mid = row.y + row.h / 2.0;
        let index = q.symbol.starts_with('^');
        self.text(dc, title(q), Face::Text, 13.5, 600, row.x, mid - 2.0 + if index { 6.0 } else { 0.0 }, 0.0, 110.0, look.fg)?;
        if !index {
            self.text(dc, &q.name, Face::Text, 11.5, 400, row.x, mid + 13.0, 0.0, 110.0, look.fg2)?;
        }
        self.spark(dc, q, Rect::new(row.x + 124.0, mid - 12.0, 76.0, 24.0), c, false, look)?;
        let rx = row.right();
        self.text(dc, &price(q.price), Face::Text, 13.5, 600, rx, mid - 2.0, 1.0, 100.0, look.fg)?;
        // (The change in white on green or red, as Windows' widgets show it.)
        let t = pct(q);
        let tw = self.text_width(&t, Face::Text, 11.0, 600);
        let pill = Rect::new(rx - tw - 12.0, mid + 3.0, tw + 12.0, 17.0);
        let fill: Color = if look.light { c } else { alpha(c, 0.9) };
        r::fill_round(dc, super::gfx::rf(pill), 4.0, fill)?;
        let on = if look.light { rgba(255, 255, 255, 1.0) } else { rgba(0, 0, 0, 0.85) };
        self.text(dc, &t, Face::Text, 11.0, 600, pill.x + 6.0, pill.y + 12.5, 0.0, tw + 2.0, on)?;
        Ok(())
    }

    /// The day's prices as a line (filled under it), the close before as a dotted line.
    fn spark(&self, dc: &Dc, q: &data::Quote, at: Rect, c: Color, area: bool, look: &Look) -> r::R<()> {
        let s = &q.series;
        if s.len() < 2 {
            return Ok(());
        }
        let prev = q.prev as f32;
        let lo = s.iter().copied().fold(prev, f32::min);
        let hi = s.iter().copied().fold(prev, f32::max);
        let span = (hi - lo).max(1e-6);
        // (A day has 78 five-minute prices: a day not over yet fills the line part way.)
        let n = s.len().max(78) as f32;
        let pt = |i: usize, v: f32| (at.x + i as f32 / (n - 1.0) * at.w, at.y + (1.0 - (v - lo) / span) * at.h);
        let pts: Vec<(f32, f32)> = s.iter().enumerate().map(|(i, v)| pt(i, *v)).collect();
        let f = &self.gpu.factory;
        let py = pt(0, prev).1;
        unsafe {
            let b = r::brush(dc, alpha(look.fg3, 0.8))?;
            dc.DrawLine(super::gfx::v2(at.x, py), super::gfx::v2(at.right(), py), &b, 1.0, &self.gpu.dash);
        }
        if area {
            let mut poly = pts.clone();
            poly.push((pts.last().unwrap().0, at.bottom()));
            poly.push((at.x, at.bottom()));
            let g = polyline(f, &poly, true)?;
            let br = linear(dc, 0.0, at.y, 0.0, at.bottom(), &[(0.0, alpha(c, 0.28)), (1.0, alpha(c, 0.0))])?;
            super::gfx::fill(dc, &g.cast()?, &br);
        }
        let g = polyline(f, &pts, false)?;
        let sh = self.shapes();
        super::gfx::stroke_c(dc, &g.cast()?, c, 1.6, &sh.round)
    }
}
