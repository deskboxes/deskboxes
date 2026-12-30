//! How the Bluetooth widget looks and moves. Small shows one device, the others all of them, as a list
//! or as tiles (option "view"). A click connects or disconnects one that can be from here.

use crate::beat::Gone;
use super::super::gfx::{alpha, faded_by, mix, polyline, Face};
use super::super::icons::{self, Icon};
use super::super::motion::{in_view, list_stops, to_edge, Tween};
use super::super::win::{self, Type, BUTTON, EDGE, HEADER};
use super::super::{rf, size_of, App, Look, Part};
use super::{Device, Do, Power, Snapshot, State};
use crate::flex::{ThumbOf, PHONE};
use crate::scrollbar::{Bar, Track};
use deskboxes_core::model::Widget;
use deskboxes_core::Rect;
use deskboxes_render::{self as r, rgba, Color, Dc};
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
    /// Whether the switch is on: as Windows says, or as it was just turned.
    fn is_on(&self) -> bool {
        self.wanted.unwrap_or(self.now.power == Power::On)
    }

    /// The switch goes to `on` from where it is. True: that turns it.
    fn turn(&mut self, on: bool, now: Instant, seconds: f32) -> bool {
        (self.held, self.slid) = (None, None);
        if let Some(lit) = &mut self.lit {
            lit.retarget(f32::from(u8::from(on)), now, seconds);
        }
        let turns = on != self.is_on();
        if turns {
            self.wanted = Some(on);
        }
        turns
    }

    /// The switch is held: it stays where it is.
    fn hold(&mut self, now: Instant) {
        self.held = self.lit.map(|l| l.at(now));
        self.drag(0.0, now);
    }

    /// It is dragged `by` as much of its way.
    fn drag(&mut self, by: f32, now: Instant) {
        if let Some(from) = self.held {
            let at = (from + by).clamp(0.0, 1.0);
            self.lit = Some(Tween::new(at, at, now, 0.0));
        }
    }

    /// The same on glass, `by` DIPs away from where it was taken hold of: it turns a little past its other end, and
    /// back again as far from there. What it shows then, if that is something else.
    fn slide(&mut self, by: f32) -> Option<bool> {
        let (from, shows, _) = *self.slid.get_or_insert((0.0, self.is_on(), false));
        let on = (by - from).abs() > 25.0 / PHONE && (by > from) != shows;
        on.then(|| {
            self.slid = Some((by, !shows, true));
            !shows
        })
    }

    /// Where it goes when it is let go: to the nearer side, or after a click to the other one.
    fn goes_to(&self, dragged: bool) -> bool {
        if let Some((_, shows, true)) = self.slid {
            return shows;
        }
        if dragged && self.slid.is_none() { self.lit.is_some_and(|l| l.to >= 0.5) } else { !self.is_on() }
    }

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
        let on = s.power == Power::On;
        if self.wanted == Some(on) || s.power == Power::Missing || s.refused != self.now.refused {
            self.wanted = None;
        }
        let to = v(self.wanted.unwrap_or(on));
        let lit = self.lit.get_or_insert(Tween::new(to, to, now, 0.0));
        if self.held.is_none() {
            lit.retarget(to, now, seconds);
        }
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

/// A row on glass: a round sign, a name, what it is doing under that.
const GLASS_ROW: f32 = 42.0;

