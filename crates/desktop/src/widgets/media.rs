//! Now playing: what Windows' media controls show (the song or video, its app, its cover, how
//! far along it is) with previous, play/pause and next. Any app that tells Windows what it plays
//! works: Spotify, browsers, Media Player, VLC…
//!
//! A thread of its own talks to Windows (GlobalSystemMediaTransportControlsSessionManager) while
//! a widget shows what plays: Windows tells it when that changes (and it looks every 10 seconds,
//! for apps that do not say).

use super::data::Got;
use super::gfx::{alpha, rf, round_clipped, Face};
use super::{on, size_of, tr, Look, Part};
use crate::app::App;
use deskboxes_core::snapshot::IconImage;
use deskboxes_core::{Rect, Widget};
use deskboxes_render::{self as r, Dc};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// What plays now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Playing {
    pub app: String,
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub can_prev: bool,
    pub can_next: bool,
    pub can_toggle: bool,
    /// Where it was (ms) at `at` (ms since 1970), and how long it is (0: not known).
    pub pos: i64,
    pub at: i64,
    pub end: i64,
}

#[derive(Default)]
pub struct MediaState {
    pub now: Option<Playing>,
    pub art: Option<deskboxes_render::Bitmap>,
}

#[derive(Clone, Copy)]
enum Cmd {
    Toggle,
    Prev,
    Next,
    /// Something changed: look again (`props`: the title and cover too).
    Look { props: bool },
    Stop,
}

/// The watching thread and what it is told by.
static WATCH: Mutex<Option<(Sender<Cmd>, std::thread::JoinHandle<()>)>> = Mutex::new(None);

fn unix_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// How often it looks by itself, and how long an app that has just said something changed is
/// given to finish saying so (a new song comes as several messages).
const LOOK_EVERY: Duration = Duration::from_secs(10);
const SETTLE: Duration = Duration::from_millis(60);

/// Whether a widget shows what plays: the thread runs just as long.
pub fn watch(on: bool) {
    let mut w = WATCH.lock().unwrap_or_else(|e| e.into_inner());
    if !on {
        if let Some((tx, _)) = w.take() {
            let _ = tx.send(Cmd::Stop);
        }
        return;
    }
    if w.as_ref().is_some_and(|(_, t)| !t.is_finished()) {
        return;
    }
    let (tx, rx) = channel::<Cmd>();
    let told = tx.clone();
    let t = std::thread::Builder::new().name("now-playing".into()).spawn(move || {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let mut w = Watcher { told: Some(told), ..Default::default() };
        let mut props = true;
        'watch: loop {
            w.look(props);
            props = false;
            // A command at once; what Windows says, once it has all come.
            let mut until = Instant::now() + LOOK_EVERY;
            loop {
                match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
                    Ok(Cmd::Stop) | Err(RecvTimeoutError::Disconnected) => break 'watch,
                    Ok(Cmd::Look { props: p }) => {
                        props |= p;
                        until = until.min(Instant::now() + SETTLE);
                    }
                    Ok(c) => {
                        w.command(c);
                        props = true;
                        break;
                    }
                    Err(RecvTimeoutError::Timeout) => break,
                }
            }
        }
        log::info!("now playing: stopped watching");
    });
    match t {
        Ok(t) => *w = Some((tx, t)),
        Err(e) => log::warn!("now playing: no thread: {e}"),
    }
}

fn send(c: Cmd) {
    if let Some((tx, _)) = WATCH.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        let _ = tx.send(c);
    }
}

use windows::Media::Control::{GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Manager};

#[derive(Default)]
struct Watcher {
    /// What Windows' own events tell the thread by.
    told: Option<Sender<Cmd>>,
    mgr: Option<Manager>,
    session: Option<Session>,
    /// Whom the session is (its app), and when its title and cover were last read.
    sid: String,
    props_at: i64,
    last: Option<Playing>,
    text: (String, String),
    art_key: String,
    /// It has found nothing playing once (an earlier watcher's song may have been shown).
    looked: bool,
}

