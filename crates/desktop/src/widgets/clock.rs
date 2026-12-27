//! The clock: digital (the time large, the date under it; another city's name over it) or
//! analog (a dial of ticks, hands with round ends, an accent seconds hand).

use super::gfx::{alpha, seg, Face};
use super::{analog, data, ease_out_back, on, size_of, Bg, Look};
use crate::app::{ease_out, App};
use std::time::Instant;
use deskboxes_core::{Rect, Widget};
use deskboxes_render::{self as r, rgba, Dc};

/// Of a line of Segoe UI Variable's digits: how high they stand above the baseline (em).
const DIGIT_H: f32 = 0.71;

/// How long changed digits take to roll in.
pub const ROLL_S: f32 = 0.333;
/// Marks the seconds' (and AM/PM's) roll apart from the time's, by widget.
pub const TAIL: u32 = 1 << 31;
/// How long the seconds hand takes to spring to its next second.
const SPRING_S: f32 = 0.24;

/// Whether an analog clock's seconds hand is springing to its second now.
pub fn springing(w: &Widget) -> bool {
    analog(w) && on(w, "seconds", true) && (data::now_in("").ms as f32) < SPRING_S * 1000.0 + 30.0
}

impl App {
    pub(super) fn paint_digital(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        let n = data::now_in(w.opt("tz"));
        let h24 = match w.opt("h24") {
            "1" => true,
            "0" => false,
            _ => data::h24(),
        };
        let size = size_of(w);
        let (mut big, datesz, labsz, pad) = match size {
            "s" => (50.0, 14.0, 12.0, 14.0),
            "l" => (136.0, 28.0, 20.0, 28.0),
            _ => (86.0, 18.0, 14.0, 22.0),
        };
        let weight = match w.opt("weight") {
            "light" => 300,
            "regular" => 400,
            "bold" => 700,
            _ => 600,
        };
        let time = if h24 {
            format!("{:02}:{:02}", n.h, n.mi)
        } else {
            let h = n.h % 12;
            format!("{}:{:02}", if h == 0 { 12 } else { h }, n.mi)
        };
        let mut tail = String::new();
        if on(w, "seconds", false) {
            tail = format!(":{:02}", n.s);
        }
        if !h24 {
            tail = format!("{tail} {}", data::am_pm(n.h >= 12));
        }
        // (The seconds and AM/PM a third as large, on the time's baseline.)
        let avail = rc.w - 2.0 * pad;
        let fit = |big: f32| self.text_width(&time, Face::Display, big, weight) + if tail.is_empty() { 0.0 } else { 3.0 + self.text_width(&tail, Face::Display, big * 0.36, weight.min(600)) };
        let wide = fit(big);
        if wide > avail {
            big = (big * avail / wide).floor();
        }
        let label = if w.opt("tz").is_empty() { "" } else { w.opt("place") };
        let date = if !on(w, "date", true) {
            String::new()
        } else if size == "s" {
            data::date_text(&n, "ddd d MMM")
        } else {
            data::long_date(&n)
        };
        // Stacked and centered as one: the city, the time, the date. (All of it within Windows' margins,
        // what hangs under the date's line too.)
        let part = |s: &str, size: f32| if s.is_empty() { 0.0 } else { size };
        let words = part(label, labsz) * DIGIT_H + part(&date, datesz) * (DIGIT_H + 0.2);
        big = big.min(((rc.h - 2.0 * super::win::EDGE - words) / (DIGIT_H + part(label, 0.24) + part(&date, 0.3))).floor());
        let tw = fit(big);
        let gap1 = big * 0.24;
        let gap2 = big * 0.3;
        let mut h = big * DIGIT_H;
        if !label.is_empty() {
            h += labsz * DIGIT_H + gap1;
        }
        if !date.is_empty() {
            h += gap2 + datesz * DIGIT_H;
        }
        let mut y = (rc.h - h - part(&date, datesz) * 0.2) / 2.0;
        let align = if size == "s" {
            0.5
        } else {
            match w.opt("align") {
                "left" => 0.0,
                "right" => 1.0,
                _ => 0.5,
            }
        };
        let x = pad + (rc.w - 2.0 * pad) * align;
        let text_c = look.fg;
        let soft = look.fg2;
        if !label.is_empty() {
            y += labsz * DIGIT_H;
            self.text(dc, label, Face::Text, labsz, 400, x, y, align, avail, soft)?;
            y += gap1;
        }
        y += big * DIGIT_H;
        let x0 = x - tw * align;
        let mv = self.springs(w);
        let mw = self.text_width(&time, Face::Display, big, weight).min(avail);
        self.rolled_text(dc, mv, w.id, &time, big, weight, x0, y, avail, text_c)?;
        if !tail.is_empty() {
            self.rolled_text(dc, mv, w.id | TAIL, &tail, big * 0.36, weight.min(600), x0 + mw + 3.0, y, avail, soft)?;
        }
        if !date.is_empty() {
            y += gap2 + datesz * DIGIT_H;
            self.text(dc, &date, Face::Text, datesz, 400, x, y, align, avail, soft)?;
        }
        Ok(())
    }

