//! How the Bluetooth widget looks and moves. Small shows one device, the others all of them, as a list
//! or as tiles (option "view"). A click connects or disconnects one that can be from here.

use super::super::gfx::{alpha, faded_by, mix, polyline, Face};
use super::super::motion::{in_view, list_ends, list_stops, Tween};
use super::super::{ease_in_out, rf, size_of, App, Look, Part};
use super::{Device, Do, Power, Snapshot, State};
use crate::scrollbar::{Bar, Track};
use deskboxes_core::model::Widget;
use deskboxes_core::Rect;
use deskboxes_render::{self as r, Color, Dc};
use std::hash::{Hash, Hasher};
use std::time::Instant;

/// Where the devices begin, and what is left free under them.
const TOP: f32 = 40.0;
const END: f32 = 8.0;
/// A row of the list with the gap under it, and a tile's height and the gap around it.
const ROW: (f32, f32) = (37.0, 2.0);
const TILE: (f32, f32) = (54.0, 8.0);
/// How long a device takes to its new place and color.
pub(in crate::widgets) const MOVE_S: f32 = 0.36;
/// A battery this low is marked, percent.
const LOW: u8 = 15;

/// A device as it is drawn: on its way to what it is now.
pub(super) struct Mark {
    d: Device,
    /// Its place in the list. (`jumps`: it goes there past others, so it fades out here and in there,
    /// while those make room.)
    place: Tween,
    jumps: bool,
    on: Tween,
    busy: Tween,
    /// 0: gone.
    here: Tween,
    battery: Tween,
    /// What it said before, and how far that has given way.
    said: (&'static str, Tween),
    /// The arc turns since then.
    turns: Instant,
}

/// How much there is of what goes, and of what comes in its place: never both at once.
fn turn(phase: f32) -> (f32, f32) {
    ((1.0 - phase / 0.4).max(0.0), ((phase - 0.5) / 0.5).max(0.0))
}

impl Mark {
    /// Where it is drawn, and how much of it is there.
    fn drawn(&self, plan: &Plan, now: Instant, moves: bool) -> (Rect, f32) {
        let phase = |t: Tween| if moves { t.phase(now) } else { 1.0 };
        let (gone, come) = turn(phase(self.here));
        let here = if self.here.from == self.here.to { self.here.to } else if self.here.to > 0.0 { come } else { gone };
        let (p, from, to) = (phase(self.place), self.place.from, self.place.to);
        if p >= 1.0 || from == to {
            (plan.at(to as usize), here)
        } else if self.jumping(plan, now, moves) {
            let (gone, come) = turn(p);
            if come > 0.0 { (plan.at(to as usize), here * come) } else { (plan.between(from), here * gone) }
        } else {
            let (a, b, t) = (plan.between(from), plan.at(to as usize), ease_in_out(p));
            (Rect::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t, a.w, a.h), here)
        }
    }

    /// (A tile that goes to another row goes past others, too.)
    fn jumping(&self, plan: &Plan, now: Instant, moves: bool) -> bool {
        let row = |place: f32| place as usize / plan.columns;
        moves && self.place.from != self.place.to && self.place.phase(now) < 1.0 && (self.jumps || plan.columns > 1 && row(self.place.from) != row(self.place.to))
    }

    /// Its place on the way, for one that is sent elsewhere meanwhile.
    fn place_now(&self, now: Instant) -> f32 {
        let (p, from, to) = (self.place.phase(now), self.place.from, self.place.to);
        if self.jumps { if p < 0.45 { from } else { to } } else { from + (to - from) * ease_in_out(p) }
    }
}

/// What it says under its name (`widget_text`).
fn says(d: &Device) -> &'static str {
    match d.busy {
        Some(true) => "wBtConnecting",
        Some(false) => "wBtDisconnecting",
        None if d.failed => "wBtFailed",
        None if d.connected => "wBtConnected",
        // (One that connects by itself: how.)
        None if !d.can => "wBtWake",
        None => "wBtNot",
    }
}

fn key(d: &Device) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    d.id.hash(&mut h);
    h.finish()
}

fn glyph(kind: &str) -> &'static str {
    match kind {
        "headphones" => "\u{E7F6}",
        "speaker" => "\u{E7F5}",
        "mouse" => "\u{E962}",
        "keyboard" => "\u{E765}",
        "gamepad" => "\u{E7FC}",
        "phone" => "\u{E8EA}",
        "pen" => "\u{EDC6}",
        "watch" => "\u{E916}",
        "computer" => "\u{E7F8}",
        _ => "\u{E702}",
    }
}

