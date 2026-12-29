//! How the Bluetooth widget looks and moves. Small shows one device, the others all of them, as a list
//! or as tiles (option "view"). A click connects or disconnects one that can be from here.

use super::super::gfx::{alpha, cut_off, faded_by, mix, polyline};
use super::super::icons::{self, Icon};
use super::super::motion::{in_view, list_stops, to_edge, Tween};
use super::super::win::{self, Type, BUTTON, EDGE, HEADER};
use super::super::{rf, size_of, App, Look, Part};
use super::{Device, Do, Power, Snapshot, State};
use crate::scrollbar::{Bar, Track};
use deskboxes_core::model::Widget;
use deskboxes_core::Rect;
use deskboxes_render::{self as r, Color, Dc};
use std::hash::{Hash, Hasher};
use std::time::Instant;

/// A tile's height, and the gap around it.
const TILE: (f32, f32) = (54.0, 4.0);
/// What a device's icon stands on in the list.
const SQUARE: f32 = 24.0;
/// Where its name starts beside that.
const NAME: f32 = EDGE + SQUARE + 12.0;
/// How long a device takes to its new place and color.
pub(in crate::widgets) const MOVE_S: f32 = crate::pace::NORMAL;
/// A battery this low is marked, percent.
const LOW: u8 = 15;
/// How far its words rise as they come in, and what is seen of them: around the middle of their line.
const ROLL: f32 = 6.0;
const WORDS: (f32, f32) = (-9.0, 9.0);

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
    /// What it said before, and how far that has rolled away.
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
            let (a, b, t) = (plan.between(from), plan.at(to as usize), crate::app::ease_out(p));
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
        if self.jumps { if p < 0.45 { from } else { to } } else { from + (to - from) * crate::app::ease_out(p) }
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

fn icon(kind: &str) -> &'static Icon {
    match kind {
        "headphones" => &icons::HEADPHONES,
        "speaker" => &icons::SPEAKER_BOX,
        "mouse" => &icons::MOUSE,
        "keyboard" => &icons::KEYBOARD,
        "gamepad" => &icons::GAMEPAD,
        "phone" => &icons::PHONE,
        "pen" => &icons::PEN,
        "watch" => &icons::WATCH,
        "computer" => &icons::LAPTOP,
        _ => &icons::BLUETOOTH,
    }
}

fn battery_icon(percent: u8) -> &'static Icon {
    if percent <= LOW { &icons::BATTERY_LOW } else { icons::battery(percent) }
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

/// Whether there is a plus in the header: not beside the empty widget's button that does the same.
fn adds(s: &Snapshot) -> bool {
    empty(s).is_none_or(|e| e.1 != Some("wBtAdd"))
}

impl State {
    /// What a click on a device does (`widget_text`).
    pub(in crate::widgets) fn click_does(&self, k: u64) -> Option<&'static str> {
        let d = self.now.devices.iter().find(|d| key(d) == k && d.busy.is_none())?;
        Some(if d.connected { "wBtDisconnect" } else { "wBtConnect" })
    }

    /// `s` is so now: what is drawn goes there from where it is, in `seconds`. Returns whether
    /// something else is shown than devices, or no longer.
    pub(super) fn moved(&mut self, s: &Snapshot, now: Instant, seconds: f32) -> bool {
        // (Not at the first look: they are there.)
        let seconds = if self.now.known { seconds } else { 0.0 };
        let v = |b: bool| f32::from(u8::from(b));
        self.lit.get_or_insert(Tween::new(v(s.power == Power::On), v(s.power == Power::On), now, 0.0)).retarget(v(s.power == Power::On), now, seconds);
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
    /// Beside each other, each a large ring of how full its battery is (the medium one, on glass).
    rings: bool,
    columns: usize,
    rows: usize,
    w: f32,
    room: f32,
    /// From one row to the next.
    step: f32,
}