    /// `now` in the Display face from (`x`, baseline `y`); when it differs from what was shown,
    /// the changed characters roll: the old ones up and out, the new ones up into place.
    #[allow(clippy::too_many_arguments)]
    fn rolled_text(&self, dc: &Dc, mv: bool, key: u32, now: &str, size: f32, weight: i32, x: f32, y: f32, max_w: f32, c: deskboxes_render::Color) -> r::R<()> {
        let old = if mv {
            let mut m = self.wid.shown.borrow_mut();
            let e = m.entry(key).or_insert_with(|| (now.to_string(), now.to_string(), Instant::now()));
            if e.1 != now {
                // (Rolling, it keeps frames coming: `widgets_moving`.)
                *e = (std::mem::take(&mut e.1), now.to_string(), Instant::now());
                crate::anim::request_widgets();
            }
            let t = e.2.elapsed().as_secs_f32() / ROLL_S;
            (t < 1.0 && e.0 != e.1).then(|| (e.0.clone(), t))
        } else {
            None
        };
        let Some((old, t)) = old else {
            return self.text(dc, now, Face::Display, size, weight, x, y, 0.0, max_w, c).map(|_| ());
        };
        // Only the characters that changed roll: the same first ones and the same last ones (a
        // minute's " PM", a second's ":0") stay where they are. (Digits are as wide as each
        // other, Display's tabular figures: what stays does not shift.)
        let (oc, nc): (Vec<char>, Vec<char>) = (old.chars().collect(), now.chars().collect());
        let same = oc.iter().zip(&nc).take_while(|(a, b)| a == b).count();
        let tail = oc[same..].iter().rev().zip(nc[same..].iter().rev()).take_while(|(a, b)| a == b).count();
        let s = |v: &[char]| v.iter().collect::<String>();
        let (head, mid_old, mid_now, end) = (s(&nc[..same]), s(&oc[same..oc.len() - tail]), s(&nc[same..nc.len() - tail]), s(&nc[nc.len() - tail..]));
        let pw = if head.is_empty() { 0.0 } else { self.text(dc, &head, Face::Display, size, weight, x, y, 0.0, max_w, c)? };
        let e = ease_out(t);
        let d = size * 0.55;
        let mw = self.text_width(&mid_now, Face::Display, size, weight).max(self.text_width(&mid_old, Face::Display, size, weight));
        r::push_clip(dc, r::rect(x + pw - 1.0, y - size * (DIGIT_H + 0.22), mw + 2.0, size * (DIGIT_H + 0.44)));
        self.text(dc, &mid_old, Face::Display, size, weight, x + pw, y - e * d, 0.0, max_w, alpha(c, 1.0 - e))?;
        self.text(dc, &mid_now, Face::Display, size, weight, x + pw, y + (1.0 - e) * d, 0.0, max_w, alpha(c, e))?;
        r::pop_clip(dc);
        if !end.is_empty() {
            let nw = self.text_width(&mid_now, Face::Display, size, weight);
            self.text(dc, &end, Face::Display, size, weight, x + pw + nw, y, 0.0, max_w, c)?;
        }
        Ok(())
    }