/// How the devices are laid out in a widget.
#[derive(Clone, Copy)]
struct Plan {
    tiles: bool,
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
        let columns = if tiles { n.clamp(1, 2) } else { 1 };
        let room = if tiles { win::tiles(rc) } else { win::content(rc) }.h;
        let mut plan = Plan { tiles, columns, rows: n.div_ceil(columns), w: rc.w, room, step: if tiles { TILE.0 + TILE.1 } else if super::super::is_glass(w) { GLASS_ROW } else { win::row_h(rc) } };
        // (Rows end before the scroll bar; it lies on the tiles.)
        if !tiles && !super::super::is_glass(w) && plan.stops().len() > 1 {
            plan.w -= win::BAR_ROOM;
        }
        plan
    }

    fn at(&self, i: usize) -> Rect {
        let y = HEADER + (i / self.columns) as f32 * self.step;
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
        let lit = |a: &App| a.wid.bluetooth.lit.map(|l| l.to >= 0.5);
        let was = lit(self);
        let other = self.wid.bluetooth.moved(&s, Instant::now(), seconds);
        let now = lit(self);
        if let (Some(_), Some(on)) = (was.filter(|w| Some(*w) != now), now) {
            self.bluetooth_thumbs(on, false);
        }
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

    /// Bluetooth is turned on or off with the switch, or with the button for it.
    fn bluetooth_turn(&mut self, on: bool) {
        let seconds = if crate::pages::windows_animates() { MOVE_S } else { 0.0 };
        let same = self.wid.bluetooth.lit.is_none_or(|l| (l.to >= 0.5) == on);
        self.bluetooth_thumbs(on, same);
        if self.wid.bluetooth.turn(on, Instant::now(), seconds) {
            self.wid.bluetooth.ask(Do::Radio(on));
        }
        let ids: Vec<u32> = self.shown_widgets().filter(|w| w.kind == "bluetooth" && self.moves(w)).map(|w| w.id).collect();
        for id in ids {
            self.anim_start(id, "btlit", seconds + 0.02);
        }
        self.widget_redraw();
    }

    /// The switches on glass show that it is `on`. (`same`: they did, all but one that was dragged.)
    fn bluetooth_thumbs(&mut self, on: bool, same: bool) {
        let ids: Vec<(u32, bool)> = self.shown_widgets().filter(|w| w.kind == "bluetooth" && super::super::is_glass(w)).map(|w| (w.id, self.moves(w))).collect();
        let at = power_rect(Rect::default());
        for (id, moves) in ids {
            if !same || self.thumb(ThumbOf::Switch(id)).is_some() {
                self.thumb_lit(ThumbOf::Switch(id), win::switch_way(at, true), win::switch_thumb(at), on, moves);
            }
        }
    }

    /// The thumb of the switch on glass goes `by` from where it is at rest.
    fn bluetooth_thumb(&mut self, id: u32, by: f32, held: bool) {
        let Some(w) = self.widget_by_id(id).filter(|w| super::super::is_glass(w)) else { return };
        let (moves, at) = (self.moves(w), power_rect(Rect::default()));
        let way = win::switch_way(at, true);
        let rest = if self.wid.bluetooth.is_on() { way } else { 0.0 };
        self.thumb_go(ThumbOf::Switch(id), rest, way, win::switch_thumb(at), rest + by, held, moves);
    }

    /// The switch is held, dragged (how far, in DIPs) or let go. The widget stays where it is meanwhile.
    pub(in crate::widgets) fn bluetooth_hold(&mut self, id: u32) {
        self.wid.bluetooth.hold(Instant::now());
        if self.widget_by_id(id).is_some_and(super::super::is_glass) {
            self.wid.bluetooth.slide(0.0);
            self.bluetooth_thumb(id, 0.0, true);
        }
    }

    pub(in crate::widgets) fn bluetooth_drag(&mut self, id: u32, by: f32) {
        if self.widget_by_id(id).is_some_and(super::super::is_glass) {
            let shows = self.wid.bluetooth.slide(by);
            self.bluetooth_thumb(id, by, true);
            if let Some(on) = shows {
                let at = power_rect(Rect::default());
                self.thumb_lit(ThumbOf::Switch(id), win::switch_way(at, true), win::switch_thumb(at), on, crate::pages::windows_animates());
            }
        } else {
            self.wid.bluetooth.drag(by / win::switch_way(power_rect(Rect::default()), false), Instant::now());
        }
        self.widget_redraw();
    }

    pub(in crate::widgets) fn bluetooth_let_go(&mut self, id: u32, dragged: bool) {
        let on = self.wid.bluetooth.goes_to(dragged);
        self.bluetooth_thumb(id, 0.0, false);
        self.bluetooth_turn(on);
    }

    /// It is no longer held, but not let go either (Esc): it is as it was.
    pub(in crate::widgets) fn bluetooth_lost(&mut self, id: u32) {
        self.bluetooth_thumb(id, 0.0, false);
        self.bluetooth_turn(self.wid.bluetooth.is_on());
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
        win::track(w, rc, plan.tiles, (HEADER, plan.room), max, self.scrolled(w.id, max))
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
            Part::Tool(0) => self.bluetooth_turn(!self.wid.bluetooth.is_on()),
            Part::Setup if s.power == Power::Off => self.bluetooth_turn(true),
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
            let lit = self.wid.bluetooth.lit.map_or(0.0, |t| if self.moves(w) { t.at(crate::beat::now()) } else { t.to });
            self.win_switch(dc, power_rect(rc), lit, self.widget_hot(w.id, Part::Tool(0)), self.thumb(ThumbOf::Switch(w.id)), look)?;
            if !small && adds(s) {
                if look.glass {
                    self.win_sign(dc, (w.id, Part::Tool(1)), add_rect(rc), &icons::ADD, win::Sign::Disc, look)?;
                } else {
                    self.win_button(dc, add_rect(rc), &icons::ADD, self.widget_hot(w.id, Part::Tool(1)), false, look)?;
                }
            }
        }
        if !s.known {
            return Ok(());
        }
        let e = crate::app::ease_out(self.anim_t(w.id, "btview"));
        self.coming_in(dc, Rect::new(0.0, HEADER, rc.w, rc.h - HEADER), e, 0.0, 6.0, || {
            if let Some((text, button)) = empty(s) {
                let Some(b) = button else { return self.widget_empty(dc, &icons::BLUETOOTH, text, rc, look) };
                return self.win_ask(dc, win::under_header(rc), &icons::BLUETOOTH, self.widget_label(text), self.widget_label(b), w.id, look);
            }
            if self.bluetooth_gone(w) {
                return self.win_ask(dc, win::under_header(rc), &icons::BLUETOOTH, self.widget_label("wBtGone"), self.widget_label("wOpenSettings"), w.id, look);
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
            self.scrolling(dc, to_edge(plan.view(), rc.h), rc.h, off, max, look, || {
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
                Some(t) => self.paint_scroll(dc, &t, self.bar_grown(Bar::Widget(w.id)), look.fg, self.bar_there(w.id, look), 0.0),
                None => Ok(()),
            }
        })
    }

    /// The arc around a device's icon while it connects.
    fn paint_turning(&self, dc: &Dc, (cx, cy, rad): (f32, f32, f32), m: &Mark, wide: f32, c: Color) -> r::R<()> {
        use std::f32::consts::TAU;
        let t = m.turns.gone();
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

    /// A device's sign on a disc: blue while it is connected.
    #[allow(clippy::too_many_arguments)]
    fn device_disc(&self, dc: &Dc, m: &Mark, cx: f32, cy: f32, rad: f32, on: f32, busy: f32, look: &Look) -> r::R<()> {
        use super::super::glass::{tinted, BLUE};
        r::fill_round(dc, r::rect(cx - rad, cy - rad, 2.0 * rad, 2.0 * rad), rad, mix(alpha(look.fg, 0.14), tinted(BLUE, look), on))?;
        let ink = mix(look.fg, if look.mono { look.on_accent } else { rgba(255, 255, 255, 1.0) }, on);
        super::super::gfx::scaled(dc, cx, cy, rad / 17.0, rad / 17.0, || self.device_mark(dc, m, cx, cy, busy, ink, ink))
    }

    /// How full a battery is, its right end at `right`: the figure and a small battery. Returns where it begins.
    #[allow(clippy::too_many_arguments)]
    fn battery_pill(&self, dc: &Dc, percent: u8, right: f32, cy: f32, on: f32, look: &Look) -> r::R<f32> {
        use super::super::glass::{tinted, GREEN, RED};
        let (w, h) = (22.0, 11.0);
        let x = right - w - 2.5;
        let ink = alpha(look.fg, 0.45 * on);
        r::stroke_round(dc, r::rect(x + 0.5, cy - h / 2.0 + 0.5, w - 1.0, h - 1.0), 3.4, ink, 1.0)?;
        r::fill_round(dc, r::rect(right - 1.6, cy - 2.0, 1.6, 4.0), 0.8, ink)?;
        let c = if percent <= LOW { tinted(RED, look) } else if percent > 50 { tinted(GREEN, look) } else { look.fg };
        r::fill_round(dc, r::rect(x + 2.0, cy - h / 2.0 + 2.0, ((w - 4.0) * f32::from(percent.min(100)) / 100.0).max(2.0), h - 4.0), 2.0, alpha(c, on))?;
        let said = self.text(dc, &format!("{percent}%"), Face::Text, 11.0, 600, x - 5.0, cy + 4.0, 1.0, 40.0, alpha(look.fg, 0.75 * on))?;
        Ok(x - 5.0 - said)
    }

    /// Its icon, or the arc in its place while it connects.
    fn device_mark(&self, dc: &Dc, m: &Mark, cx: f32, cy: f32, busy: f32, ink: Color, arc: Color) -> r::R<()> {
        self.icon(dc, icon(m.d.kind), cx, cy, alpha(ink, (1.0 - 2.0 * busy).max(0.0)))?;
        if busy > 0.5 { self.paint_turning(dc, (cx, cy, 8.0), m, 2.0, alpha(arc, 2.0 * busy - 1.0)) } else { Ok(()) }
    }

    /// The same on a square that lights up while it is connected, as a button of Windows' Quick Settings:
    /// that is seen without reading.
    #[allow(clippy::too_many_arguments)]
    fn device_square(&self, dc: &Dc, m: &Mark, cy: f32, size: f32, on: f32, busy: f32, look: &Look) -> r::R<()> {
        let at = Rect::new(EDGE, cy - size / 2.0, size, size);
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
            self.device_square(dc, m, cy, SQUARE.min(at.h - 4.0), on, busy, look)?;
            let mut right = at.right() + 4.0 - EDGE;
            if let Some(b) = m.d.battery.filter(|_| m.d.connected) {
                let c = alpha(if b <= LOW { look.down } else { look.fg2 }, on);
                let said = self.win_text(dc, &format!("{b}%"), Type::Caption, right, cy, 1.0, 40.0, c)?;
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
        let glass = || -> r::R<()> {
            let cy = at.y + at.h / 2.0;
            if hot > 0.0 {
                r::fill_round(dc, rf(Rect::new(at.x + 4.0, at.y + 1.0, at.w - 8.0, at.h - 2.0)), 12.0, alpha(look.fg, 0.08 * hot))?;
            }
            self.device_disc(dc, m, EDGE + 15.0, cy, 15.0, on, busy, look)?;
            let mut right = at.right() + 4.0 - EDGE;
            if let Some(b) = m.d.battery.filter(|_| m.d.connected) {
                right = self.battery_pill(dc, b, right, cy, on, look)? - 10.0;
            }
            let x = EDGE + 41.0;
            self.text(dc, &m.d.name, Face::Text, 13.0, 600, x, cy - 3.0, 0.0, right - x, mix(alpha(look.fg, 0.8), look.fg, on))?;
            self.text(dc, self.widget_label(says(&m.d)), Face::Text, 11.0, 400, x, cy + 12.5, 0.0, right - x, if m.d.failed { look.down } else { alpha(look.fg, 0.6) }).map(|_| ())
        };
        let draw = || if plan.tiles { square() } else if look.glass { glass() } else { row() };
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
            if hot > 0.0 {
                r::fill_round(dc, rf(alone_rect(rc)), 14.0, alpha(look.fg, 0.07 * hot))?;
            }
            self.device_disc(dc, m, EDGE + 21.0, HEADER + 21.0, 21.0, on, busy, look)?;
            if let Some(b) = m.d.battery.filter(|_| m.d.connected) {
                self.battery_pill(dc, b, rc.w - EDGE, HEADER + 21.0, on, look)?;
            }
            let room = rc.w - 2.0 * EDGE;
            self.text(dc, &m.d.name, Face::Text, 13.0, 600, EDGE, rc.h - 33.0, 0.0, room, look.fg)?;
            return self.text(dc, self.widget_label(says(&m.d)), Face::Text, 11.0, 400, EDGE, rc.h - 17.0, 0.0, room, if m.d.failed { look.down } else { alpha(look.fg, 0.6) }).map(|_| ());
        }
        self.win_row(dc, alone_rect(rc), hot, false, look)?;
        let (ink, room) = (mix(look.fg2, look.fg, on), rc.w - 2.0 * EDGE);
        let beside = rc.w - EDGE / 2.0 - NAME;
        self.device_square(dc, m, HEADER + 17.0, SQUARE, on, busy, look)?;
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
        Snapshot { power: Power::On, known: true, devices, refused: 0 }
    }

    #[test]
    fn the_switch_goes_where_it_is_dragged_and_turns_once() {
        let mut s = State::default();
        let t = Instant::now();
        let ms = |n: u64| t + Duration::from_millis(n);
        let on = shown(vec![]);
        s.moved(&on, t, MOVE_S);
        s.now = on.clone();
        let at = |s: &State, n: u64| s.lit.unwrap().at(ms(n));
        // Dragged there and back: nothing to turn.
        s.hold(t);
        s.drag(-0.7, t);
        assert!((at(&s, 0) - 0.3).abs() < 0.001);
        // (What Windows says meanwhile does not take it out of the hand.)
        s.moved(&shown(vec![device("a", true)]), ms(10), MOVE_S);
        assert!((at(&s, 400) - 0.3).abs() < 0.001);
        s.drag(-0.2, t);
        assert!(s.goes_to(true) && !s.turn(true, t, MOVE_S));
        assert_eq!(at(&s, 400), 1.0);
        // Let go beyond the middle: off, once, and it stays there until Windows has done it.
        s.hold(ms(500));
        s.drag(-3.0, ms(500));
        assert_eq!(at(&s, 500), 0.0);
        assert!(!s.goes_to(true) && s.turn(false, ms(500), MOVE_S) && !s.turn(false, ms(501), MOVE_S));
        s.moved(&on, ms(520), MOVE_S);
        assert_eq!(at(&s, 900), 0.0);
        let off = Snapshot { power: Power::Off, ..on.clone() };
        s.moved(&off, ms(900), MOVE_S);
        s.now = off.clone();
        assert!(!s.is_on() && s.wanted.is_none());
        // A click, and Windows would not: back.
        assert!(s.goes_to(false) && s.turn(true, ms(1000), MOVE_S) && s.is_on());
        s.moved(&Snapshot { refused: 1, ..off }, ms(1300), MOVE_S);
        assert_eq!((at(&s, 1300), at(&s, 1700)), (1.0, 0.0));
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