/// An app's name as Windows shows it: from its package, else its program's.
fn app_name(aumid: &str) -> String {
    if let Ok(i) = windows::ApplicationModel::AppInfo::GetFromAppUserModelId(&windows::core::HSTRING::from(aumid)) {
        if let Ok(n) = i.DisplayInfo().and_then(|d| d.DisplayName()) {
            if !n.is_empty() {
                return n.to_string();
            }
        }
    }
    let s = aumid.rsplit(['\\', '!']).next().unwrap_or(aumid);
    let s = s.strip_suffix(".exe").or_else(|| s.strip_suffix(".EXE")).unwrap_or(s);
    let s = s.rsplit('.').next().unwrap_or(s);
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

fn read_art(r: &windows::Storage::Streams::IRandomAccessStreamReference) -> Option<IconImage> {
    let stream = r.OpenReadAsync().ok()?.join().ok()?;
    let size = stream.Size().ok()?.min(16 << 20) as u32;
    if size == 0 {
        return None;
    }
    let rd = windows::Storage::Streams::DataReader::CreateDataReader(&stream).ok()?;
    rd.LoadAsync(size).ok()?.join().ok()?;
    let mut buf = vec![0u8; size as usize];
    rd.ReadBytes(&mut buf).ok()?;
    super::data::decode_bytes(&buf, (320, 320)).map_err(|e| log::warn!("now playing cover: {e}")).ok()
}

impl Watcher {
    fn command(&mut self, c: Cmd) {
        let Some(s) = self.session.as_ref() else { return };
        let r = match c {
            Cmd::Toggle => s.TryTogglePlayPauseAsync().and_then(|a| a.join()),
            Cmd::Prev => s.TrySkipPreviousAsync().and_then(|a| a.join()),
            Cmd::Next => s.TrySkipNextAsync().and_then(|a| a.join()),
            Cmd::Look { .. } | Cmd::Stop => return,
        };
        if let Err(e) = r {
            log::warn!("now playing: command failed: {e}");
        }
    }

    /// `props`: the title and cover may have changed.
    fn look(&mut self, mut props: bool) {
        let say = |c: Cmd| {
            let tx = self.told.clone();
            move || {
                if let Some(tx) = &tx {
                    let _ = tx.send(c);
                }
                Ok(())
            }
        };
        if self.mgr.is_none() {
            match Manager::RequestAsync().and_then(|a| a.join()) {
                Ok(m) => {
                    let f = say(Cmd::Look { props: true });
                    let _ = m.CurrentSessionChanged(&windows::Foundation::TypedEventHandler::new(move |_, _| f()));
                    self.mgr = Some(m);
                }
                Err(e) => {
                    log::warn!("now playing: Windows' media controls not available: {e}");
                    return;
                }
            }
        }
        let cur = self.mgr.as_ref().and_then(|m| m.GetCurrentSession().ok());
        let Some(s) = cur else {
            self.session = None;
            self.sid.clear();
            let first = !std::mem::replace(&mut self.looked, true);
            if self.last.take().is_some() || !self.art_key.is_empty() || first {
                self.art_key.clear();
                super::data::post_widget(Got::Media { now: None, art: Some(None) });
            }
            return;
        };
        let sid = s.SourceAppUserModelId().map(|h| h.to_string()).unwrap_or_default();
        if sid != self.sid || self.session.is_none() {
            let (f, g, h) = (say(Cmd::Look { props: true }), say(Cmd::Look { props: false }), say(Cmd::Look { props: false }));
            let _ = s.MediaPropertiesChanged(&windows::Foundation::TypedEventHandler::new(move |_, _| f()));
            let _ = s.PlaybackInfoChanged(&windows::Foundation::TypedEventHandler::new(move |_, _| g()));
            let _ = s.TimelinePropertiesChanged(&windows::Foundation::TypedEventHandler::new(move |_, _| h()));
            self.sid = sid.clone();
            self.session = Some(s.clone());
            props = true;
        }
        let now = unix_ms();
        let mut art = None;
        // The title and cover: when the app says they changed, else every 10 seconds.
        if props || now - self.props_at >= LOOK_EVERY.as_millis() as i64 {
            self.props_at = now;
            if let Ok(p) = s.TryGetMediaPropertiesAsync().and_then(|a| a.join()) {
                let title = p.Title().map(|h| h.to_string()).unwrap_or_default();
                let artist = p.Artist().map(|h| h.to_string()).unwrap_or_default();
                let artist = if artist.is_empty() { p.AlbumArtist().map(|h| h.to_string()).unwrap_or_default() } else { artist };
                let key = format!("{sid}|{title}|{artist}|{}", p.AlbumTitle().map(|h| h.to_string()).unwrap_or_default());
                if key != self.art_key {
                    self.art_key = key;
                    art = Some(p.Thumbnail().ok().and_then(|t| read_art(&t)));
                }
                self.text = (title, artist);
            }
        }
        let mut np = Playing { app: app_name(&sid), title: self.text.0.clone(), artist: self.text.1.clone(), ..Default::default() };
        if let Ok(pi) = s.GetPlaybackInfo() {
            np.playing = pi.PlaybackStatus().map(|x| x.0 == 4).unwrap_or(false);
            if let Ok(c) = pi.Controls() {
                np.can_prev = c.IsPreviousEnabled().unwrap_or(false);
                np.can_next = c.IsNextEnabled().unwrap_or(false);
                np.can_toggle = c.IsPlayPauseToggleEnabled().unwrap_or(false) || c.IsPlayEnabled().unwrap_or(false) || c.IsPauseEnabled().unwrap_or(false);
            }
        }
        if let Ok(t) = s.GetTimelineProperties() {
            let ms = |d: windows::Foundation::TimeSpan| d.Duration / 10_000;
            let start = t.StartTime().map(ms).unwrap_or(0);
            np.end = t.EndTime().map(ms).unwrap_or(0) - start;
            np.pos = t.Position().map(ms).unwrap_or(0) - start;
            // (100 ns since 1601 → ms since 1970.)
            np.at = t.LastUpdatedTime().map(|d| (d.UniversalTime - 116_444_736_000_000_000) / 10_000).unwrap_or(now);
            if np.at <= 0 || np.at > now + 5_000 {
                np.at = now;
            }
        }
        if Some(&np) != self.last.as_ref() || art.is_some() {
            self.last = Some(np.clone());
            super::data::post_widget(Got::Media { now: Some(np), art });
        }
    }
}

/// "3:07", "1:02:45".
fn clock(ms: i64) -> String {
    let s = (ms / 1000).max(0);
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// The cover's corners: its own, else a little less round than the widget's (inside it, the
/// same radius looks rounder).
pub fn cover_radius(w: &Widget) -> f32 {
    w.opt("artradius").parse::<f32>().map(|r| r.clamp(0.0, 40.0)).unwrap_or_else(|_| cover_radius_auto(w))
}

/// The cover's corners until they are set.
pub fn cover_radius_auto(w: &Widget) -> f32 {
    (super::widget_radius(w) - 2.0).max(2.0)
}

/// Where a Now playing widget's pieces go.
struct Lay {
    art: Option<Rect>,
    x: f32,
    app_y: f32,
    title_y: f32,
    artist_y: f32,
    bar: Option<Rect>,
    /// The buttons' middle row: the middle of play/pause, its radius, and the gap to the others.
    ctl: (f32, f32, f32, f32),
}

fn lay(w: &Widget, rc: Rect) -> Lay {
    let art = on(w, "art", true);
    let prog = on(w, "progress", true);
    let p = 16.0;
    match size_of(w) {
        "s" => Lay {
            art: art.then(|| Rect::new(p, p, 56.0, 56.0)),
            x: if art { 82.0 } else { p },
            app_y: 32.0,
            title_y: 98.0,
            artist_y: 115.0,
            bar: None,
            ctl: (rc.w / 2.0, 140.0, 14.0, 38.0),
        },
        "m" => {
            let x = if art { 164.0 } else { p };
            let cx = x + (rc.w - p - x) / 2.0;
            Lay {
                art: art.then(|| Rect::new(p, p, 132.0, 132.0)),
                x,
                app_y: 30.0,
                title_y: 54.0,
                artist_y: 73.0,
                bar: prog.then(|| Rect::new(x, 90.0, rc.w - p - x, 4.0)),
                ctl: (cx, if prog { 131.0 } else { 118.0 }, 17.0, 44.0),
            }
        }
        _ => {
            let top = if art { p + 170.0 } else { p };
            Lay {
                art: art.then(|| Rect::new(p, p, rc.w - 2.0 * p, 170.0)),
                x: p,
                app_y: top + 20.0,
                title_y: top + 44.0,
                artist_y: top + 64.0,
                bar: prog.then(|| Rect::new(p, top + 80.0, rc.w - 2.0 * p, 4.0)),
                ctl: (rc.w / 2.0, if prog { top + 122.0 } else { top + 104.0 }, 19.0, 52.0),
            }
        }
    }
}

impl App {
    pub(super) fn media_parts(&self, w: &Widget, rc: Rect) -> Vec<(Rect, Part)> {
        if self.wid.media.now.is_none() {
            return vec![];
        }
        let (cx, cy, rad, gap) = lay(w, rc).ctl;
        let b = |x: f32, r: f32| Rect::new(x - r - 4.0, cy - r - 4.0, 2.0 * r + 8.0, 2.0 * r + 8.0);
        vec![(b(cx - gap, rad * 0.85), Part::Prev), (b(cx, rad), Part::Play), (b(cx + gap, rad * 0.85), Part::Next)]
    }

    pub(super) fn media_click(&mut self, part: Part) {
        match part {
            Part::Prev => send(Cmd::Prev),
            Part::Next => send(Cmd::Next),
            Part::Play => {
                // (Shown at once; Windows says so a moment later.)
                if let Some(n) = self.wid.media.now.as_mut() {
                    n.playing = !n.playing;
                    n.at = unix_ms();
                }
                send(Cmd::Toggle);
            }
            _ => {}
        }
        self.widget_changed(0);
    }

    pub(super) fn media_got(&mut self, now: Option<Playing>, art: Option<Option<IconImage>>) {
        self.wid.media.now = now;
        if let Some(a) = art {
            self.wid.media.art = a.and_then(|i| self.gpu.bitmap(&i).map_err(|e| log::warn!("cover bitmap: {e}")).ok());
        }
        self.widget_tick();
    }

    /// Whether a Now playing widget's time moves on (it is drawn again each second).
    pub(super) fn media_running(&self) -> bool {
        self.wid.media.now.as_ref().map(|n| n.playing && n.end > 0).unwrap_or(false) && self.shown_widgets().any(|w| w.kind == "media" && on(w, "progress", true))
    }

    pub(super) fn paint_media(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        let l = self.lang;
        let ly = lay(w, rc);
        let Some(n) = self.wid.media.now.as_ref() else {
            self.glyph(dc, "\u{E8D6}", 24.0, rc.w / 2.0, rc.h / 2.0 - 14.0, look.fg3)?;
            self.text(dc, tr(l, "Nothing playing", "Nic nie jest odtwarzane"), Face::Text, 13.0, 600, rc.w / 2.0, rc.h / 2.0 + 18.0, 0.5, rc.w - 24.0, look.fg2)?;
            if size_of(w) != "s" {
                self.text(dc, tr(l, "Play music or a video and it shows here", "Włącz muzykę lub film, a pojawi się tutaj"), Face::Small, 11.5, 400, rc.w / 2.0, rc.h / 2.0 + 37.0, 0.5, rc.w - 24.0, look.fg3)?;
            }
            return Ok(());
        };
        // The cover: filling its square (cut to it), else a note on a tile.
        if let Some(a) = ly.art {
            match self.wid.media.art.as_ref() {
                Some(b) => {
                    let sz = unsafe { b.GetSize() };
                    let k = (a.w / sz.width.max(1.0)).max(a.h / sz.height.max(1.0));
                    let (dw, dh) = (sz.width * k, sz.height * k);
                    let dst = Rect::new(a.x + (a.w - dw) / 2.0, a.y + (a.h - dh) / 2.0, dw, dh);
                    round_clipped(dc, &self.gpu.factory, a, cover_radius(w), || {
                        deskboxes_render::draw_bitmap(dc, b, rf(dst), 1.0);
                        Ok(())
                    })?;
                }
                None => {
                    r::fill_round(dc, rf(a), cover_radius(w), alpha(look.fg, 0.08))?;
                    self.glyph(dc, "\u{E8D6}", (a.h * 0.32).min(40.0), a.x + a.w / 2.0, a.y + a.h / 2.0, look.fg3)?;
                }
            }
        }
        let tw = rc.w - ly.x - 16.0;
        let small = size_of(w) == "s";
        let app = if on(w, "appname", true) { n.app.as_str() } else { "" };
        self.text(dc, app, Face::Small, 11.0, 400, ly.x, ly.app_y, 0.0, if small && ly.art.is_some() { rc.w - ly.x - 12.0 } else { tw }, look.fg3)?;
        let (tx, ttw) = if small { (16.0, rc.w - 32.0) } else { (ly.x, tw) };
        let title = if n.title.is_empty() { tr(l, "Untitled", "Bez tytułu") } else { &n.title };
        self.text(dc, title, Face::Text, if size_of(w) == "l" { 16.0 } else { 14.0 }, 600, tx, ly.title_y, 0.0, ttw, look.fg)?;
        self.text(dc, &n.artist, Face::Text, 12.5, 400, tx, ly.artist_y, 0.0, ttw, look.fg2)?;
        if let Some(bar) = ly.bar.filter(|_| n.end > 0) {
            let pos = (n.pos + if n.playing { unix_ms() - n.at } else { 0 }).clamp(0, n.end);
            let f = pos as f32 / n.end as f32;
            r::fill_round(dc, rf(bar), 2.0, look.line)?;
            r::fill_round(dc, r::rect(bar.x, bar.y, (bar.w * f).max(4.0), bar.h), 2.0, look.fg2)?;
            self.text(dc, &clock(pos), Face::Small, 11.0, 400, bar.x, bar.bottom() + 15.0, 0.0, 60.0, look.fg3)?;
            self.text(dc, &clock(n.end), Face::Small, 11.0, 400, bar.right(), bar.bottom() + 15.0, 1.0, 60.0, look.fg3)?;
        }
        // The buttons: previous, play/pause (on a disc), next.
        let (cx, cy, rad, gap) = ly.ctl;
        let hov = self.wid.hover.filter(|(h, _)| *h == w.id).and(self.wid.hover_part);
        for (part, x, g, enabled) in [(Part::Prev, cx - gap, "\u{E892}", n.can_prev), (Part::Next, cx + gap, "\u{E893}", n.can_next)] {
            let rr = rad * 0.85;
            if hov == Some(part) && enabled {
                r::fill_round(dc, r::rect(x - rr, cy - rr, 2.0 * rr, 2.0 * rr), rr, alpha(look.fg, 0.1))?;
            }
            self.glyph(dc, g, rad * 0.78, x, cy, if enabled { look.fg } else { look.fg3 })?;
        }
        let disc = if hov == Some(Part::Play) { look.fg } else { alpha(look.fg, 0.92) };
        r::fill_round(dc, r::rect(cx - rad, cy - rad, 2.0 * rad, 2.0 * rad), rad, if n.can_toggle { disc } else { look.fg3 })?;
        let on_disc = if super::gfx::lum(look.fg) > 0.5 { deskboxes_render::rgba(0, 0, 0, 0.85) } else { deskboxes_render::rgba(255, 255, 255, 0.95) };
        self.glyph(dc, if n.playing { "\u{E769}" } else { "\u{E768}" }, rad * 0.8, cx + if n.playing { 0.0 } else { rad * 0.06 }, cy, on_disc)?;
        Ok(())
    }
}