/// Windows' battery signs, a tenth each.
fn battery_glyph(percent: u8) -> char {
    match (u32::from(percent) + 5) / 10 {
        10.. => '\u{E83F}',
        n => char::from_u32(0xE850 + n).unwrap_or('\u{E850}'),
    }
}

/// What the widget shows instead of devices.
fn empty(s: &Snapshot) -> Option<(&'static str, Option<&'static str>)> {
    match s.power {
        Power::Missing => Some(("wBtMissing", None)),
        Power::Off => Some(("wBtOff", Some("wBtTurnOn"))),
        Power::On if s.devices.is_empty() => Some(("wBtNone", Some("wBtAdd"))),
        Power::On => None,
    }
}

impl State {
    /// `s` is so now: what is drawn goes there from where it is, in `seconds`. Returns whether
    /// something else is shown than devices, or no longer.
    pub(super) fn moved(&mut self, s: &Snapshot, now: Instant, seconds: f32) -> bool {
        // (Not at the first look: they are there.)
        let seconds = if self.now.known { seconds } else { 0.0 };
        let v = |b: bool| f32::from(u8::from(b));
        self.marks.retain(|m| m.here.to > 0.0 || m.here.phase(now) < 1.0);
        for m in &mut self.marks {
            if !s.devices.iter().any(|d| d.id == m.d.id) {
                m.here.retarget(0.0, now, seconds);
            }
        }
        for (i, d) in s.devices.iter().enumerate() {
            let at = |to: f32| Tween::new(to, to, now, 0.0);
            let level = f32::from(d.battery.unwrap_or(0)) / 100.0;
            let Some(m) = self.marks.iter_mut().find(|m| m.d.id == d.id) else {
                let here = Tween::new(0.0, 1.0, now, seconds);
                self.marks.push(Mark { d: d.clone(), place: at(i as f32), jumps: false, on: at(v(d.connected)), busy: at(v(d.busy.is_some())), here, battery: at(level), said: (says(d), at(1.0)), turns: now });
                continue;
            };
            if m.place.to != i as f32 {
                m.place = Tween::new(m.place_now(now), i as f32, now, seconds);
                m.jumps = d.connected != m.d.connected;
            }
            m.on.retarget(v(d.connected), now, seconds);
            m.here.retarget(1.0, now, seconds);
            m.battery.retarget(level, now, seconds * 2.0);
            if d.busy.is_some() && m.busy.to == 0.0 {
                m.turns = now;
            }
            m.busy.retarget(v(d.busy.is_some()), now, seconds);
            if says(d) != says(&m.d) {
                m.said = (says(&m.d), Tween::new(0.0, 1.0, now, seconds));
            }
            m.d = d.clone();
        }
        self.now.known && empty(&self.now) != empty(s)
    }
}

/// How the devices are laid out in a widget.
#[derive(Clone, Copy)]
struct Plan {
    tiles: bool,
    columns: usize,
    rows: usize,
    w: f32,
    room: f32,
}

impl Plan {
    fn new(w: &Widget, rc: Rect, n: usize) -> Plan {
        let tiles = w.opt("view") == "tiles";
        let columns = if tiles { n.clamp(1, 2) } else { 1 };
        Plan { tiles, columns, rows: n.div_ceil(columns), w: rc.w, room: rc.h - TOP - END }
    }

    fn step(&self) -> f32 {
        let (h, gap) = if self.tiles { TILE } else { ROW };
        h + gap
    }

    fn at(&self, i: usize) -> Rect {
        let y = TOP + (i / self.columns) as f32 * self.step();
        if !self.tiles {
            return Rect::new(8.0, y, self.w - 16.0, ROW.0);
        }
        let w = (self.w - 24.0 - (self.columns - 1) as f32 * TILE.1) / self.columns as f32;
        Rect::new(12.0 + (i % self.columns) as f32 * (w + TILE.1), y, w, TILE.0)
    }

    /// On its way from one place to another.
    fn between(&self, place: f32) -> Rect {
        let (a, b, t) = (self.at(place.max(0.0) as usize), self.at(place.max(0.0).ceil() as usize), place.max(0.0).fract());
        Rect::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t, a.w, a.h)
    }

    fn stops(&self) -> Vec<f32> {
        let gap = if self.tiles { TILE.1 } else { ROW.1 };
        list_stops(std::iter::repeat_n(self.step(), self.rows), self.room + gap)
    }

    fn view(&self) -> Rect {
        Rect::new(0.0, TOP, self.w, self.room)
    }
}

