//! The clock: digital (the time large, the date under it; another city's name over it) or
//! analog (a dial of ticks, hands with round ends, an accent seconds hand).

use super::gfx::{alpha, seg, Face};
use super::{data, on, size_of, Bg, Look};
use crate::app::App;
use deskboxes_core::{Rect, Widget};
use deskboxes_render::{self as r, rgba, Dc};

/// Of a line of Segoe UI Variable's digits: how high they stand above the baseline (em).
const DIGIT_H: f32 = 0.71;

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
            "s" => (50.0, 14.0, 12.5, 14.0),
            "l" => (136.0, 26.0, 18.0, 28.0),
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
        let tw = fit(big);
        let label = if w.opt("tz").is_empty() { "" } else { w.opt("place") };
        let date = if !on(w, "date", true) {
            String::new()
        } else if size == "s" {
            data::date_text(&n, "ddd d MMM")
        } else {
            data::long_date(&n)
        };
        // Stacked and centered as one: the city, the time, the date.
        let gap1 = big * 0.24;
        let gap2 = big * 0.3;
        let mut h = big * DIGIT_H;
        if !label.is_empty() {
            h += labsz * DIGIT_H + gap1;
        }
        if !date.is_empty() {
            h += gap2 + datesz * DIGIT_H;
        }
        let mut y = (rc.h - h) / 2.0;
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
            self.text(dc, &label.to_uppercase(), Face::Text, labsz, 600, x, y, align, avail, soft)?;
            y += gap1;
        }
        y += big * DIGIT_H;
        let x0 = x - tw * align;
        let mw = self.text(dc, &time, Face::Display, big, weight, x0, y, 0.0, avail, text_c)?;
        if !tail.is_empty() {
            self.text(dc, &tail, Face::Display, big * 0.36, weight.min(600), x0 + mw + 3.0, y, 0.0, avail, soft)?;
        }
        if !date.is_empty() {
            y += gap2 + datesz * DIGIT_H;
            self.text(dc, &date, Face::Text, datesz, 500, x, y, align, avail, soft)?;
        }
        Ok(())
    }

    pub(super) fn paint_analog(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        let n = data::now_in(w.opt("tz"));
        let d = rc.w;
        let rad = d / 2.0;
        let (cx, cy) = (rc.x + rad, rc.y + rad);
        let sh = self.shapes();
        let st = &sh.round;
        let none = look.bg == Bg::None;
        let fg = if none { rgba(255, 255, 255, 0.96) } else { look.fg };
        let minor = if none { rgba(255, 255, 255, 0.55) } else { look.fg3 };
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
            let (len, wd, c) = if hour { (d * 0.062, (d * 0.016).max(2.0), fg) } else { (d * 0.026, (d * 0.0065).max(1.0), minor) };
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
        let small = (d * 0.056).max(10.5);
        if !w.opt("tz").is_empty() {
            self.text(dc, &w.opt("place").to_uppercase(), Face::Text, small, 600, cx, cy - rad * 0.3, 0.5, rad * 1.1, look.fg2)?;
        }
        if on(w, "date", true) {
            let s = format!("{} {}", data::day_name(n.weekday(), false), n.d).to_uppercase();
            self.text(dc, &s, Face::Text, small, 600, cx, cy + rad * 0.38 + small * DIGIT_H, 0.5, rad, look.fg2)?;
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
        hand(hours, rad * 0.5, rad * 0.07, d * 0.036, fg)?;
        hand(mins, rad * 0.76, rad * 0.07, d * 0.024, fg)?;
        r::fill_round(dc, r::rect(cx - d * 0.034, cy - d * 0.034, d * 0.068, d * 0.068), d * 0.034, fg)?;
        if on(w, "seconds", true) {
            let a = n.s as f32 * 6.0;
            hand(a, rad * 0.84, rad * 0.18, (d * 0.008).max(1.6), look.accent)?;
            let k = d * 0.02;
            r::fill_round(dc, r::rect(cx - k, cy - k, 2.0 * k, 2.0 * k), k, look.accent)?;
        }
        let k = d * 0.008;
        let hole = if none { rgba(0, 0, 0, 0.45) } else { alpha(look.tint, 1.0) };
        r::fill_round(dc, r::rect(cx - k, cy - k, 2.0 * k, 2.0 * k), k, hole)
    }
}