impl Plan {
    fn new(w: &Widget, rc: Rect, n: usize) -> Plan {
        let tiles = w.opt("view") == "tiles";
        let rings = !tiles && size_of(w) == "m" && super::super::is_glass(w);
        let columns = if tiles { n.clamp(1, 2) } else if rings { 4 } else { 1 };
        let room = if tiles || rings { win::tiles(rc) } else { win::content(rc) }.h;
        let mut plan = Plan { tiles, rings, columns, rows: n.div_ceil(columns), w: rc.w, room, step: if tiles { TILE.0 + TILE.1 } else if rings { room } else { win::row_h(rc) } };
        // (Rows end before the scroll bar; it lies on the tiles.)
        if !tiles && !rings && plan.stops().len() > 1 {
            plan.w -= win::BAR_ROOM;
        }
        plan
    }

    fn at(&self, i: usize) -> Rect {
        let y = HEADER + (i / self.columns) as f32 * self.step;
        if self.rings {
            let w = (self.w - 2.0 * win::TILE) / self.columns as f32;
            return Rect::new(win::TILE + (i % self.columns) as f32 * w, y, w, self.step);
        }
        if !self.tiles {
            return Rect::new(4.0, y, self.w - 8.0, self.step);
        }
        let w = (self.w - 2.0 * win::TILE - (self.columns - 1) as f32 * TILE.1) / self.columns as f32;
        Rect::new(win::TILE + (i % self.columns) as f32 * (w + TILE.1), y, w, TILE.0)
    }

    /// On its way from one place to another.
    fn between(&self, place: f32) -> Rect {
        let (a, b, t) = (self.at(place.max(0.0) as usize), self.at(place.max(0.0).ceil() as usize), place.max(0.0).fract());
        Rect::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t, a.w, a.h)
    }

    fn stops(&self) -> Vec<f32> {
        list_stops(std::iter::repeat_n(self.step, self.rows), self.room + if self.tiles { TILE.1 } else { 0.0 })
    }

    fn view(&self) -> Rect {
        Rect::new(0.0, HEADER, self.w, self.room)
    }
}

/// The switch at the header's right.
fn power_rect(rc: Rect) -> Rect {
    Rect::new(rc.w - EDGE - 40.0, (HEADER - 20.0) / 2.0, 40.0, 20.0)
}