fn power_rect(rc: Rect) -> Rect {
    Rect::new(rc.w - 36.0, 9.0, 26.0, 24.0)
}

fn add_rect(rc: Rect) -> Rect {
    Rect::new(rc.w - 62.0, 9.0, 26.0, 24.0)
}

/// The button under what is said instead of devices, and the room above it.
fn empty_rects(rc: Rect, button: f32) -> (Rect, Rect) {
    let h = (rc.h - TOP - END).min(150.0);
    let y = TOP + ((rc.h - TOP - END - h) / 2.0).max(0.0);
    (Rect::new(0.0, y, rc.w, h - 34.0), Rect::new((rc.w - button) / 2.0, y + h - 30.0, button, 28.0))
}

impl App {
    /// What the widget's thread found.
    pub(in crate::widgets) fn bluetooth_got(&mut self, gen: u64, s: Snapshot) -> bool {
        if !self.wid.bluetooth.fresh(gen, &s) {
            return false;
        }
        self.bluetooth_show(s);
        true
    }

    fn bluetooth_show(&mut self, s: Snapshot) {
        let seconds = if crate::pages::windows_animates() { MOVE_S } else { 0.0 };
        let other = self.wid.bluetooth.moved(&s, Instant::now(), seconds);
        let busy = s.devices.iter().any(|d| d.busy.is_some());
        self.wid.bluetooth.now = s;
        // (Another one can be under a pointer that rests: what a click does is said of that one.)
        self.wid.scroll_moved = true;
        let ids: Vec<u32> = self.shown_widgets().filter(|w| w.kind == "bluetooth" && self.moves(w)).map(|w| w.id).collect();
        for id in ids {
            self.reply_animation(id, "bt", seconds * 2.0 + 0.02);
            if other {
                self.reply_animation(id, "btview", seconds);
            }
            // (It ends sooner: with the next word from its thread.)
            if busy {
                self.reply_animation(id, "btbusy", super::PATIENCE.as_secs_f32() + 2.0);
            } else {
                self.wid.anims.borrow_mut().remove(&(id, "btbusy"));
            }
        }
    }

    fn bluetooth_plan(&self, w: &Widget, rc: Rect) -> Plan {
        Plan::new(w, rc, self.wid.bluetooth.now.devices.len())
    }

    /// Small: the one chosen (option "device"), else the first.
    fn bluetooth_one(&self, w: &Widget) -> Option<&Device> {
        let all = &self.wid.bluetooth.now.devices;
        all.iter().find(|d| d.id == w.opt("device")).or(all.first())
    }

    pub(in crate::widgets) fn bluetooth_track(&self, w: &Widget, rc: Rect) -> Option<Track> {
        if size_of(w) == "s" || self.widget_hidden(w) || empty(&self.wid.bluetooth.now).is_some() {
            return None;
        }
        let plan = self.bluetooth_plan(w, rc);
        let max = plan.stops().pop().unwrap_or(0.0);
        Track::right(rc.w + super::super::corner_inset(w) - 2.0, TOP, plan.room, plan.room, max, self.scrolled(w.id, max))
    }

    pub(in crate::widgets) fn bluetooth_wheel(&mut self, w: &Widget, notches: f32) -> bool {
        let (width, height) = super::super::inner_dims(w);
        let plan = self.bluetooth_plan(w, Rect::new(0.0, 0.0, width, height));
        size_of(w) != "s" && self.wheel_rows(w.id, notches, &plan.stops(), plan.step())
    }