    pub(super) fn paint_analog(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        let n = data::now_in(w.opt("tz"));
        let d = rc.w;
        let rad = d / 2.0;
        let (cx, cy) = (rc.x + rad, rc.y + rad);
        let sh = self.shapes()?;
        let st = &sh.round;
        let none = look.bg == Bg::None;
        let fg = if none { alpha(look.fg, 0.96) } else { look.fg };
        let minor = if none { alpha(look.fg, 0.55) } else { look.fg3 };
        let at = |deg: f32, r: f32| {
            let (s, c) = deg.to_radians().sin_cos();
            (cx + s * r, cy - c * r)
        };
        // The dial: a tick a minute, longer ones at the hours.
        let marks = w.opt("marks");
        let edge = rad - d * 0.055;
        for i in 0..60 {
            let hour = i % 5 == 0;
            if marks == "none" || (!hour && marks == "hours") {
                continue;
            }
            let (len, wd, c) = if i == 0 { (d * 0.074, d * 0.022, look.accent) } else if hour { (d * 0.062, (d * 0.016).max(2.0), fg) } else { (d * 0.026, (d * 0.0065).max(1.0), minor) };
            let a = i as f32 * 6.0;
            let (x0, y0) = at(a, edge - len);
            let (x1, y1) = at(a, edge);
            seg(dc, x0, y0, x1, y1, c, wd, st)?;
        }
        if on(w, "numbers", false) {
            let fs = d * 0.088;
            for h in 1..=12 {
                let (x, y) = at(h as f32 * 30.0, edge - d * 0.062 - fs * 0.95);
                self.text(dc, &h.to_string(), Face::Display, fs, 600, x, y + fs * 0.35, 0.5, fs * 2.0, fg)?;
            }
        }
        // Another city's name over the middle, the day under it.
        let small = (d * 0.056).max(12.0);
        if !w.opt("tz").is_empty() {
            self.text(dc, w.opt("place"), Face::Text, small, 400, cx, cy - rad * 0.3, 0.5, rad * 1.1, look.fg2)?;
        }
        if on(w, "date", true) {
            let s = format!("{} {}", data::day_name(n.weekday(), false), n.d);
            let baseline = cy + rad * 0.32 + small * DIGIT_H;
            self.text(dc, &s, Face::Text, small, 400, cx, baseline, 0.5, rad, look.fg2)?;
        }
        // The hands (a soft shadow under them on glass).
        let hours = ((n.h % 12) as f32 + n.mi as f32 / 60.0 + n.s as f32 / 3600.0) * 30.0;
        let mins = (n.mi as f32 + n.s as f32 / 60.0) * 6.0;
        let hand = |deg: f32, len: f32, back: f32, wd: f32, c| -> r::R<()> {
            let (x0, y0) = at(deg + 180.0, back);
            let (x1, y1) = at(deg, len);
            if !none {
                let o = d * 0.008;
                seg(dc, x0, y0 + o, x1, y1 + o, rgba(0, 0, 0, if look.light { 0.12 } else { 0.25 }), wd + 1.0, st)?;
            }
            seg(dc, x0, y0, x1, y1, c, wd, st)
        };
        hand(hours, rad * 0.5, 0.0, d * 0.036, fg)?;
        hand(mins, rad * 0.76, 0.0, d * 0.024, fg)?;
        r::fill_round(dc, r::rect(cx - d * 0.034, cy - d * 0.034, d * 0.068, d * 0.068), d * 0.034, fg)?;
        if on(w, "seconds", true) {
            // (Each second it springs on, overshoots a little and settles, as a station clock's.)
            let k = if self.springs(w) { ease_out_back(n.ms as f32 / 1000.0 / SPRING_S) } else { 1.0 };
            let a = (n.s as f32 - 1.0 + k) * 6.0;
            hand(a, rad * 0.84, rad * 0.18, (d * 0.008).max(1.6), look.accent)?;
            let k = d * 0.02;
            r::fill_round(dc, r::rect(cx - k, cy - k, 2.0 * k, 2.0 * k), k, look.accent)?;
        }
        let k = d * 0.008;
        let hole = if none { rgba(0, 0, 0, 0.45) } else { alpha(look.tint, 1.0) };
        r::fill_round(dc, r::rect(cx - k, cy - k, 2.0 * k, 2.0 * k), k, hole)
    }
}
