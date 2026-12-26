//! Widgets whose contents are drawn with WinUI, by a process of their own (`deskboxes-shellhost.exe
//! --widgets`, shellhost/widgets/Host.cpp; docs/ARCHITECTURE.md §18).
//!
//! The card is drawn here as for any widget. What is on it is WinUI's while the widget is **live**: at
//! rest, with nothing over it that moves. Else the last picture WinUI made of it is drawn on the card,
//! so what moves is always drawn by this program alone, and a process that is slow, hung or gone
//! leaves pictures behind, not holes. Before each frame `wui_before_frame` works out which are live;
//! the picture of one going live is dropped once WinUI says it is on screen (`placed`).

use super::*;
use deskboxes_core::snapshot::IconImage;
use deskboxes_ipc::HostClient;
use std::collections::{BTreeMap, HashSet};
use std::time::Duration;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::WindowsAndMessaging::*;

/// The kinds drawn there. ("sample" is for tests: no gallery has it.)
const WINUI_KINDS: [&str; 2] = ["bluetooth", "sample"];
/// The texts on them (`widget_text`).
const TEXTS: [&str; 15] = [
    "wBluetooth", "wBtConnected", "wBtNot", "wBtConnecting", "wBtDisconnecting", "wBtFailed", "wBtConnect", "wBtDisconnect", "wBtWake", "wBtOff", "wBtTurnOn", "wBtNone", "wBtAdd", "wBtMissing", "wBtBattery",
];
/// Starts it again, looks whether it still answers, ends it when no widget needs it.
pub const T_WUI: usize = 69;
/// How often it is looked at while something of it is on screen, ms.
const LOOK_MS: u32 = 3000;
/// It has not put on screen what it was told for this long: it hangs.
const PLACE_LIMIT: Duration = Duration::from_secs(5);
/// Files dragged over a widget: its layer is out of the way for this long after the last sign.
const FILES_S: f32 = 1.0;

pub fn in_winui(kind: &str) -> bool {
    WINUI_KINDS.contains(&kind)
}

/// What the process, or the thread that starts it, has to say (`n`: which one, `State::n`).
pub enum Say {
    Started(std::io::Result<std::process::Child>),
    Ready(HostClient),
    Msg(serde_json::Value),
    Gone,
}

/// The contents of a widget as WinUI drew them last, `size` being the widget's then.
struct Picture {
    bitmap: r::Bitmap,
    px: (u32, u32),
    size: String,
}

/// A live widget's place, in pixels from the surface's corner, and its corners.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Spot {
    id: u32,
    at: (i32, i32, i32, i32),
    round: i32,
}

/// What one screen's layer was told, and what of it is on screen.
#[derive(Default)]
struct Layer {
    window: isize,
    want: Vec<Spot>,
    cut: Vec<Spot>,
    rev: u64,
    /// Told and not on screen yet, since.
    waits: Option<Instant>,
    on_screen: HashSet<u32>,
}

#[derive(Default)]
pub struct State {
    link: Option<HostClient>,
    child: Option<std::process::Child>,
    n: u32,
    starting: bool,
    ready: bool,
    starts: Vec<Instant>,
    /// Found hung at the last look.
    hung: bool,
    unused: Option<Instant>,
    layers: BTreeMap<usize, Layer>,
    layers_told: String,
    texts_told: Option<Lang>,
    /// Each widget as it was told, by id.
    told: HashMap<u32, String>,
    rev: u64,
    pictures: HashMap<u32, Picture>,
    pictures_changed: bool,
    pictures_read: bool,
    files: Option<Instant>,
    /// The desktop behind the boxes above the windows is drawn: all of it here (`App::paint_still`).
    pub still: std::cell::Cell<bool>,
    /// A frame of everything was drawn since it was last told what changed.
    pub due: bool,
}

impl State {
    /// Whether WinUI has widget `id`'s contents on screen `screen` now: nothing to draw here.
    fn shows(&self, screen: usize, id: u32) -> bool {
        self.layers.get(&screen).is_some_and(|l| l.on_screen.contains(&id) && l.want.iter().any(|s| s.id == id))
    }