    pub(in crate::widgets) fn bluetooth_parts(&self, w: &Widget, rc: Rect) -> Vec<(Rect, Part)> {
        let s = &self.wid.bluetooth.now;
        let mut parts = vec![];
        if !s.known || s.power == Power::Missing {
            return parts;
        }
        parts.push((power_rect(rc), Part::Tool(0)));
        let small = size_of(w) == "s";
        if !small {
            parts.push((add_rect(rc), Part::Tool(1)));
        }
        if let Some((_, button)) = empty(s) {
            parts.extend(button.map(|b| (empty_rects(rc, self.bluetooth_button(b)).1, Part::Setup)));
        } else if small {
            parts.extend(self.bluetooth_one(w).filter(|d| d.can).map(|d| (Rect::new(8.0, TOP, rc.w - 16.0, rc.h - TOP - 8.0), Part::Device(key(d)))));
        } else {
            let plan = self.bluetooth_plan(w, rc);
            let off = self.scrolled(w.id, plan.stops().pop().unwrap_or(0.0));
            for (i, d) in s.devices.iter().enumerate().filter(|(_, d)| d.can) {
                parts.extend(in_view(plan.at(i).offset(0.0, -off), plan.view()).map(|at| (at, Part::Device(key(d)))));
            }
        }
        parts
    }

    fn bluetooth_button(&self, text: &str) -> f32 {
        self.text_width(self.widget_label(text), Face::Text, 11.5, 600) + 28.0
    }

    pub(in crate::widgets) fn bluetooth_click(&mut self, part: Part) {
        let s = &self.wid.bluetooth.now;
        match part {
            Part::Tool(0) => self.wid.bluetooth.ask(Do::Radio(s.power != Power::On)),
            Part::Setup if s.power == Power::Off => self.wid.bluetooth.ask(Do::Radio(true)),
            Part::Tool(1) | Part::Setup => super::super::data::open_file(std::path::Path::new("ms-settings:bluetooth")),
            Part::Device(k) => {
                let mut s = s.clone();
                let Some(d) = s.devices.iter_mut().find(|d| key(d) == k && d.can && d.busy.is_none()) else { return };
                let on = !d.connected;
                // (It turns at once: Windows can take a moment to be asked.)
                (d.busy, d.failed) = (Some(on), false);
                let id = d.id.clone();
                self.wid.bluetooth.ask(Do::Connect(id, on));
                self.bluetooth_show(s);
                self.widget_redraw();
            }
            _ => {}
        }
    }

    pub(in crate::widgets) fn paint_bluetooth(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        let s = &self.wid.bluetooth.now;
        let small = size_of(w) == "s";
        let tools = s.known && s.power != Power::Missing;
        let right = if !tools { 12.0 } else if small { 40.0 } else { 66.0 };
        self.widget_heading(dc, "wBluetooth", "\u{E702}", rc.w - right, look)?;
        for (at, part, glyph, lit) in [(power_rect(rc), Part::Tool(0), "\u{E7E8}", s.power == Power::On), (add_rect(rc), Part::Tool(1), "\u{E710}", false)] {
            if !tools || small && part == Part::Tool(1) {
                continue;
            }
            let hot = self.widget_hot(w.id, part);
            r::fill_round(dc, rf(at), 5.0, alpha(look.fg, 0.1 * hot))?;
            self.glyph(dc, glyph, 13.0, at.x + at.w / 2.0, at.y + at.h / 2.0, if lit { look.accent } else { mix(look.fg2, look.fg, hot) })?;
        }
        if !s.known {
            return Ok(());
        }
        let e = crate::app::ease_out(self.anim_t(w.id, "btview"));
        self.coming_in(dc, Rect::new(0.0, TOP - 4.0, rc.w, rc.h - TOP + 4.0), e, 0.0, 6.0, || {
            if let Some((text, button)) = empty(s) {
                let Some(b) = button else { return self.widget_empty(dc, "\u{E702}", text, rc, look) };
                let (above, at) = empty_rects(rc, self.bluetooth_button(b));
                self.widget_empty_in(dc, text, above, look, |cx, cy| {
                    if above.h >= 94.0 {
                        return self.widget_mark(dc, "\u{E702}", cx, cy, look);
                    }
                    // (Less room: a smaller one, clear of the text.)
                    dc.fill(r::Shape::Circle(cx, cy, 16.0), alpha(look.accent, 0.13))?;
                    self.glyph(dc, "\u{E702}", 17.0, cx, cy, look.accent)
                })?;
                return self.widget_button(dc, self.widget_label(b), at, self.widget_hot(w.id, Part::Setup), look);
            }
            let (now, moves) = (Instant::now(), self.moves(w));
            let v = |t: Tween| if moves { t.at(now) } else { t.to };
            if small {
                let Some(m) = self.bluetooth_one(w).and_then(|d| self.wid.bluetooth.marks.iter().find(|m| m.d.id == d.id)) else { return Ok(()) };
                return self.paint_device_alone(dc, w, rc, m, &v, look);
            }
            let plan = self.bluetooth_plan(w, rc);
            let max = plan.stops().pop().unwrap_or(0.0);
            let off = self.scrolled(w.id, max);
            let ends = list_ends((0..s.devices.len()).map(|i| plan.at(i).offset(0.0, -off)), plan.view());
            faded_by(dc, ends.view, ends.top, ends.bottom, || {
                // (One that goes away is under those that take its place.)
                let mut all: Vec<_> = self.wid.bluetooth.marks.iter().collect();
                all.sort_by(|a, b| (a.here.to + a.on.to).total_cmp(&(b.here.to + b.on.to)));
                all.into_iter().try_for_each(|m| {
                    let (at, here) = m.drawn(&plan, now, moves);
                    let at = at.offset(0.0, -off);
                    if !m.jumping(&plan, now, moves) {
                        return self.paint_device(dc, w, at, here, m, plan.tiles, &v, look);
                    }
                    // (Here it is as it was, there as it is.)
                    let was = m.place.phase(now) < 0.45;
                    self.paint_device(dc, w, at, here, m, plan.tiles, &|t| if was { t.from } else { t.to }, look)
                })
            })?;
            match self.bluetooth_track(w, rc) {
                Some(t) => crate::scrollbar::paint_thumb(dc, &t, self.bar_hot(Bar::Widget(w.id)), look.fg, 1.0, 0.0),
                None => Ok(()),
            }
        })
    }