fn add_rect(rc: Rect) -> Rect {
    Rect::new(power_rect(rc).x - 8.0 - BUTTON, (HEADER - BUTTON) / 2.0, BUTTON, BUTTON)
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
        let chosen = w.opt("device");
        if chosen.is_empty() { all.first() } else { all.iter().find(|d| d.id == chosen) }
    }

    /// Small: the device chosen for it is no longer paired. (It never shows another in its place.)
    pub(in crate::widgets) fn bluetooth_gone(&self, w: &Widget) -> bool {
        let s = &self.wid.bluetooth.now;
        size_of(w) == "s" && s.known && empty(s).is_none() && self.bluetooth_one(w).is_none()
    }

    pub(in crate::widgets) fn bluetooth_track(&self, w: &Widget, rc: Rect) -> Option<Track> {
        if size_of(w) == "s" || self.widget_hidden(w) || empty(&self.wid.bluetooth.now).is_some() {
            return None;
        }
        let plan = self.bluetooth_plan(w, rc);
        let max = plan.stops().pop().unwrap_or(0.0);
        Track::right(win::bar_edge(rc, plan.tiles), HEADER, plan.room, plan.room, max, self.scrolled(w.id, max))
    }

    pub(in crate::widgets) fn bluetooth_wheel(&mut self, w: &Widget, notches: f32) -> bool {
        let (width, height) = super::super::inner_dims(w);
        let plan = self.bluetooth_plan(w, Rect::new(0.0, 0.0, width, height));
        size_of(w) != "s" && self.wheel_rows(w.id, notches, &plan.stops(), plan.step)
    }

    pub(in crate::widgets) fn bluetooth_parts(&self, w: &Widget, rc: Rect) -> Vec<(Rect, Part)> {
        let s = &self.wid.bluetooth.now;
        let mut parts = vec![];
        if !s.known || s.power == Power::Missing {
            return parts;
        }
        parts.push((power_rect(rc).inflate(6.0), Part::Tool(0)));
        let small = size_of(w) == "s";
        if !small && adds(s) {
            parts.push((add_rect(rc), Part::Tool(1)));
        }
        if let Some((text, button)) = empty(s) {
            parts.extend(button.map(|b| (self.win_ask_places(win::under_header(rc), self.widget_label(text), self.widget_label(b)).3, Part::Setup)));
        } else if self.bluetooth_gone(w) {
            parts.push((self.win_ask_places(win::under_header(rc), self.widget_label("wBtGone"), self.widget_label("wOpenSettings")).3, Part::Setup));
        } else if small {
            parts.extend(self.bluetooth_one(w).filter(|d| d.can).map(|d| (alone_rect(rc), Part::Device(key(d)))));
        } else {
            let plan = self.bluetooth_plan(w, rc);
            let off = self.scrolled(w.id, plan.stops().pop().unwrap_or(0.0));
            for (i, d) in s.devices.iter().enumerate().filter(|(_, d)| d.can) {
                parts.extend(in_view(plan.at(i).offset(0.0, -off), to_edge(plan.view(), rc.h)).map(|at| (at, Part::Device(key(d)))));
            }
        }
        parts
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
        let right = if !tools { rc.w - EDGE } else if small { power_rect(rc).x } else { add_rect(rc).x };
        self.win_header(dc, &icons::BLUETOOTH, self.widget_label("wBluetooth"), right - 2.0, look)?;
        if tools {
            let lit = self.wid.bluetooth.lit.map_or(0.0, |t| if self.moves(w) { t.at(Instant::now()) } else { t.to });
            self.win_switch(dc, power_rect(rc), lit, self.widget_hot(w.id, Part::Tool(0)), look)?;
            if !small && adds(s) {
                self.win_button(dc, add_rect(rc), &icons::ADD, self.widget_hot(w.id, Part::Tool(1)), false, look)?;
            }
        }
        if !s.known {
            return Ok(());
        }
        let e = crate::app::ease_out(self.anim_t(w.id, "btview"));
        self.coming_in(dc, Rect::new(0.0, HEADER, rc.w, rc.h - HEADER), e, 0.0, 6.0, || {
            if let Some((text, button)) = empty(s) {
                let Some(b) = button else { return self.widget_empty(dc, &icons::BLUETOOTH, text, rc, look) };
                return self.win_ask(dc, win::under_header(rc), &icons::BLUETOOTH, self.widget_label(text), self.widget_label(b), self.widget_hot(w.id, Part::Setup), look);
            }
            if self.bluetooth_gone(w) {
                return self.win_ask(dc, win::under_header(rc), &icons::BLUETOOTH, self.widget_label("wBtGone"), self.widget_label("wOpenSettings"), self.widget_hot(w.id, Part::Setup), look);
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
            cut_off(dc, to_edge(plan.view(), rc.h), || {
                // (One that goes away is under those that take its place.)
                let mut all: Vec<_> = self.wid.bluetooth.marks.iter().collect();
                all.sort_by(|a, b| (a.here.to + a.on.to).total_cmp(&(b.here.to + b.on.to)));
                all.into_iter().try_for_each(|m| {
                    let (at, here) = m.drawn(&plan, now, moves);
                    let at = at.offset(0.0, -off);
                    if !m.jumping(&plan, now, moves) {
                        return self.paint_device(dc, w, at, here, m, &plan, &v, look);
                    }
                    // (Here it is as it was, there as it is.)
                    let was = m.place.phase(now) < 0.45;
                    self.paint_device(dc, w, at, here, m, &plan, &|t| if was { t.from } else { t.to }, look)
                })
            })?;
            match self.bluetooth_track(w, rc) {
                Some(t) => self.paint_scroll(dc, &t, self.bar_grown(Bar::Widget(w.id)), look.fg, 1.0, 0.0),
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

    /// What a device says about itself, in the middle of the line `cy`. When that changes, it is gone
    /// and the next comes in (`e`: how far).
    #[allow(clippy::too_many_arguments)]
    fn paint_words(&self, dc: &Dc, m: &Mark, x: f32, cy: f32, align: f32, room: f32, ink: Color, e: f32) -> r::R<()> {
        let draw = |key: &'static str, off: f32| {
            let mut s = self.widget_label(key);
            // (How it connects, where there is room to say it.)
            if matches!(key, "wBtWake" | "wBtFailed") && self.win_width(s, Type::Caption) > room {
                s = self.widget_label("wBtNot");
            }
            self.win_text(dc, s, Type::Caption, x, cy + off * ROLL, align, room, alpha(ink, 1.0 - off * off)).map(|_| ())
        };
        if e >= 1.0 {
            return draw(says(&m.d), 0.0);
        }
        faded_by(dc, Rect::new(x - align * room, cy + WORDS.0, room, WORDS.1 - WORDS.0), 4.0, 4.0, || {
            draw(says(&m.d), 1.0 - crate::app::ease_out(e))
        })
    }

    /// Its icon, or the arc in its place while it connects.
    fn device_mark(&self, dc: &Dc, m: &Mark, cx: f32, cy: f32, busy: f32, ink: Color, arc: Color) -> r::R<()> {
        self.icon(dc, icon(m.d.kind), cx, cy, alpha(ink, (1.0 - 2.0 * busy).max(0.0)))?;
        if busy > 0.5 { self.paint_turning(dc, (cx, cy, 8.0), m, 2.0, alpha(arc, 2.0 * busy - 1.0)) } else { Ok(()) }
    }

    /// The same on a square that lights up while it is connected, as a button of Windows' Quick Settings:
    /// that is seen without reading.
    #[allow(clippy::too_many_arguments)]
    fn device_square(&self, dc: &Dc, m: &Mark, cy: f32, size: f32, on: f32, busy: f32, full: f32, look: &Look) -> r::R<()> {
        let at = Rect::new(EDGE, cy - size / 2.0, size, size);
        if look.glass && m.d.battery.is_some() {
            // (Around it how full its battery is: that it is connected, that says too.)
            let c = win::ring_color(look.light, m.d.battery.is_some_and(|b| b <= LOW));
            self.glass_ring(dc, (EDGE + size / 2.0, cy, size / 2.0 - 1.0), 2.5, full * on * (1.0 - busy), c, look)?;
            let ink = mix(look.fg2, look.fg, on);
            return super::super::gfx::scaled(dc, EDGE + size / 2.0, cy, 0.72, 0.72, || self.device_mark(dc, m, EDGE + size / 2.0, cy, busy, ink, ink));
        }
        if on < 1.0 {
            self.win_card(dc, at, 0.0, look)?;
        }
        r::fill_round(dc, rf(at), look.tile_rad(at), alpha(look.accent, on))?;
        // (The ink turns over in the middle, as what is under it does.)
        let ink = mix(look.fg2, look.on_accent, ((on - 0.4) / 0.2).clamp(0.0, 1.0));
        self.device_mark(dc, m, EDGE + size / 2.0, cy, busy, ink, ink)
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_device(&self, dc: &Dc, w: &Widget, at: Rect, here: f32, m: &Mark, plan: &Plan, v: &impl Fn(Tween) -> f32, look: &Look) -> r::R<()> {
        let (on, busy) = (v(m.on), v(m.busy));
        if here <= 0.0 {
            return Ok(());
        }
        let hot = if m.d.can { self.widget_hot(w.id, Part::Device(key(&m.d))) } else { 0.0 };
        let bad = if m.d.failed { look.down } else { look.fg2 };
        let row = || -> r::R<()> {
            self.win_row(dc, Rect::new(at.x, at.y + 1.0, at.w, at.h - 2.0), hot, false, look)?;
            let cy = at.y + at.h / 2.0;
            let ink = mix(look.fg2, look.fg, on);
            // (Clear of the ones above and below it in the lowest rows.)
            self.device_square(dc, m, cy, SQUARE.min(at.h - 4.0), on, busy, v(m.battery), look)?;
            let mut right = at.right() + 4.0 - EDGE;
            if let Some(b) = m.d.battery.filter(|_| m.d.connected) {
                let c = alpha(if b <= LOW { look.down } else { look.fg2 }, on);
                let said = self.win_text(dc, &format!("{b}%"), Type::Caption, right, cy, 1.0, 40.0, c)?;
                if look.glass {
                    // (The ring says the rest, and that it is connected.)
                    let words = 1.0 - on;
                    return if words > 0.0 { self.device_name_and_words(dc, m, right - (said + 12.0) * on, cy, ink, bad, words, look) } else { self.win_text(dc, &m.d.name, Type::Body, NAME, cy, 0.0, right - said - 12.0 - NAME, ink).map(|_| ()) };
                }
                self.icon(dc, battery_icon(b), right - said - 14.0, cy, c)?;
                right -= (said + 36.0) * on;
            }
            // (Its name first: how it is, in what that leaves.)
            let name = self.win_width(&m.d.name, Type::Body);
            let words = self.win_width(self.widget_label(says(&m.d)), Type::Caption);
            let room = (right - NAME - 12.0 - words.min(110.0)).max(40.0);
            self.win_text(dc, &m.d.name, Type::Body, NAME, cy, 0.0, room, ink)?;
            self.paint_words(dc, m, right, cy, 1.0, right - NAME - 12.0 - name.min(room), bad, v(m.said.1))
        };
        let square = || -> r::R<()> {
            // (The ink turns over in the middle, as the tile under it does: never the same as it.)
            let lit = ((on - 0.4) / 0.2).clamp(0.0, 1.0);
            if on < 1.0 {
                self.win_card(dc, at, hot, look)?;
            }
            // As a tile of Windows' Quick Settings that is on.
            r::fill_round(dc, rf(at), look.tile_rad(at), alpha(look.accent, on * (1.0 - 0.1 * hot)))?;
            let ink = mix(look.fg, look.on_accent, lit);
            self.device_mark(dc, m, at.x + 17.0, at.y + at.h / 2.0, busy, ink, ink)?;
            let (x, room) = (at.x + 36.0, at.right() - 8.0 - at.x - 36.0);
            self.win_text(dc, &m.d.name, Type::Body, x, at.y + 19.0, 0.0, room, ink)?;
            let mut end = room;
            let soft = mix(bad, alpha(look.on_accent, 0.75), lit);
            if let Some(b) = m.d.battery.filter(|_| m.d.connected) {
                let (percent, cy) = (format!("{b}%"), at.y + 37.0);
                let said = self.win_width(&percent, Type::Caption);
                if self.win_width(self.widget_label(says(&m.d)), Type::Caption) > room - said - 28.0 {
                    // (No room for both: that it is connected, its color says.)
                    self.icon(dc, battery_icon(b), x + 10.0, cy, alpha(soft, on))?;
                    self.win_text(dc, &percent, Type::Caption, x + 24.0, cy, 0.0, room - 24.0, alpha(soft, on))?;
                    return self.paint_words(dc, m, x, cy, 0.0, room, alpha(soft, 1.0 - on), v(m.said.1));
                }
                self.win_text(dc, &percent, Type::Caption, at.right() - 8.0, cy, 1.0, 40.0, alpha(soft, on))?;
                self.icon(dc, battery_icon(b), at.right() - 8.0 - said - 13.0, cy, alpha(soft, on))?;
                end -= (said + 28.0) * on;
            }
            self.paint_words(dc, m, x, at.y + 37.0, 0.0, end, soft, v(m.said.1))
        };
        // Beside each other: a ring with its icon in it, how full it is and its name under that.
        let ring = || -> r::R<()> {
            let (cx, cy) = (at.x + at.w / 2.0, at.y + 33.0);
            const RAD: f32 = 26.0;
            if hot > 0.0 {
                self.win_row(dc, Rect::new(at.x + 2.0, at.y, at.w - 4.0, at.h), hot, false, &Look { tile: look.tile.min(14.0), ..look.clone() })?;
            }
            let ink = mix(look.fg3, look.fg, on);
            let low = m.d.battery.is_some_and(|b| b <= LOW);
            let part = if m.d.battery.is_some() { v(m.battery) } else { 1.0 };
            let c = if m.d.battery.is_some() { win::ring_color(look.light, low) } else { look.fg };
            self.glass_ring(dc, (cx, cy, RAD), 5.5, part * on, alpha(c, 1.0 - 0.6 * busy), look)?;
            self.device_mark(dc, m, cx, cy, busy, ink, ink)?;
            let room = at.w - 8.0;
            let said = if let Some(b) = m.d.battery.filter(|_| m.d.connected && busy < 0.5) { format!("{b}%") } else { String::new() };
            if said.is_empty() {
                self.win_text(dc, &m.d.name, Type::Caption, cx, at.y + 74.0, 0.5, room, ink)?;
                let more = if m.d.connected || m.d.failed || busy >= 0.5 { self.widget_label(says(&m.d)) } else { "" };
                return self.win_text(dc, more, Type::Caption, cx, at.y + 91.0, 0.5, room, bad).map(|_| ());
            }
            self.win_text(dc, &said, Type::Strong, cx, at.y + 74.0, 0.5, room, if low { win::ring_color(look.light, true) } else { look.fg })?;
            self.win_text(dc, &m.d.name, Type::Caption, cx, at.y + 91.0, 0.5, room, look.fg2).map(|_| ())
        };
        let draw = || if plan.rings { ring() } else if plan.tiles { square() } else { row() };
        if here >= 1.0 {
            return draw();
        }
        r::push_layer(dc, rf(at), here)?;
        let res = draw();
        r::pop_layer(dc);
        res
    }

    /// A device's name and, as far as `words`, what it says about itself, up to `right`.
    #[allow(clippy::too_many_arguments)]
    fn device_name_and_words(&self, dc: &Dc, m: &Mark, right: f32, cy: f32, ink: Color, bad: Color, words: f32, _: &Look) -> r::R<()> {
        let name = self.win_width(&m.d.name, Type::Body);
        let said = self.win_width(self.widget_label(says(&m.d)), Type::Caption);
        let room = (right - NAME - 12.0 - said.min(110.0) * words).max(40.0);
        self.win_text(dc, &m.d.name, Type::Body, NAME, cy, 0.0, room, ink)?;
        self.paint_words(dc, m, right, cy, 1.0, right - NAME - 12.0 - name.min(room), alpha(bad, words), 1.0)
    }

    /// Small: one device, how it is and how full its battery.
    fn paint_device_alone(&self, dc: &Dc, w: &Widget, rc: Rect, m: &Mark, v: &impl Fn(Tween) -> f32, look: &Look) -> r::R<()> {
        let (on, busy) = (v(m.on), v(m.busy));
        let hot = if m.d.can { self.widget_hot(w.id, Part::Device(key(&m.d))) } else { 0.0 };
        if look.glass {
            // (One large ring in the middle, under it how full it is and what it is.)
            let (cx, cy, low) = (rc.w / 2.0, HEADER + 34.0, m.d.battery.is_some_and(|b| b <= LOW));
            if hot > 0.0 {
                let at = Rect::new(win::TILE, HEADER - 4.0, rc.w - 2.0 * win::TILE, rc.h - HEADER + 4.0 - win::TILE);
                self.win_row(dc, at, hot, false, look)?;
            }
            let c = if m.d.battery.is_some() { win::ring_color(look.light, low) } else { look.fg };
            let part = if m.d.battery.is_some() { v(m.battery) } else { 1.0 };
            self.glass_ring(dc, (cx, cy, 31.0), 6.5, part * on, alpha(c, 1.0 - 0.6 * busy), look)?;
            let ink = mix(look.fg3, look.fg, on);
            super::super::gfx::scaled(dc, cx, cy, 1.25, 1.25, || self.device_mark(dc, m, cx, cy, busy, ink, ink))?;
            let room = rc.w - 2.0 * EDGE;
            let (top, bottom) = match m.d.battery.filter(|_| m.d.connected && busy < 0.5) {
                Some(b) => (format!("{b}%"), m.d.name.as_str()),
                None => (m.d.name.clone(), self.widget_label(says(&m.d))),
            };
            self.win_text(dc, &top, Type::Strong, cx, rc.h - 37.0, 0.5, room, if low && on > 0.5 { win::ring_color(look.light, true) } else { look.fg })?;
            return self.win_text(dc, bottom, Type::Caption, cx, rc.h - 20.0, 0.5, room, if m.d.failed { look.down } else { look.fg2 }).map(|_| ());
        }
        self.win_row(dc, alone_rect(rc), hot, false, look)?;
        let (ink, room) = (mix(look.fg2, look.fg, on), rc.w - 2.0 * EDGE);
        let beside = rc.w - EDGE / 2.0 - NAME;
        self.device_square(dc, m, HEADER + 17.0, SQUARE, on, busy, v(m.battery), look)?;
        self.win_text(dc, &m.d.name, Type::Body, NAME, HEADER + 8.0, 0.0, beside, ink)?;
        self.paint_words(dc, m, NAME, HEADER + 26.0, 0.0, beside, if m.d.failed { look.down } else { look.fg2 }, v(m.said.1))?;
        let Some(b) = m.d.battery else { return Ok(()) };
        let c = if b <= LOW { look.down } else { look.accent };
        let ink = alpha(if b <= LOW { look.down } else { look.fg }, on);
        self.icon_from(dc, battery_icon(b), EDGE, HEADER + 66.0, ink)?;
        self.win_text(dc, &format!("{b}%"), Type::Subtitle, NAME, HEADER + 66.0, 0.0, rc.w - EDGE - NAME, ink)?;
        self.win_bar(dc, EDGE, HEADER + 95.0, room, v(m.battery) * on, c, look)
    }
}

/// Small: all of it under the header is the one device's.
fn alone_rect(rc: Rect) -> Rect {
    Rect::new(4.0, HEADER - 4.0, rc.w - 8.0, rc.h - HEADER - 4.0)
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
        // Four rows fit in the list, and four tiles.
        let end = |n: usize| *Plan::new(&w, rc, n).stops().last().unwrap();
        assert!(end(4) == 0.0 && (end(5) - 26.0).abs() < 0.01);
        w.opts.insert("view".into(), "tiles".into());
        let p = Plan::new(&w, rc, 4);
        assert_eq!((p.stops(), p.at(3).right(), p.at(3).bottom()), (vec![0.0], 344.0 - win::TILE, HEADER + 112.0));
        // One alone has all the width.
        assert_eq!(Plan::new(&w, rc, 1).at(0).w, 344.0 - 2.0 * win::TILE);
        let p = Plan::new(&w, rc, 7);
        assert_eq!(p.at(6).bottom() - p.stops().pop().unwrap(), p.view().bottom());
    }
}