    fn forget_process(&mut self) {
        self.link = None;
        self.ready = false;
        self.hung = false;
        self.layers.clear();
        self.layers_told.clear();
        self.texts_told = None;
        self.told.clear();
    }
}

/// "#AARRGGBB".
fn argb(c: Color) -> String {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02X}{:02X}{:02X}{:02X}", b(c.a), b(c.r), b(c.g), b(c.b))
}

/// `x` DIPs as the pixel it starts at.
fn px(x: f32, scale: f32) -> i32 {
    (x * scale).round() as i32
}

/// `r` in whole pixels: its place and size, each side where it is drawn.
fn spot(id: u32, r: Rect, round: f32, scale: f32) -> Spot {
    let (l, t) = (px(r.x, scale), px(r.y, scale));
    Spot { id, at: (l, t, px(r.w, scale), px(r.h, scale)), round: px(round, scale) }
}

fn spots_json(v: &[Spot]) -> Value {
    Value::Array(v.iter().map(|s| json!({ "id": s.id, "x": s.at.0, "y": s.at.1, "w": s.at.2, "h": s.at.3, "r": s.round })).collect())
}

impl App {
    fn wui_widgets(&self) -> impl Iterator<Item = &Widget> + '_ {
        self.layout.widgets.iter().chain(&self.layout.sidebar.widgets).chain(self.layout.parked.values().flat_map(|p| &p.widgets)).filter(|w| in_winui(&w.kind))
    }

    // ---------------------------------------------------------------- the process

    /// Starts it if a widget needs it and it is not there.
    fn wui_start(&mut self) {
        let u = &mut self.wid.wui;
        if u.link.is_some() || u.starting || self.quitting || self.args.no_host {
            return;
        }
        // (Failing again and again: tried again more slowly. The pictures stay meanwhile.)
        u.starts.retain(|t| t.elapsed().as_secs() < 60);
        if u.starts.len() >= 5 {
            log::error!("widget host started 5 times in a minute; again in 30 s");
            u.starts.clear();
            self.wui_timer(30_000);
            return;
        }
        let Some(exe) = crate::app::find_host(&self.args) else { return };
        u.starts.push(Instant::now());
        u.starting = true;
        u.n += 1;
        let (n, old) = (u.n, u.child.take());
        let name = format!("deskboxes-widgets-{}-{n}", std::process::id());
        let (profile, core) = (self.args.profile.clone(), self.msg_hwnd.0 as isize);
        let say = move |s: Say| crate::events::post(crate::events::Ev::Widgets(n, s));
        std::thread::spawn(move || {
            if let Some(mut c) = old {
                let _ = c.kill();
                let _ = c.wait();
            }
            let started = deskboxes_ipc::spawn_host(&exe, &name, profile.as_deref(), true);
            match &started {
                Ok(c) => log::info!("widget host started pid={}", c.id()),
                Err(e) => log::error!("cannot start the widget host {}: {e}", exe.display()),
            }
            let ok = started.is_ok();
            say(Say::Started(started));
            if !ok {
                return say(Say::Gone);
            }
            match HostClient::connect(&name, Duration::from_secs(30), move |m| say(m.map_or(Say::Gone, Say::Msg))) {
                Ok(c) => {
                    let _ = c.send("hello", json!({ "core": core }));
                    say(Say::Ready(c));
                }
                Err(e) => {
                    log::error!("cannot connect to the widget host: {e}");
                    say(Say::Gone);
                }
            }
        });
    }

    fn wui_timer(&self, ms: u32) {
        unsafe {
            SetTimer(Some(self.msg_hwnd), T_WUI, ms, None);
        }
    }

    pub fn wui_said(&mut self, n: u32, s: Say) {
        if n != self.wid.wui.n {
            // (One replaced since. Its process is ended by the thread that starts the next.)
            if let Say::Started(Ok(mut c)) = s {
                let _ = c.kill();
            }
            return;
        }
        let u = &mut self.wid.wui;
        match s {
            Say::Started(c) => u.child = c.ok(),
            Say::Ready(c) => {
                u.starting = false;
                u.link = Some(c);
            }
            Say::Msg(v) => self.wui_msg(&v),
            Say::Gone => {
                u.starting = false;
                u.forget_process();
                let mut clean = true;
                if let Some(mut c) = u.child.take() {
                    // (The pipe goes a moment before the process does.)
                    let end = Instant::now() + Duration::from_millis(200);
                    while matches!(c.try_wait(), Ok(None)) && Instant::now() < end {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    let _ = c.kill();
                    clean = c.wait().is_ok_and(|s| s.success());
                }
                if !self.quitting && !clean {
                    // (Told by a beta's ping: see `telemetry::count_crash`.)
                    deskboxes_shell::telemetry::count_crash(&self.paths.update, deskboxes_shell::telemetry::Part::Widgets);
                }
                if !self.quitting && self.wui_widgets().next().is_some() {
                    log::warn!("widget host gone; starting it again");
                    self.wui_timer(500);
                }
                // (Pictures in place of what it drew.)
                self.others_dirty = true;
                self.invalidate();
            }
        }
    }

    /// `T_WUI`.
    pub fn wui_look(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.msg_hwnd), T_WUI);
        }
        if self.quitting {
            return;
        }
        let used = self.wui_widgets().next().is_some();
        let u = &mut self.wid.wui;
        if u.link.is_none() {
            if used {
                self.wui_start();
            }
            return;
        }
        if !used {
            // (A widget removed can be back with Undo: not at once.)
            if u.unused.get_or_insert_with(Instant::now).elapsed().as_secs() >= 30 {
                log::info!("no widget needs the widget host: ended");
                // (Its end is not a failure.)
                u.n += 1;
                u.forget_process();
                if let Some(mut c) = u.child.take() {
                    let _ = c.wait();
                }
                return;
            }
            return self.wui_timer(LOOK_MS);
        }
        u.unused = None;
        // Files that were dragged over a widget went elsewhere.
        if u.files.is_some_and(|t| t.elapsed().as_secs_f32() >= FILES_S) {
            u.files = None;
            crate::anim::request_frame();
        }
        if crate::seen::display_off() {
            return self.wui_timer(10 * LOOK_MS);
        }
        // Two looks in a row, or something told and never shown: it hangs.
        let hung = u.layers.values().any(|l| l.window != 0 && unsafe { IsHungAppWindow(HWND(l.window as _)).as_bool() });
        let late = u.layers.values().any(|l| l.waits.is_some_and(|t| t.elapsed() > PLACE_LIMIT));
        if late || (hung && std::mem::replace(&mut u.hung, hung)) {
            log::warn!("the widget host does not answer: ended");
            if let Some(c) = u.child.as_mut() {
                let _ = c.kill();
            }
            return;
        }
        u.hung = hung;
        let files = u.files.is_some();
        if files || u.layers.values().any(|l| !l.want.is_empty() || l.waits.is_some()) {
            self.wui_timer(if files { 300 } else { LOOK_MS });
        }
    }

    /// The app ends.
    pub fn wui_stop(&mut self) {
        self.wui_save_pictures();
        let u = &mut self.wid.wui;
        u.n += 1;
        u.forget_process();
        // (It ends when the pipe does.)
        if let Some(mut c) = u.child.take() {
            let end = Instant::now() + Duration::from_millis(1000);
            while matches!(c.try_wait(), Ok(None)) {
                if Instant::now() > end {
                    let _ = c.kill();
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }

    fn wui_send(&self, t: &str, body: Value) {
        if let Some(c) = &self.wid.wui.link {
            let _ = c.send(t, body);
        }
    }

    fn wui_msg(&mut self, v: &Value) {
        let id = v["id"].as_u64().unwrap_or(0) as u32;
        match v["t"].as_str().unwrap_or("") {
            "ready" => {
                self.wid.wui.ready = true;
                self.others_dirty = true;
                self.wui_sync();
                for kind in WINUI_KINDS {
                    self.wui_data(kind);
                }
                self.invalidate();
            }
            "layer" => {
                let k = v["screen"].as_u64().unwrap_or(0) as usize;
                self.wid.wui.layers.entry(k).or_default().window = v["window"].as_i64().unwrap_or(0) as isize;
                self.wui_raise();
                self.others_dirty = true;
                crate::anim::request_frame();
                self.wui_timer(LOOK_MS);
            }
            "placed" => {
                let rev = v["rev"].as_u64().unwrap_or(0);
                let Some(l) = self.wid.wui.layers.values_mut().find(|l| l.rev == rev) else { return };
                l.waits = None;
                let now: HashSet<u32> = l.want.iter().map(|s| s.id).collect();
                // (Those that are there now: the picture under them goes.)
                self.wid.damage.extend(now.difference(&l.on_screen));
                l.on_screen = now;
                if !self.wid.damage.is_empty() {
                    crate::anim::request_widgets();
                }
            }
            "picture" => self.wui_picture(id, v),
            "hover" => {
                let on = (id != 0 && self.widget_by_id(id).is_some()).then_some((id, None));
                if self.wid.press.is_none() && (on.is_some() || self.wid.hover.current.is_some_and(|(i, _)| self.widget_by_id(i).is_some_and(|w| in_winui(&w.kind)))) {
                    self.set_widget_hover(on);
                }
            }
            "files" => {
                self.wid.wui.files = Some(Instant::now());
                crate::anim::request_frame();
                self.wui_timer(300);
            }
            "act" if v["act"] == "opt" => {
                if let (Some(k), Some(val)) = (v["key"].as_str(), v["value"].as_str()) {
                    if self.widget_by_id(id).is_some_and(|w| in_winui(&w.kind)) {
                        self.widget_set_opt(id, k, val);
                    }
                }
            }
            "act" => {
                let (key, val) = (v["key"].as_str().unwrap_or(""), v["value"].as_str().unwrap_or(""));
                // (Not what privacy mode hides: it is not on screen.)
                let Some(w) = self.widget_by_id(id).filter(|w| in_winui(&w.kind) && !self.widget_hidden(w)) else { return };
                match (w.kind.as_str(), key) {
                    ("bluetooth", "connect" | "disconnect") => self.wid.bluetooth.ask(bluetooth::Do::Connect(val.into(), key == "connect")),
                    ("bluetooth", "radio") => self.wid.bluetooth.ask(bluetooth::Do::Radio(val == "1")),
                    ("bluetooth", "add") => data::open_file(std::path::Path::new("ms-settings:bluetooth")),
                    _ => {}
                }
            }
            _ => {}
        }
    }

    // ---------------------------------------------------------------- what it is told

    /// What the service of widgets of `kind` knows now, if there is one.
    pub(super) fn wui_data(&self, kind: &str) {
        let value = match kind {
            "bluetooth" => self.wid.bluetooth.now.json(),
            _ => return,
        };
        // (Privacy mode: not told. Told once it is off again.)
        if self.wid.wui.ready && self.wui_widgets().any(|w| w.kind == kind && !self.widget_hidden(w)) {
            self.wui_send("data", json!({ "kind": kind, "value": value }));
        }
    }

    /// The screens' layers and the widgets, as they are now: what changed is told. After a frame of
    /// everything at rest, and when it starts.
    pub fn wui_sync(&mut self) {
        let used = self.wui_widgets().next().is_some();
        if !used && self.wid.wui.link.is_none() {
            return;
        }
        if used {
            self.wui_read_pictures();
            self.wui_start();
        } else if self.wid.wui.unused.is_none() {
            self.wui_look();
        }
        if !self.wid.wui.ready {
            return;
        }
        if self.wid.wui.texts_told.replace(self.lang) != Some(self.lang) {
            let list: serde_json::Map<String, Value> = TEXTS.iter().map(|k| (k.to_string(), label(self.lang, k).into())).collect();
            self.wui_send("texts", json!({ "list": list }));
        }
        let layers = self.wui_layers();
        let s = layers.to_string();
        if s != self.wid.wui.layers_told {
            self.wid.wui.layers_told = s;
            // (A screen's layer may be made anew: nothing of it is on screen until it says so.)
            self.wid.wui.layers.clear();
            self.wui_send("layers", json!({ "list": layers }));
        }
        // (What privacy mode hides is not told: it keeps what it had, and is not live.)
        let hidden: Vec<u32> = self.wui_widgets().filter(|w| self.widget_hidden(w)).map(|w| w.id).collect();
        let now: Vec<(u32, Value)> = self.wui_widgets().filter(|w| !hidden.contains(&w.id)).map(|w| (w.id, self.wui_model(w))).collect();
        for (id, m) in &now {
            let s = m.to_string();
            if self.wid.wui.told.get(id) != Some(&s) {
                self.wui_send("widget", json!({ "w": m }));
                self.wid.wui.told.insert(*id, s);
            }
        }
        let gone: Vec<u32> = self.wid.wui.told.keys().filter(|id| !hidden.contains(id) && !now.iter().any(|(i, _)| i == *id)).copied().collect();
        for id in gone {
            self.wui_send("gone", json!({ "w": id }));
            self.wid.wui.told.remove(&id);
            self.wid.wui.pictures.remove(&id);
        }
    }

    /// Each screen's surface: its window, and where WinUI's layer goes.
    fn wui_layers(&self) -> Value {
        let mine = self.above.map_or(self.hwnd, |a| a.1);
        let one = |k: usize, h: HWND, m: RECT, scale: f32| {
            let mut p = POINT { x: m.left, y: m.top };
            // A test's own window has the layer in it; on the desktop they are side by side.
            let parent = if self.desktop_mode { unsafe { GetParent(h) }.unwrap_or_default() } else { h };
            unsafe {
                let _ = ScreenToClient(parent, &mut p);
            }
            let (mut w, mut hh) = (m.right - m.left, m.bottom - m.top);
            if !self.desktop_mode {
                p = POINT::default();
                let mut c = RECT::default();
                unsafe {
                    let _ = GetClientRect(h, &mut c);
                }
                (w, hh) = (c.right, c.bottom);
            }
            json!({ "screen": k, "parent": parent.0 as isize, "surface": h.0 as isize, "x": p.x, "y": p.y, "w": w, "h": hh, "scale": scale })
        };
        let mut v = vec![one(self.cur, mine, self.mon, self.scale)];
        v.extend(self.screens.iter().enumerate().filter(|(k, s)| *k != self.cur && !s.hwnd.is_invalid()).map(|(k, s)| one(k, s.hwnd, s.mon_rect, s.scale)));
        v.sort_by_key(|o| o["screen"].as_u64());
        Value::Array(v)
    }

    fn wui_model(&self, w: &Widget) -> Value {
        let lk = self.look(w);
        let (dw, dh) = dims(w);
        json!({
            "id": w.id, "kind": w.kind, "size": size_of(w), "w": dw, "h": dh, "opts": w.opts,
            "edges": !self.settings.lock_all && (!w.locked || self.in_sidebar(w.id)),
            "look": {
                "light": lk.light, "fg": argb(lk.fg), "fg2": argb(lk.fg2), "fg3": argb(lk.fg3), "line": argb(lk.line),
                "accent": argb(lk.accent), "onAccent": argb(lk.on_accent), "font": w.opt("font"),
            },
        })
    }

    /// The layers over the surfaces again (Explorer or a live wallpaper changed the order).
    pub fn wui_raise(&self) {
        if !self.desktop_mode {
            return;
        }
        for l in self.wid.wui.layers.values().filter(|l| l.window != 0) {
            unsafe {
                let _ = SetWindowPos(HWND(l.window as _), Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
            }
        }
    }

    // ---------------------------------------------------------------- live or a picture

    /// Which widgets are live on this screen, and what lies over them.
    fn wui_live(&self) -> (Vec<Spot>, Vec<Spot>) {
        let none = (vec![], vec![]);
        let u = &self.wid.wui;
        if !u.ready || u.layers.get(&self.cur).is_none_or(|l| l.window == 0) || !self.shown_widgets().any(|w| in_winui(&w.kind)) {
            return none;
        }
        // Something is carried, slides or fades (the band that selects goes behind the widgets).
        let held = self.wid.press.as_ref().is_some_and(|p| p.moving.is_some() || p.resize.is_some());
        let dragging = !matches!(self.drag, Drag::None | Drag::Pending { .. } | Drag::Rubber { .. } | Drag::RightRubber { .. } | Drag::Bar { .. });
        let moving = held || dragging || self.drop_at.is_some() || u.files.is_some() || self.page_frame().is_some() || self.widget_gliding() || self.side_animating() || self.privacy_animating();
        if moving || !self.settings.show_icons || self.is_above() || self.tuck_alpha(None) < 0.998 || self.searching() || self.search.open || self.search.focused {
            return none;
        }
        let side = self.side_panel();
        // What is over the page's widgets, and moves or fades: under it they are pictures. (A tooltip:
        // where it can be at all.)
        let tips = self.tip.iter().map(|t| t.3).chain(self.btn_tip.iter().map(|t| t.1)).map(|p| Rect::new(p.x - 420.0, p.y - 240.0, 840.0, 480.0));
        let passing: Vec<Rect> = tips.chain(self.undo_bar_card()).chain(self.page_pill_rect()).collect();
        // What is over them and at rest: cut out of the layer.
        let mut over: Vec<(Rect, f32, bool)> = self
            .boxes_in_z_order()
            .filter(|b| self.tuck_alpha(Some(b)) > 0.002 && self.search_box_gone(b) < 1.0)
            .map(|b| (self.shown_rect(b), crate::app::radius(), self.openness(b) > 0.0 && !self.fully_open(b)))
            .collect();
        if self.pill_shown() {
            let p = self.pill_rect();
            over.push((p, p.h / 2.0, false));
        }
        let boxes_move = self.anim_roll || self.snap_animating();
        let (mut on, mut cut) = (vec![], vec![]);
        for (list, in_side) in [(&self.layout.widgets, false), (&self.layout.sidebar.widgets, true)] {
            if in_side && (!self.sidebar_here() || side.is_none()) {
                continue;
            }
            for (i, w) in list.iter().enumerate().filter(|(_, w)| in_winui(&w.kind)) {
                let at = self.widget_rect(w);
                let covered = list[i + 1..].iter().any(|o| self.widget_rect(o).intersects(&at))
                    || passing.iter().any(|p| p.intersects(&at))
                    || match side {
                        // (Scrolled partly out of its panel: cut off there by the core.)
                        Some(p) if in_side => at.y < p.y || at.bottom() > p.bottom(),
                        Some(p) => p.intersects(&at),
                        None => false,
                    };
                if covered || self.widget_hidden(w) || self.anim_t(w.id, "appear") < 1.0 || !u.told.contains_key(&w.id) {
                    continue;
                }
                if !in_side {
                    let above: Vec<_> = over.iter().filter(|(r, ..)| r.intersects(&at)).collect();
                    if above.iter().any(|(.., opening)| *opening || boxes_move) {
                        continue;
                    }
                    cut.extend(above.iter().map(|(r, round, _)| spot(0, *r, *round, self.scale)));
                }
                on.push(spot(w.id, at, if analog(w) { at.w / 2.0 } else { widget_radius(w) }, self.scale));
            }
        }
        (on, cut)
    }

    /// Before a frame of this screen: which widgets are live in it. True when that changed, and all of
    /// the frame has to be made.
    pub fn wui_before_frame(&mut self) -> bool {
        if self.wid.wui.link.is_none() {
            return false;
        }
        let (want, cut) = self.wui_live();
        let cur = self.cur;
        let u = &mut self.wid.wui;
        let Some(l) = u.layers.get_mut(&cur).filter(|l| l.window != 0) else { return false };
        if l.want == want && l.cut == cut {
            return false;
        }
        u.rev += 1;
        l.rev = u.rev;
        l.waits = Some(Instant::now());
        // (One that was not live has its picture until it is placed; one that moved too.)
        l.on_screen.retain(|id| l.want.iter().find(|s| s.id == *id).is_some_and(|s| want.contains(s)));
        (l.want, l.cut) = (want, cut);
        let body = json!({ "screen": cur, "rev": l.rev, "on": spots_json(&l.want), "cut": spots_json(&l.cut) });
        self.wui_send("place", body);
        self.wui_timer(LOOK_MS);
        true
    }

    // ---------------------------------------------------------------- pictures

    /// Whether WinUI shows widget `w`'s contents here now, and only what is under them is drawn.
    /// (While the boxes are above the windows, or go there: nothing. What stays on the desktop is
    /// drawn once, and keeps its pictures.)
    pub(super) fn wui_shows(&self, w: &Widget) -> bool {
        !self.wid.wui.still.get() && self.wid.wui.shows(self.cur, w.id)
    }

    /// What is on widget `w`'s card, from its last picture.
    pub(super) fn paint_wui(&self, dc: &Dc, w: &Widget, rc: Rect) -> r::R<()> {
        let u = &self.wid.wui;
        let Some(p) = u.pictures.get(&w.id).filter(|p| p.size == size_of(w)) else { return Ok(()) };
        // On whole pixels, as WinUI has it: moved by less, its text would go soft.
        let (at, s) = (self.widget_rect(w), self.scale);
        let snap = |v: f32| (v * s).round() / s - v;
        let (dx, dy) = (snap(at.x + self.pages.paint_dx), snap(at.y));
        // (A picture at this scale: each of its pixels on one of the screen's.)
        let same = p.px == (px(rc.w, s) as u32, px(rc.h, s) as u32);
        let (pw, ph) = if same { (p.px.0 as f32 / s, p.px.1 as f32 / s) } else { (rc.w, rc.h) };
        r::draw_bitmap(dc, &p.bitmap, r::rect(dx, dy, pw, ph), 1.0);
        Ok(())
    }

    fn wui_picture(&mut self, id: u32, v: &Value) {
        let (w, h) = (v["w"].as_u64().unwrap_or(0) as u32, v["h"].as_u64().unwrap_or(0) as u32);
        let Some(bgra) = v["px"].as_str().and_then(crate::update::base64) else { return };
        if w == 0 || h == 0 || w > 4096 || h > 4096 || bgra.len() != w as usize * h as usize * 4 {
            return log::warn!("widget {id}: a picture of {w}x{h} with {} bytes", bgra.len());
        }
        self.wui_keep_picture(id, IconImage { w, h, bgra }, v["size"].as_str().unwrap_or(""));
        self.wid.wui.pictures_changed = true;
        self.wid.shadows.borrow_mut().retain(|(_, i), _| *i != id);
        // (Seen where it is drawn: not live now, or on no card, where its shadow is.)
        let bare = self.widget_by_id(id).is_some_and(|w| bg_of(w) == Bg::None);
        if bare || !(0..self.screens.len().max(1)).any(|k| self.wid.wui.shows(k, id)) {
            self.wid.damage.insert(id);
            crate::anim::request_widgets();
        }
    }

    pub(super) fn wui_keep_picture(&mut self, id: u32, img: IconImage, size: &str) {
        match self.gpu.bitmap(&img) {
            Ok(bitmap) => {
                self.wid.wui.pictures.insert(id, Picture { bitmap, px: (img.w, img.h), size: size.into() });
            }
            Err(e) => log::warn!("widget {id}: picture: {e}"),
        }
    }

    /// The graphics device is another one: its pictures are asked for again.
    pub fn wui_device_changed(&mut self) {
        self.wid.wui.pictures.clear();
        self.wui_send("pictures", json!({}));
    }

    fn wui_pictures_file(&self) -> Option<std::path::PathBuf> {
        Some(self.paths.snapshot.parent()?.join("widget-pictures.bin"))
    }

    /// Kept for the next start, when they are there before WinUI is. (What was copied stays in memory.)
    fn wui_save_pictures(&mut self) {
        if !std::mem::take(&mut self.wid.wui.pictures_changed) {
            return;
        }
        let Some(file) = self.wui_pictures_file() else { return };
        let mut out = PICTURES_HEAD.to_vec();
        for w in self.wui_widgets().filter(|w| w.kind != "clipboard") {
            let Some(p) = self.wid.wui.pictures.get(&w.id) else { continue };
            let Ok((pw, ph, bgra)) = self.gpu.pixels_of(&p.bitmap) else { continue };
            write_picture(&mut out, w.id, &p.size, &IconImage { w: pw, h: ph, bgra });
        }
        if let Err(e) = deskboxes_core::persist::write_atomic(&file, &out) {
            log::warn!("widget pictures: {e}");
        }
    }

    fn wui_read_pictures(&mut self) {
        if std::mem::replace(&mut self.wid.wui.pictures_read, true) {
            return;
        }
        let Some(bytes) = self.wui_pictures_file().and_then(|f| std::fs::read(f).ok()) else { return };
        for (id, size, img) in read_pictures(&bytes) {
            if !self.wid.wui.pictures.contains_key(&id) && self.wui_widgets().any(|w| w.id == id && size_of(w) == size) {
                self.wui_keep_picture(id, img, &size);
            }
        }
    }
}

const PICTURES_HEAD: &[u8] = b"DBXWPIC1";

/// Its id, size ("s", "m", "l"), width and height, then its pixels.
fn write_picture(out: &mut Vec<u8>, id: u32, size: &str, img: &IconImage) {
    out.extend_from_slice(&id.to_le_bytes());
    out.push(size.bytes().next().unwrap_or(b'm'));
    out.extend_from_slice(&img.w.to_le_bytes());
    out.extend_from_slice(&img.h.to_le_bytes());
    out.extend_from_slice(&img.bgra);
}

/// The pictures in a file, as far as it makes sense.
fn read_pictures(b: &[u8]) -> Vec<(u32, String, IconImage)> {
    let mut v = vec![];
    let Some(mut b) = b.strip_prefix(PICTURES_HEAD) else { return v };
    while b.len() > 13 {
        let n = |at: usize| u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
        let (id, size, w, h) = (n(0), b[4], n(5), n(9));
        if !matches!(size, b's' | b'm' | b'l') || w == 0 || h == 0 || w > 4096 || h > 4096 {
            break;
        }
        let end = 13 + w as usize * h as usize * 4;
        let Some(px) = b.get(13..end) else { break };
        v.push((id, (size as char).to_string(), IconImage { w, h, bgra: px.to_vec() }));
        b = &b[end..];
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_read_back_as_written() {
        let img = |w: u32, h: u32, v: u8| IconImage { w, h, bgra: vec![v; (w * h * 4) as usize] };
        let mut f = PICTURES_HEAD.to_vec();
        write_picture(&mut f, 7, "m", &img(3, 2, 9));
        write_picture(&mut f, 8, "l", &img(1, 1, 5));
        let got = read_pictures(&f);
        assert_eq!(got.iter().map(|(i, s, p)| (*i, s.as_str(), p.w, p.h, p.bgra[0])).collect::<Vec<_>>(), [(7, "m", 3, 2, 9), (8, "l", 1, 1, 5)]);
        // (Cut off: those before the cut. Not one of these: none.)
        assert_eq!(read_pictures(&f[..f.len() - 1]).len(), 1);
        assert!(read_pictures(b"something else").is_empty());
    }

    #[test]
    fn a_color_as_the_host_reads_it() {
        assert_eq!(argb(rgba(255, 0, 16, 0.5)), "#80FF0010");
    }

    /// Two edges that are one line here are one there: a place starts where the last one ended.
    #[test]
    fn places_are_whole_pixels() {
        let s = spot(1, Rect::new(10.4, 20.6, 344.0, 164.0), 8.0, 1.25);
        assert_eq!((s.at, s.round), ((13, 26, 430, 205), 10));
    }

    #[test]
    fn fuzz_picture_file() {
        let mut f = PICTURES_HEAD.to_vec();
        write_picture(&mut f, 7, "m", &IconImage { w: 2, h: 2, bgra: vec![1; 16] });
        write_picture(&mut f, 9, "s", &IconImage { w: 1, h: 3, bgra: vec![2; 12] });
        deskboxes_fuzz::Fuzz::bytes("picture_file").seed(f).run(|b| {
            for (_, size, img) in read_pictures(b) {
                assert!(matches!(size.as_str(), "s" | "m" | "l"));
                assert_eq!(img.bgra.len(), img.w as usize * img.h as usize * 4);
            }
        });
    }
}