    /// The arc around a device's icon while it connects.
    fn paint_turning(&self, dc: &Dc, (cx, cy, rad): (f32, f32, f32), m: &Mark, wide: f32, c: Color) -> r::R<()> {
        use std::f32::consts::TAU;
        let t = m.turns.elapsed().as_secs_f32();
        // (It grows and shrinks as it goes round, neither end ever back.)
        let (from, long) = (TAU * (t * 0.9 - 0.25), TAU * (0.1 + 0.4 * (0.5 - 0.5 * (TAU * t / 1.6).cos())));
        let n = (long * 9.0).ceil().max(3.0);
        let pts: Vec<(f32, f32)> = (0..=n as usize).map(|i| from + long * i as f32 / n).map(|a| (cx + rad * a.cos(), cy + rad * a.sin())).collect();
        dc.stroke(r::Shape::Path(polyline(&self.gpu.factory, &pts, false)?), c, wide, Some(&self.shapes()?.round))
    }

    /// What a device says, the words before giving way to these, and to what a click does while it is
    /// pointed at (`hot`; None: that is said elsewhere).
    fn paint_said(&self, dc: &Dc, m: &Mark, (x, y, align, room): (f32, f32, f32, f32), (ink, act): (Color, Color), short: bool, hot: Option<f32>, v: &impl Fn(Tween) -> f32) -> r::R<()> {
        let (words, click_in) = turn(hot.filter(|_| m.d.can).unwrap_or(0.0) * (1.0 - v(m.busy)));
        let (gone, come) = if m.said.1.from == m.said.1.to { (0.0, 1.0) } else { turn(v(m.said.1)) };
        let text = |key: &'static str, now: bool| {
            // (A tile has no room for how.)
            let s = self.widget_label(if short && key == "wBtWake" { "wBtNot" } else { key });
            match m.d.battery.filter(|_| short && now && key == "wBtConnected") {
                Some(b) => format!("{s} · {b}%"),
                None => s.to_string(),
            }
        };
        let click = self.widget_label(if m.d.connected { "wBtDisconnect" } else { "wBtConnect" });
        for (s, a, ink) in [(text(m.said.0, false), gone * words, ink), (text(says(&m.d), true), come * words, ink), (click.to_string(), click_in, act)] {
            if a > 0.004 {
                self.text(dc, &s, Face::Text, 11.5, 400, x, y, align, room, alpha(ink, ink.a * a))?;
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_device(&self, dc: &Dc, w: &Widget, at: Rect, here: f32, m: &Mark, tile: bool, v: &impl Fn(Tween) -> f32, look: &Look) -> r::R<()> {
        let (on, busy) = (v(m.on), v(m.busy));
        if here <= 0.0 {
            return Ok(());
        }
        let hot = if m.d.can { self.widget_hot(w.id, Part::Device(key(&m.d))) } else { 0.0 };
        let draw = || -> r::R<()> {
            let (rad, lit) = if tile { (8.0, on) } else { (6.0, 0.0) };
            let face = if tile { mix(alpha(look.fg, 0.07 + 0.05 * hot), mix(look.accent, look.fg, 0.12 * hot), on) } else { alpha(look.line, look.line.a * hot) };
            r::fill_round(dc, rf(at), rad, face)?;
            // The icon, on a disc that lights up as it connects.
            let (cy, r0) = (at.y + at.h / 2.0, 14.0);
            let cx = at.x + if tile { 12.0 } else { 6.0 } + r0;
            let disc = if tile { alpha(mix(look.fg, look.on_accent, on), 0.1 + 0.06 * on) } else { mix(alpha(look.fg, 0.09), look.accent, on) };
            dc.fill(r::Shape::Circle(cx, cy, r0), disc)?;
            self.glyph(dc, glyph(m.d.kind), 15.0, cx, cy, mix(look.fg2, look.on_accent, on))?;
            let ink = mix(look.accent, look.on_accent, lit);
            if busy > 0.0 {
                self.paint_turning(dc, (cx, cy, r0 + 2.0), m, 2.0, alpha(if tile { ink } else { look.accent }, busy))?;
            }
            let x = cx + r0 + 10.0;
            // Right: its battery, and pointed at, what a click does.
            let mut room = at.right() - 10.0 - x;
            if !tile {
                let level = m.d.battery.filter(|_| m.d.connected);
                let (rest, act) = turn(hot * (1.0 - busy));
                if let Some(b) = level {
                    let c = if b <= LOW { look.down } else { look.fg2 };
                    let c = alpha(c, c.a * rest * on);
                    let said = self.text(dc, &format!("{b}%"), Face::Text, 12.0, 600, at.right() - 10.0, cy + 4.0, 1.0, 40.0, c)?;
                    self.glyph(dc, &battery_glyph(b).to_string(), 16.0, at.right() - 10.0 - said - 13.0, cy, c)?;
                    room -= 62.0;
                }
                if act > 0.0 {
                    let click = self.widget_label(if m.d.connected { "wBtDisconnect" } else { "wBtConnect" });
                    let wide = self.text(dc, click, Face::Text, 12.0, 600, at.right() - 10.0, cy + 4.0, 1.0, 90.0, alpha(look.accent, act))?;
                    room = room.min(at.right() - 20.0 - wide - x);
                }
            }
            let name = mix(mix(look.fg2, look.fg, on.max(hot)), look.on_accent, lit);
            self.text(dc, &m.d.name, Face::Text, 13.0, 600, x, cy - 2.0, 0.0, room, name)?;
            let state = if m.d.failed { look.down } else { mix(look.fg2, look.on_accent, lit) };
            self.paint_said(dc, m, (x, cy + 13.0, 0.0, room), (state, ink), tile, tile.then_some(hot), v)
        };
        if here >= 1.0 {
            return draw();
        }
        r::push_layer(dc, rf(at), here)?;
        let res = draw();
        r::pop_layer(dc);
        res
    }

    /// Small: one device, its battery a ring around it.
    fn paint_device_alone(&self, dc: &Dc, w: &Widget, rc: Rect, m: &Mark, v: &impl Fn(Tween) -> f32, look: &Look) -> r::R<()> {
        let (on, busy) = (v(m.on), v(m.busy));
        let hot = if m.d.can { self.widget_hot(w.id, Part::Device(key(&m.d))) } else { 0.0 };
        let (cx, cy, rad) = (rc.w / 2.0, 78.0, 29.0);
        let (known, low) = (m.d.battery.is_some(), m.d.battery.is_some_and(|b| b <= LOW));
        let c = if low { look.down } else { look.accent };
        self.widget_ring(dc, cx, cy, rad, if known { v(m.battery) * on * (1.0 - ease_in_out(busy)) } else { 0.0 }, mix(look.fg2, c, on), look)?;
        if busy > 0.0 {
            self.paint_turning(dc, (cx, cy, rad), m, 6.0, alpha(look.accent, busy))?;
        }
        dc.fill(r::Shape::Circle(cx, cy, 21.0), mix(alpha(look.fg, 0.09 + 0.05 * hot), mix(look.accent, look.fg, 0.12 * hot), on))?;
        self.glyph(dc, glyph(m.d.kind), 21.0, cx, cy, mix(look.fg2, look.on_accent, on))?;
        self.text(dc, &m.d.name, Face::Text, 13.0, 600, cx, 128.0, 0.5, rc.w - 20.0, mix(look.fg2, look.fg, on.max(hot)))?;
        self.paint_said(dc, m, (cx, 145.0, 0.5, rc.w - 16.0), (if m.d.failed { look.down } else { look.fg2 }, look.accent), true, Some(hot), v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn device(id: &str, connected: bool) -> Device {
        Device { id: id.into(), name: id.into(), kind: "headphones", connected, can: true, ..Default::default() }
    }

    fn shown(devices: Vec<Device>) -> Snapshot {
        Snapshot { power: Power::On, known: true, devices }
    }

    #[test]
    fn a_device_goes_from_where_it_is_to_where_it_will_be() {
        let mut s = State::default();
        let t = Instant::now();
        let ms = |n: u64| t + Duration::from_millis(n);
        let first = shown(vec![device("a", true), device("b", false)]);
        // At the first look nothing moves.
        assert!(!s.moved(&first, t, MOVE_S));
        s.now = first;
        let at = |s: &State, id: &str, now: Instant| s.marks.iter().find(|m| m.d.id == id).map(|m| (m.place_now(now), m.on.at(now), m.here.at(now))).unwrap();
        assert_eq!(at(&s, "b", t), (1.0, 0.0, 1.0));
        // Connected: up, and lit, in steps; asked for the other way meanwhile, from right there.
        let next = shown(vec![device("b", true), device("a", true)]);
        s.moved(&next, ms(10), MOVE_S);
        s.now = next;
        let mid = at(&s, "b", ms(80));
        assert!(mid.1 > 0.0 && mid.1 < 1.0, "{mid:?}");
        // It goes past the other one: gone from here before it is there. The other makes room.
        let plan = Plan::new(&Widget::default(), Rect::new(0.0, 0.0, 344.0, 164.0), 2);
        let mut seen = 1.0;
        for n in (10..380).step_by(5) {
            let of = |id: &str| s.marks.iter().find(|m| m.d.id == id).unwrap().drawn(&plan, ms(n), true);
            let ((b, there), (a, all)) = (of("b"), of("a"));
            assert!(b.y == plan.at(1).y || b.y == plan.at(0).y && there <= 1.0);
            assert!(all == 1.0 && a.y >= plan.at(0).y && a.y <= plan.at(1).y);
            seen = f32::min(seen, there);
        }
        assert_eq!(seen, 0.0);
        let back = shown(vec![device("a", true), device("b", false)]);
        s.moved(&back, ms(80), MOVE_S);
        s.now = back;
        assert_eq!(at(&s, "b", ms(80)), mid);
        assert_eq!(at(&s, "b", ms(900)), (1.0, 0.0, 1.0));
        // One that is gone fades, and is forgotten after that.
        s.moved(&shown(vec![device("a", true)]), ms(1_000), MOVE_S);
        assert!(at(&s, "b", ms(1_050)).2 < 1.0);
        s.moved(&shown(vec![device("a", true)]), ms(2_000), MOVE_S);
        assert_eq!(s.marks.len(), 1);
    }

    #[test]
    fn devices_fit_side_by_side_and_scroll_to_the_last() {
        let rc = Rect::new(0.0, 0.0, 344.0, 164.0);
        let mut w = Widget { kind: "bluetooth".into(), ..Default::default() };
        // Three rows fit in the list, and four tiles.
        assert_eq!((Plan::new(&w, rc, 3).stops(), Plan::new(&w, rc, 4).stops()), (vec![0.0], vec![0.0, 38.0]));
        w.opts.insert("view".into(), "tiles".into());
        let p = Plan::new(&w, rc, 4);
        assert_eq!((p.stops(), p.at(3).right(), p.at(3).bottom()), (vec![0.0], 332.0, 156.0));
        // One alone has all the width.
        assert_eq!(Plan::new(&w, rc, 1).at(0).w, 320.0);
        let p = Plan::new(&w, rc, 7);
        assert_eq!(p.at(6).bottom() - p.stops().pop().unwrap(), p.view().bottom());
    }

    #[test]
    fn a_battery_has_a_sign_for_each_tenth() {
        assert_eq!([0, 4, 5, 50, 94, 95, 100].map(battery_glyph), ['\u{E850}', '\u{E850}', '\u{E851}', '\u{E855}', '\u{E859}', '\u{E83F}', '\u{E83F}']);
    }
}
