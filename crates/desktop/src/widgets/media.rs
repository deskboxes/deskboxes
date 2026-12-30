//! Now playing: what Windows' media controls show (the song or video, its app, its cover, how
//! far along it is) with previous, play/pause and next. Any app that tells Windows what it plays
//! works: Spotify, browsers, Media Player, VLC…
//!
//! A thread of its own talks to Windows (GlobalSystemMediaTransportControlsSessionManager) while
//! a widget shows what plays: Windows tells it when that changes (and it looks every 10 seconds,
//! for apps that do not say).
//!
//! Apps say things a little at a time: a new song's title comes before its cover, and a pause is
//! done a moment after it is asked for. So the cover is read again whenever the app says something
//! changed and a second and three seconds after a new song (kept only when its bytes differ), and
//! a play, pause or seek asked for here is shown as asked until the app says so, never what it still
//! said just before (`clock.rs`: where the song is, from what the app tells).

use super::data::Got;
pub mod lyrics;
mod clock;
#[cfg(debug_assertions)]
mod sample;
mod style;
mod sung;
pub(super) use style::{art_backdrop, button_scale, num_blur, strength, BLUR, BUTTON_SCALE, STRENGTH};

use clock::{shown_after, Clock, Run};
use super::icons;
use super::gfx::{alpha, rf, round_clipped, Face};
use super::{on, size_of, Look, Part};
use crate::app::{ease_out, App};
use crate::flex::Pressed;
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
    track_key: String,
    pub playing: bool,
    /// Stopped only for a moment, as in a skip: it still shows as playing.
    pub brief: bool,
    pub can_prev: bool,
    pub can_next: bool,
    pub can_toggle: bool,
    pub can_seek: bool,
    /// The app says it is a video (browsers call theirs music): no song's words are looked for.
    video: bool,
    /// Where it was (ms) at `at` (ms since 1970), and how long it is (0: not known).
    pub pos: i64,
    pub at: i64,
    pub end: i64,
    start: i64,
    /// The same as it is shown (`clock.rs`).
    run: Option<Run>,
    /// The last click here the player was told of.
    done: u32,
}

#[derive(Default)]
pub struct MediaState {
    pub now: Option<Playing>,
    /// The last click here (a seek, a play or pause): its number, and when (ms since 1970).
    clicks: Option<(u32, i64)>,
    /// The second of it drawn last.
    pub(super) second: Option<i64>,
    previous_track: Option<Playing>,
    art: Option<style::Artwork>,
    previous_art: Option<style::Artwork>,
    pub lyrics: lyrics::Lyrics,
}

impl Playing {
    /// Whether it plays, as shown.
    pub fn shows_playing(&self) -> bool {
        self.playing || self.brief
    }

    fn position(&self, wall_ms: i64) -> i64 {
        self.run().shown(wall_ms).clamp(0, self.end.max(0))
    }

    /// How it goes on from here.
    fn run(&self) -> Run {
        self.run.unwrap_or_else(|| Run::new(self.pos, self.at, self.playing))
    }

    fn follow(&mut self, run: Run) {
        (self.playing, self.pos, self.at, self.run) = (run.playing, run.pos, run.at, Some(run));
    }
}

/// The song an app says it plays. It can say so in parts (the title, then the artist, the album
/// last): only another song starts at its beginning, not one whose details are still coming.
#[derive(Default)]
struct Song {
    title: String,
    artist: String,
    /// Since when (ms since 1970).
    since: i64,
}

/// How long after its title a song's artist may come.
const DETAILS_MS: i64 = 3_000;

impl Song {
    /// The app says this now. Whether it is another song than before.
    fn says(&mut self, title: &str, artist: &str, now: i64) -> bool {
        // (Nothing said for a moment, or between two songs: the last one still counts.)
        if title.is_empty() {
            return false;
        }
        let known = !self.title.is_empty();
        let late = title == self.title && (self.artist.is_empty() || now - self.since < DETAILS_MS);
        let same = title == self.title && artist == self.artist;
        (self.title, self.artist) = (title.into(), artist.into());
        // (Said for the first time: not another one either.)
        let other = known && !same && !late;
        if other || !known {
            self.since = now;
        }
        other
    }
}

const TRACK_CHANGE: &str = "media track";
const ART_CHANGE: &str = "media cover";

#[derive(Clone, Copy)]
enum Cmd {
    /// (Its number, whether it is to play, and when it was clicked.)
    Toggle(u32, bool, i64),
    Prev,
    Next,
    /// (Where to in the player's own ticks and in the song (ms), and when.)
    Seek(u32, i64, i64, i64),
    /// Something changed: look again (`props`: the title and cover too).
    Look { props: bool },
    ReloadArt,
    Stop,
}

/// The watching thread and what it is told by.
struct WatchThread {
    tx: Sender<Cmd>,
    thread: std::thread::JoinHandle<()>,
    stopping: bool,
}

static WATCH: Mutex<Option<WatchThread>> = Mutex::new(None);

fn unix_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// How often it looks by itself, and how long an app that has just said something changed is
/// given to finish saying so (a new song comes as several messages).
const LOOK_EVERY: Duration = Duration::from_secs(10);
const SETTLE: Duration = Duration::from_millis(60);
/// After a button: when to look if the app says nothing.
const AFTER_CMD: Duration = Duration::from_secs(1);
/// When a new song's cover is read again (some apps change it without saying so).
const COVER_AGAIN: [Duration; 2] = [Duration::from_secs(1), Duration::from_secs(3)];

/// Whether a widget shows what plays. Returns true if the previous watcher is still stopping.
pub fn watch(on: bool) -> bool {
    let mut w = WATCH.lock().unwrap_or_else(|e| e.into_inner());
    if w.as_ref().is_some_and(|w| w.thread.is_finished()) {
        *w = None;
    }
    if !on {
        if let Some(w) = w.as_mut().filter(|w| !w.stopping) {
            w.stopping = true;
            let _ = w.tx.send(Cmd::Stop);
        }
        return false;
    }
    if let Some(w) = w.as_ref() {
        return w.stopping;
    }
    #[cfg(debug_assertions)]
    if sample::play() {
        return false;
    }
    let (tx, rx) = channel::<Cmd>();
    let told = tx.clone();
    let t = std::thread::Builder::new().name("now-playing".into()).spawn(move || {
        let com_ok = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED).is_ok() };
        {
            let mut w = Watcher::default();
            w.told = Some(told);
            let mut props = true;
            'watch: loop {
                w.look(props);
                props = false;
                // A command at once; what Windows says, once it has all come. (Not looked at right
                // after a command: the app has not done it yet, and what it still says would show.)
                let mut until = (Instant::now() + LOOK_EVERY).min(w.due());
                loop {
                    match rx.recv_timeout(until.saturating_duration_since(crate::beat::now())) {
                        Ok(Cmd::Stop) | Err(RecvTimeoutError::Disconnected) => break 'watch,
                        Ok(Cmd::Look { props: p }) => {
                            props |= p;
                            until = until.min(Instant::now() + SETTLE);
                        }
                        Ok(Cmd::ReloadArt) => {
                            w.art_hash = None;
                            props = true;
                            break;
                        }
                        Ok(c) => {
                            let now = w.command(c);
                            props |= matches!(c, Cmd::Prev | Cmd::Next);
                            until = until.min(Instant::now() + if now { Duration::ZERO } else { AFTER_CMD }).min(w.due());
                        }
                        Err(RecvTimeoutError::Timeout) => break,
                    }
                }
            }
        }
        if com_ok {
            unsafe { windows::Win32::System::Com::CoUninitialize() };
        }
        log::info!("now playing: stopped watching");
    });
    match t {
        Ok(thread) => *w = Some(WatchThread { tx, thread, stopping: false }),
        Err(e) => log::warn!("now playing: no thread: {e}"),
    }
    false
}

fn send(c: Cmd) {
    if let Some(w) = WATCH.lock().unwrap_or_else(|e| e.into_inner()).as_ref().filter(|w| !w.stopping) {
        let _ = w.tx.send(c);
    }
}

use windows::Media::Control::{GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Manager};

#[derive(Default)]
struct Watcher {
    /// What Windows' own events tell the thread by.
    told: Option<Sender<Cmd>>,
    mgr: Option<Manager>,
    mgr_tok: Option<i64>,
    session: Option<Session>,
    sess_toks: [Option<i64>; 3],
    /// Whom the session is (its app), and when its title and cover were last read.
    sid: String,
    props_at: i64,
    last: Option<Playing>,
    clock: Clock,
    /// The last click dealt with.
    done: u32,
    song: Song,
    text: (String, String),
    video: bool,
    art_key: String,
    /// The cover shown, by its bytes (0: none; None: not known).
    art_hash: Option<u64>,
    /// When the cover is read again.
    art_again: Vec<Instant>,
    /// Until when a stop may be only a moment's (`brief`).
    rest: Option<Instant>,
    /// It has found nothing playing once (an earlier watcher's song may have been shown).
    looked: bool,
    /// Cached display names for AUMIDs so polls don't re-query AppInfo every 10 s.
    app_names: std::collections::HashMap<String, String>,
}

impl Watcher {
    fn unhook_session(&mut self) {
        if let Some(s) = self.session.take() {
            if let Some(t) = self.sess_toks[0].take() {
                let _ = s.RemoveMediaPropertiesChanged(t);
            }
            if let Some(t) = self.sess_toks[1].take() {
                let _ = s.RemovePlaybackInfoChanged(t);
            }
            if let Some(t) = self.sess_toks[2].take() {
                let _ = s.RemoveTimelinePropertiesChanged(t);
            }
        }
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.unhook_session();
        if let (Some(m), Some(t)) = (self.mgr.take(), self.mgr_tok.take()) {
            let _ = m.RemoveCurrentSessionChanged(t);
        }
    }
}

/// A program's name in the Start menu (Firefox tells who it is by a number only).
pub(super) fn start_menu_name(aumid: &str) -> Option<String> {
    use windows::Win32::UI::Shell::{IShellItem, SHCreateItemFromParsingName, SIGDN_NORMALDISPLAY};
    let path = windows::core::HSTRING::from(format!("shell:AppsFolder\\{aumid}"));
    unsafe {
        let name = SHCreateItemFromParsingName::<_, _, IShellItem>(&path, None).ok()?.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?;
        let s = name.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(name.0 as _));
        s.filter(|s| !s.is_empty())
    }
}

/// An app's name as Windows shows it: from its package, else the Start menu, else its program's.
fn app_name(aumid: &str) -> String {
    if let Ok(i) = windows::ApplicationModel::AppInfo::GetFromAppUserModelId(&windows::core::HSTRING::from(aumid)) {
        if let Ok(n) = i.DisplayInfo().and_then(|d| d.DisplayName()) {
            if !n.is_empty() {
                return n.to_string();
            }
        }
    }
    start_menu_name(aumid).unwrap_or_else(|| name_from_id(aumid))
}

fn name_from_id(aumid: &str) -> String {
    let s = aumid.rsplit(['\\', '!']).next().unwrap_or(aumid);
    let s = s.strip_suffix(".exe").or_else(|| s.strip_suffix(".EXE")).unwrap_or(s);
    let s = s.rsplit('.').next().unwrap_or(s);
    // (A number is no name: none is shown then.)
    if s.len() >= 12 && s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return String::new();
    }
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// The cover's file as the app gives it.
fn read_art(r: &windows::Storage::Streams::IRandomAccessStreamReference) -> Option<Vec<u8>> {
    let stream = r.OpenReadAsync().ok()?.join().ok()?;
    let size = stream.Size().ok()?.min(16 << 20) as u32;
    if size == 0 {
        return None;
    }
    let rd = windows::Storage::Streams::DataReader::CreateDataReader(&stream).ok()?;
    let loaded = rd.LoadAsync(size).ok()?.join().ok()?;
    if loaded == 0 {
        return None;
    }
    let mut buf = vec![0u8; loaded as usize];
    rd.ReadBytes(&mut buf).ok()?;
    Some(buf)
}

/// A cover's bytes as a number (0: no cover).
fn art_hash(bytes: Option<&[u8]>) -> u64 {
    use std::hash::{Hash, Hasher};
    bytes.map_or(0, |b| {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        b.hash(&mut h);
        h.finish() | 1
    })
}

/// Playing, from what the app says (`status`: Windows' PlaybackStatus): while it is changing
/// songs, as it was.
fn is_playing(status: i32, was: bool) -> bool {
    match status {
        4 => true,
        2 => was,
        _ => false,
    }
}

/// An app that stops the song says so at once, also when it only skips in it or waits for its next
/// part: a stop shows after this long, after a skip (`far`) a little longer.
fn stop_shows_after(far: bool) -> Duration {
    Duration::from_millis(if far { 1_200 } else { 400 })
}

/// Whether a song that does not play now is only stopped for a moment. `was`: it was shown playing;
/// `rest`: until when it may stand still.
fn brief(rest: &mut Option<Instant>, playing: bool, was: bool, far: bool, t: Instant) -> bool {
    if playing || !was {
        *rest = None;
        return false;
    }
    if far || rest.is_none() {
        *rest = Some(t + stop_shows_after(far));
    }
    rest.is_some_and(|until| t < until)
}

impl Watcher {
    /// Tells the player. Whether to look at once: it did not take it, so it is shown as it is.
    fn command(&mut self, c: Cmd) -> bool {
        if let Cmd::Toggle(id, ..) | Cmd::Seek(id, ..) = c {
            self.done = id;
        }
        let took = match (self.session.as_ref(), c) {
            (None, _) => false,
            (Some(s), Cmd::Toggle(_, on, at)) => {
                self.clock.ask(on, at);
                s.TryTogglePlayPauseAsync().and_then(|a| a.join()).map_err(|e| log::warn!("now playing: command failed: {e}")).unwrap_or(false)
            }
            (Some(s), Cmd::Seek(_, ticks, pos, at)) => {
                let took = s.TryChangePlaybackPositionAsync(ticks).and_then(|a| a.join()).map_err(|e| log::warn!("now playing: command failed: {e}")).unwrap_or(false);
                if took {
                    self.clock.seek(pos, at);
                }
                took
            }
            (Some(s), Cmd::Prev) => s.TrySkipPreviousAsync().and_then(|a| a.join()).unwrap_or(false),
            (Some(s), Cmd::Next) => s.TrySkipNextAsync().and_then(|a| a.join()).unwrap_or(false),
            _ => return false,
        };
        if !took && matches!(c, Cmd::Toggle(..) | Cmd::Seek(..)) {
            // (Said again though nothing changed: the click is undone.)
            self.clock.refused();
            self.last = None;
            return true;
        }
        false
    }

    /// When it should look again by itself: a cover to read again, or something the player has not
    /// done or said in time.
    fn due(&self) -> Instant {
        let far = Instant::now() + LOOK_EVERY;
        let cover = self.art_again.first().copied().unwrap_or(far);
        let clock = self.clock.due().map(|d| Instant::now() + Duration::from_millis((d - unix_ms()).max(0) as u64 + 5)).unwrap_or(far);
        let rest = self.rest.map(|t| t + Duration::from_millis(5)).unwrap_or(far);
        cover.min(clock).min(rest)
    }

    /// `props`: the app said the title and cover may have changed.
    fn look(&mut self, mut props: bool) {
        let t = Instant::now();
        // (A cover read again when the app says something changed, or when it is time.)
        let mut art_too = props;
        while self.art_again.first().is_some_and(|a| *a <= t) {
            self.art_again.remove(0);
            art_too = true;
        }
        props |= art_too;
        let told = self.told.clone();
        let say = |c: Cmd| {
            let tx = told.clone();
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
                    self.mgr_tok = m.CurrentSessionChanged(&windows::Foundation::TypedEventHandler::new(move |_, _| f())).ok();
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
            self.unhook_session();
            self.sid.clear();
            self.clock = Clock::default();
            self.art_again.clear();
            let first = !std::mem::replace(&mut self.looked, true);
            if self.last.take().is_some() || !self.art_key.is_empty() || first {
                self.art_key.clear();
                self.art_hash = None;
                super::data::post_widget(Got::Media { now: None, art: Some(None) });
            }
            return;
        };
        let sid = s.SourceAppUserModelId().map(|h| h.to_string()).unwrap_or_default();
        if self.session.as_ref() != Some(&s) || sid != self.sid {
            self.unhook_session();
            let (f, g, h) = (say(Cmd::Look { props: true }), say(Cmd::Look { props: false }), say(Cmd::Look { props: false }));
            self.sess_toks = [
                s.MediaPropertiesChanged(&windows::Foundation::TypedEventHandler::new(move |_, _| f())).ok(),
                s.PlaybackInfoChanged(&windows::Foundation::TypedEventHandler::new(move |_, _| g())).ok(),
                s.TimelinePropertiesChanged(&windows::Foundation::TypedEventHandler::new(move |_, _| h())).ok(),
            ];
            if sid != self.sid {
                self.clock = Clock::default();
            }
            self.sid = sid.clone();
            self.session = Some(s.clone());
            props = true;
            art_too = true;
        }
        let now = unix_ms();
        let mut art = None;
        // The title and cover: when the app says they changed, else every 10 seconds. The cover
        // is read for a new song, and again when the app says something changed (its cover may
        // come after its title), but made into a picture only when its bytes differ.
        if props || now - self.props_at >= LOOK_EVERY.as_millis() as i64 {
            self.props_at = now;
            if let Ok(p) = s.TryGetMediaPropertiesAsync().and_then(|a| a.join()) {
                let title = p.Title().map(|h| h.to_string()).unwrap_or_default();
                let artist = p.Artist().map(|h| h.to_string()).unwrap_or_default();
                let artist = if artist.is_empty() { p.AlbumArtist().map(|h| h.to_string()).unwrap_or_default() } else { artist };
                let key = format!("{sid}|{title}|{artist}|{}", p.AlbumTitle().map(|h| h.to_string()).unwrap_or_default());
                let new_song = key != self.art_key;
                if self.song.says(&title, &artist, now) {
                    self.clock.track_changed = true;
                }
                if new_song {
                    self.art_key = key;
                    self.art_again = COVER_AGAIN.iter().map(|d| t + *d).collect();
                }
                if new_song || art_too {
                    let bytes = p.Thumbnail().ok().and_then(|r| read_art(&r));
                    let h = art_hash(bytes.as_deref());
                    if self.art_hash != Some(h) {
                        self.art_hash = Some(h);
                        art = Some(bytes.and_then(|b| super::data::decode_bytes(&b, (320, 320)).map_err(|e| log::warn!("now playing cover: {e}")).ok()));
                    }
                }
                self.text = (title, artist);
                self.video = p.PlaybackType().and_then(|t| t.Value()).is_ok_and(|t| t == windows::Media::MediaPlaybackType::Video);
            }
        }
        let app = if let Some(n) = self.app_names.get(&sid) {
            n.clone()
        } else {
            let n = app_name(&sid);
            if self.app_names.len() >= 64 {
                self.app_names.clear();
            }
            self.app_names.insert(sid.clone(), n.clone());
            n
        };
        let mut np = Playing {
            app, title: self.text.0.clone(), artist: self.text.1.clone(),
            // (Without the album: it can come later, and is no other song.)
            track_key: format!("{sid}|{}|{}", self.text.0, self.text.1), video: self.video, ..Default::default()
        };
        if let Ok(pi) = s.GetPlaybackInfo() {
            let was = self.last.as_ref().is_some_and(|l| l.playing);
            np.playing = is_playing(pi.PlaybackStatus().map(|x| x.0).unwrap_or(0), was);
            if let Ok(c) = pi.Controls() {
                np.can_prev = c.IsPreviousEnabled().unwrap_or(false);
                np.can_next = c.IsNextEnabled().unwrap_or(false);
                np.can_toggle = c.IsPlayPauseToggleEnabled().unwrap_or(false) || c.IsPlayEnabled().unwrap_or(false) || c.IsPauseEnabled().unwrap_or(false);
                np.can_seek = c.IsPlaybackPositionEnabled().unwrap_or(false);
            }
        }
        let now = unix_ms();
        let mut far = false;
        if let Ok(t) = s.GetTimelineProperties() {
            let ms = |d: windows::Foundation::TimeSpan| d.Duration / 10_000;
            let start = t.StartTime().map(ms).unwrap_or(0);
            np.start = start;
            np.end = t.EndTime().map(ms).unwrap_or(0).saturating_sub(start);
            np.pos = t.Position().map(ms).unwrap_or(0).saturating_sub(start);
            // (100 ns since 1601 → ms since 1970.)
            np.at = t.LastUpdatedTime().map(|d| d.UniversalTime.saturating_sub(116_444_736_000_000_000) / 10_000).unwrap_or(0);
            let here = self.clock.run.shown(now);
            far = self.clock.sample.is_some_and(|s| s != (np.pos, np.at)) && np.pos.abs_diff(here) > 1_500;
        }
        let asked = self.clock.asked().is_some();
        self.clock.sync(&mut np, now);
        np.done = self.done;
        // (A stop asked for here shows at once.)
        let was = !asked && self.last.as_ref().is_some_and(Playing::shows_playing);
        np.brief = brief(&mut self.rest, np.playing, was, far, t);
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

/// The cover's corners: its own, else less round than the widget's around it.
pub fn cover_radius(w: &Widget) -> f32 {
    w.opt("artradius").parse::<f32>().map(|r| r.clamp(0.0, 40.0)).unwrap_or_else(|_| cover_radius_auto(w))
}

/// The cover's corners until they are set.
pub fn cover_radius_auto(w: &Widget) -> f32 {
    // (Two rounded corners one in the other run side by side where the inner radius is the outer one less
    // the room between them. With this much room that leaves nearly square covers in most widgets: about
    // two thirds of the outer one looks right for all of them. Windows has 4 in 8.)
    (super::widget_radius(w) * 0.64).round().max(2.0)
}

/// Where a Now playing widget's pieces go.
struct Lay {
    art: Option<Rect>,
    x: f32,
    text_w: f32,
    app: Option<(f32, f32, f32)>,
    title_y: f32,
    artist_y: Option<f32>,
    bar: Option<Rect>,
    times: bool,
    /// The buttons' middle row: the middle of play/pause, its radius, and the gap to the others.
    ctl: (f32, f32, f32, f32),
    /// The song's words, when shown.
    words: Option<Rect>,
    /// How large the title is.
    title: f32,
    /// Title and artist are in the middle, the times beside the bar.
    middle: bool,
    /// How large the buttons are (0: as Windows').
    signs: f32,
}

impl Lay {
    /// On the way (`t`: 0 to 1) to `to`: the cover shrinks to make room for the words, or grows
    /// back. (The texts don't cross it: they fade here and there.)
    fn towards(self, to: Lay, t: f32) -> Lay {
        let f = |a: f32, b: f32| a + (b - a) * t;
        let rect = |a: Option<Rect>, b: Option<Rect>| match (a, b) {
            (Some(a), Some(b)) => Some(Rect::new(f(a.x, b.x), f(a.y, b.y), f(a.w, b.w), f(a.h, b.h))),
            (_, b) => b,
        };
        Lay {
            art: rect(self.art, to.art),
            bar: rect(self.bar, to.bar),
            ctl: (f(self.ctl.0, to.ctl.0), f(self.ctl.1, to.ctl.1), f(self.ctl.2, to.ctl.2), f(self.ctl.3, to.ctl.3)),
            ..to
        }
    }
}

/// The large one with the song's words: the cover small beside the title, the words in the
/// middle, the bar and the buttons under them.
fn lay_words(w: &Widget, rc: Rect, n: &Playing) -> Lay {
    const P: f32 = super::win::EDGE;
    const COVER: f32 = 92.0;
    let art = on(w, "art", true);
    let artist = on(w, "artist", true) && !n.artist.is_empty();
    let app = on(w, "appname", true) && !n.app.is_empty();
    let progress = on(w, "progress", true) && n.end > 0;
    let times = progress && show_times(w);
    let buttons = w.opt("controls") != "none";
    let x = if art { COVER + 2.0 * P } else { P };
    let text_w = rc.w - x - P;
    // The lines beside the cover, in its middle (or, without it, at the top).
    let (app_h, title_h, artist_h) = (if app { 17.0 } else { 0.0 }, 24.0, if artist { 20.0 } else { 0.0 });
    let text_h = app_h + title_h + artist_h;
    let top = if art { P + (COVER - text_h) / 2.0 } else { P };
    let title_y = top + app_h + 18.0;
    let radius = 20.0;
    let cy = if progress { rc.h - 33.0 } else { rc.h - 38.0 };
    let bar = progress.then(|| Rect::new(P, if buttons { 270.0 } else { rc.h - if times { 34.0 } else { 20.0 } }, rc.w - 2.0 * P, 4.0));
    let head = if art { P + COVER } else { P + text_h };
    let end = bar.map_or(if buttons { cy - radius - 12.0 } else { rc.h - P }, |b| b.y - 10.0);
    Lay {
        art: art.then_some(Rect::new(P, P, COVER, COVER)),
        x,
        text_w,
        app: app.then_some((x, top + 12.0, text_w)),
        title_y,
        artist_y: artist.then_some(title_y + 20.0),
        bar,
        times,
        ctl: (rc.w / 2.0, cy, radius * f32::from(button_scale(w)) / 100.0, 52.0),
        words: Some(Rect::new(P, head + 10.0, rc.w - 2.0 * P, end - head - 10.0)),
        title: 18.0,
        middle: false,
        signs: 0.0,
    }
}

pub(super) fn show_times(w: &Widget) -> bool {
    on(w, "timestamps", size_of(w) != "s")
}

/// `words`: with room for the song's words.
fn lay(w: &Widget, rc: Rect, n: &Playing, words: bool) -> Lay {
    let ly = lay_usual(w, rc, n, words);
    if super::is_glass(w) { on_glass(ly, w, rc) } else { ly }
}

fn lay_usual(w: &Widget, rc: Rect, n: &Playing, words: bool) -> Lay {
    let art = on(w, "art", true);
    let artist = on(w, "artist", true) && !n.artist.is_empty();
    let app = on(w, "appname", true) && !n.app.is_empty();
    let progress = on(w, "progress", true) && n.end > 0;
    let times = progress && show_times(w);
    let (p, s) = (super::win::EDGE, size_of(w));
    if words {
        return lay_words(w, rc, n);
    }
    let scale = f32::from(button_scale(w)) / 100.0;
    let (cover, x, mut cy, radius, gap) = match s {
        "s" => (Rect::new(if app { p } else { (rc.w - 42.0) / 2.0 }, p, 42.0, 42.0), p, 137.0, 15.0, 38.0),
        "m" => (Rect::new(p, p, 132.0, rc.h - 2.0 * p), if art { 132.0 + 2.0 * p } else { p }, 132.0, 17.0, 43.0),
        _ => (Rect::new(p, p, rc.w - 2.0 * p, 176.0), p, if art { rc.h - 33.0 } else { rc.h / 2.0 + 51.0 }, 20.0, 52.0),
    };
    if !progress {
        cy -= if s == "l" { 13.0 } else { 6.0 };
    }
    let text_w = rc.w - x - p;
    let app_in_header = s == "s" && art;
    let text_end = match s {
        "s" => if art { 94.0 } else { 88.0 },
        "m" => if progress { 77.0 } else { 88.0 },
        _ if art => if progress { 256.0 } else { 264.0 },
        _ => (rc.h / 2.0) + if progress { -8.0 } else { 5.0 },
    };
    let lift = if s == "s" && !art { 13.0 } else { 0.0 };
    cy -= lift;
    let text_end = text_end - lift + if w.opt("controls") == "none" { 12.0 } else { 0.0 };
    let line = if s == "l" { 22.0 } else { 18.0 };
    let title_y = text_end - if artist { line } else { line / 2.0 };
    let app = app.then(|| {
        if app_in_header {
            let ax = cover.right() + p;
            (ax, cover.y + cover.h / 2.0 + 4.0, rc.w - p - ax)
        } else {
            (x, title_y - line - 2.0, text_w)
        }
    });
    let inset = if s == "s" && times { if n.end >= 3_600_000 { 50.0 } else { 34.0 } } else { 0.0 };
    Lay {
        art: art.then_some(cover),
        x,
        text_w,
        app,
        title_y,
        artist_y: artist.then_some(text_end),
        bar: progress.then(|| Rect::new(x + inset, text_end + 14.0, text_w - 2.0 * inset, 4.0)),
        times,
        ctl: (x + text_w / 2.0, cy, radius * scale, gap),
        words: None,
        title: match s { "s" => 14.0, "m" => 18.0, _ => 20.0 },
        middle: false,
        signs: 0.0,
    }
}

/// The same on glass: a thick bar, large buttons without a frame, and in the large one all of the cover, everything
/// under it in the middle.
fn on_glass(ly: Lay, w: &Widget, rc: Rect) -> Lay {
    let (p, scale) = (super::win::EDGE, f32::from(button_scale(w)) / 100.0);
    let bar = |b: Rect, h: f32| Rect { h, ..b };
    let (cx, cy, radius, _) = ly.ctl;
    match size_of(w) {
        _ if ly.words.is_some() => Lay { bar: ly.bar.map(|b| bar(b, 6.0)), ctl: (cx, cy, radius, 70.0), signs: 28.0 * scale, ..ly },
        // (Whose it is at the right, not beside the cover.)
        "s" => Lay { app: ly.app.map(|(x, _, room)| (if ly.art.is_some() { x } else { p }, p + 11.0, room)), bar: ly.bar.map(|b| bar(b, 5.0)), ctl: (cx, cy + 1.0, radius, 44.0), signs: 20.0 * scale, ..ly },
        "m" => Lay { bar: ly.bar.map(|b| bar(b, 6.0)), ctl: (cx, cy + 1.0, radius, 54.0), signs: 24.0 * scale, ..ly },
        _ => {
            let side = 184.0;
            let base = if ly.art.is_some() { 226.0 } else { 140.0 };
            let artist_y = ly.artist_y.map(|_| base + 20.0);
            let under = artist_y.unwrap_or(base);
            let inset = if ly.times { 46.0 } else { 0.0 };
            Lay {
                art: ly.art.map(|_| Rect::new((rc.w - side) / 2.0, p, side, side)),
                app: ly.app.map(|(x, _, room)| if ly.art.is_some() { (x, p + 11.0, (rc.w - side) / 2.0 - 2.0 * p + 8.0) } else { (x, base - 26.0, room) }),
                title_y: base,
                artist_y,
                bar: ly.bar.map(|_| Rect::new(p + inset, under + 19.0, rc.w - 2.0 * (p + inset), 6.0)),
                ctl: (rc.w / 2.0, if ly.bar.is_some() { under + 62.0 } else { under + 46.0 }, radius, 78.0),
                middle: true,
                signs: 30.0 * scale,
                ..ly
            }
        }
    }
}

impl Lay {
    fn buttons<'w>(&self, w: &'w Widget) -> impl Iterator<Item = (Part, f32)> + use<'w> {
        let (cx, _, _, gap) = self.ctl;
        let mode = w.opt("controls");
        [(Part::Prev, cx - gap), (Part::Play, cx), (Part::Next, cx + gap)]
            .into_iter().filter(move |(part, _)| match mode {
                "none" => false,
                "play" => *part == Part::Play,
                _ => true,
            })
    }
}

fn enabled(n: &Playing, part: Part) -> bool {
    match part {
        Part::Prev => n.can_prev,
        Part::Play => n.can_toggle,
        Part::Next => n.can_next,
        _ => false,
    }
}

// Only the drawn track changes. The hit rectangle and seek mapping stay fixed.
fn hovered_track(bar: Rect, hot: f32) -> Rect {
    Rect::new(bar.x, bar.y - hot, bar.w, bar.h + 2.0 * hot)
}

fn timeline_pos(n: &Playing, bar: Rect, x: f32) -> i64 {
    let fraction = ((x - bar.x) / bar.w).clamp(0.0, 1.0);
    (n.end as f64 * f64::from(fraction)).round() as i64
}

impl App {
    /// How it is laid out: with the song's words when there are some, else as without them.
    fn media_lay(&self, w: &Widget, rc: Rect, n: &Playing) -> Lay {
        lay(w, rc, n, self.lyrics_open(w))
    }

    pub(super) fn media_parts(&self, w: &Widget, rc: Rect) -> Vec<(Rect, Part)> {
        let Some(n) = self.wid.media.now.as_ref() else { return vec![] };
        let ly = self.media_lay(w, rc, n);
        let (_, cy, radius, gap) = ly.ctl;
        let h = (radius + 2.0).max(17.0);
        let mut parts: Vec<_> = ly.buttons(w).filter(|(part, _)| enabled(n, *part)).map(|(part, x)| {
            (Rect::new(x - gap / 2.0, cy - h, gap, 2.0 * h), part)
        }).collect();
        if let Some(bar) = ly.bar {
            parts.push((bar.inflate(5.0), Part::Timeline));
        }
        // (A line of the words: the song goes on from there. And the button back to the one sung.)
        if let Some(at) = ly.words {
            parts.extend(self.lyric_parts(w, at, n.can_seek));
        }
        parts
    }

    pub(super) fn media_can_seek(&self) -> bool {
        self.wid.media.now.as_ref().is_some_and(|n| n.can_seek)
    }

    pub(super) fn media_scrub_x(&self, id: u32) -> Option<f32> {
        let press = self.wid.press.as_ref().filter(|p| p.id == id)?;
        press.scrub_x.map(|x| x - press.rect.x)
    }

    pub(super) fn media_seek(&mut self, w: &Widget, at: Rect, x: f32) {
        let Some(n) = self.wid.media.now.as_ref().filter(|n| n.can_seek) else { return };
        let Some(bar) = self.media_lay(w, at, n).bar else { return };
        let pos = timeline_pos(n, bar, x);
        self.media_seek_to(pos);
    }

    fn media_seek_to(&mut self, pos: i64) {
        let click = self.click_number();
        let Some(n) = self.wid.media.now.as_mut().filter(|n| n.can_seek) else { return };
        let (ms, now) = (n.start.saturating_add(pos), unix_ms());
        // (There at once; the player is a moment later.)
        n.follow(Run::new(pos, now, n.playing));
        self.wid.media.clicks = Some((click, now));
        send(Cmd::Seek(click, ms.saturating_mul(10_000), pos, now));
        self.wid.gen += 1;
        self.widget_tick();
    }

    fn click_number(&self) -> u32 {
        self.wid.media.clicks.map_or(1, |c| c.0.wrapping_add(1))
    }

    pub(super) fn media_click(&mut self, part: Part) {
        if let Part::Row(i) = part {
            if let Some(pos) = self.lyric_start(i) {
                self.media_seek_to(pos);
            }
            return;
        }
        if part == Part::Tool(0) {
            return self.lyrics_back();
        }
        let click = self.click_number();
        let Some(n) = self.wid.media.now.as_mut() else { return };
        match part {
            Part::Prev if n.can_prev => send(Cmd::Prev),
            Part::Next if n.can_next => send(Cmd::Next),
            Part::Play if n.can_toggle => {
                // (Shown at once, where it is now; the app does it a moment later.)
                let want = !n.shows_playing();
                n.brief = false;
                let now = unix_ms();
                n.follow(n.run().turned(want, now));
                self.wid.media.clicks = Some((click, now));
                send(Cmd::Toggle(click, want, now));
            }
            _ => return,
        }
        self.widget_changed();
    }

    pub(super) fn media_got(&mut self, now: Option<Playing>, art: Option<Option<IconImage>>) {
        let old_track = self.wid.media.now.as_ref();
        let song_changed = old_track.map(|n| &n.track_key) != now.as_ref().map(|n| &n.track_key);
        let track_motion = song_changed && old_track.is_some() && now.is_some();
        let art_motion = art.is_some() && now.is_some() && old_track.is_some();
        let now = now.map(|n| shown_after(self.wid.media.clicks, old_track, n, unix_ms()));
        if song_changed || !now.as_ref().is_some_and(|n| n.can_seek && n.end > 0) {
            if let Some(p) = self.wid.press.as_mut().filter(|p| p.part == Some(Part::Timeline)) {
                p.scrub_x = None;
            }
        }
        if song_changed {
            self.wid.media.previous_track = self.wid.media.now.take().filter(|_| track_motion);
        }
        self.wid.media.now = now;
        if let Some(a) = art {
            let art = a.and_then(|i| style::Artwork::new(&self.gpu, &i).map_err(|e| log::warn!("cover bitmap: {e}")).ok());
            self.wid.media.previous_art = std::mem::replace(&mut self.wid.media.art, art).filter(|_| art_motion);
        }
        if track_motion || art_motion {
            self.for_each_screen(|app| {
                for w in app.shown_widgets().filter(|w| w.kind == "media" && app.moves(w)) {
                    if track_motion {
                        app.reply_animation(w.id, TRACK_CHANGE, crate::pace::NORMAL);
                    }
                    if art_motion {
                        app.reply_animation(w.id, ART_CHANGE, crate::pace::LARGE);
                    }
                }
            });
        }
        self.widget_due_all(true);
    }

    pub(super) fn media_forget_device(&mut self) {
        self.wid.media.art = None;
        self.wid.media.previous_art = None;
        send(Cmd::ReloadArt);
    }

    pub(super) fn media_release_previous(&mut self) {
        let anims = self.wid.anims.borrow();
        if !anims.keys().any(|(_, name)| *name == ART_CHANGE) {
            self.wid.media.previous_art = None;
        }
        if !anims.keys().any(|(_, name)| *name == TRACK_CHANGE) {
            self.wid.media.previous_track = None;
        }
    }

    /// Whether a Now playing widget's time moves on (it is drawn again each second).
    pub(super) fn media_running(&self) -> bool {
        self.wid.media.now.as_ref().is_some_and(|n| n.playing && n.end > 0)
    }

    /// The second of the song that plays, and how long until the next (ms).
    pub(super) fn media_second(&self) -> Option<(i64, u64)> {
        let pos = self.wid.media.now.as_ref().filter(|_| self.media_running())?.position(unix_ms());
        Some((pos / 1_000, (1_000 - pos % 1_000) as u64))
    }

    fn media_transition(&self, w: &Widget, what: &'static str) -> f32 {
        if self.moves(w) { ease_out(self.anim_t(w.id, what)) } else { 1.0 }
    }

    pub(super) fn paint_media(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        let l = self.lang;
        let Some(n) = self.wid.media.now.as_ref() else {
            return self.win_empty(dc, rc, &icons::MUSIC, deskboxes_i18n::t(l, deskboxes_i18n::S::WNothingPlaying), "", look);
        };
        let (open, turn) = (self.lyrics_open(w), self.media_transition(w, lyrics::VIEW));
        let ly = if turn < 1.0 { lay(w, rc, n, !open).towards(lay(w, rc, n, open), turn) } else { lay(w, rc, n, open) };
        // How much of what is where it was before still shows, and of what comes.
        let (going, coming) = ((1.0 - turn / 0.4).max(0.0), ((turn - 0.85) / 0.15).clamp(0.0, 1.0));
        if let Some(at) = ly.words {
            if turn < 1.0 {
                r::push_layer(dc, rf(at), coming)?;
            }
            let painted = self.paint_lyrics(dc, w, at, look);
            if turn < 1.0 {
                r::pop_layer(dc);
            }
            painted?;
        }
        if let Some(a) = ly.art {
            let radius = cover_radius(w).min(a.w.min(a.h) / 2.0);
            let t = self.media_transition(w, ART_CHANGE);
            let fit = w.opt("artfit") == "fit";
            let cover = |art: Option<&style::Artwork>, opacity| {
                if let Some(art) = art {
                    r::draw_bitmap(dc, &art.cover, rf(style::position_art(&art.cover, a, fit)), opacity);
                    Ok(())
                } else {
                    self.icon_sized(dc, &icons::MUSIC, if a.h > 60.0 { 40.0 } else { 20.0 }, a.x + a.w / 2.0, a.y + a.h / 2.0, alpha(look.fg3, opacity))
                }
            };
            r::fill_round(dc, rf(a), radius, alpha(look.fg, 0.07))?;
            round_clipped(dc, &self.gpu.factory, a, radius, || {
                if t < 1.0 {
                    cover(self.wid.media.previous_art.as_ref(), 1.0 - t)?;
                }
                cover(self.wid.media.art.as_ref(), t)
            })?;
            r::stroke_round(dc, rf(a.inflate(-0.5)), (radius - 0.5).max(0.0), alpha(look.fg, 0.14), 1.0)?;
        }
        let app = |ly: &Lay, n: &Playing, opacity: f32| match ly.app {
            Some((_, y, width)) if look.glass && (size_of(w) == "s" || ly.middle) && ly.art.is_some() => self.text(dc, &n.app, Face::Small, 12.0, 400, rc.w - super::win::EDGE, y, 1.0, width, alpha(look.fg2, opacity)).map(|_| ()),
            Some((_, y, width)) if ly.middle && ly.art.is_none() => self.text(dc, &n.app, Face::Small, 12.0, 400, rc.w / 2.0, y, 0.5, width, alpha(look.fg2, opacity)).map(|_| ()),
            Some((x, y, width)) => self.text(dc, &n.app, Face::Small, 12.0, 400, x, y, 0.0, width, alpha(look.fg2, opacity)).map(|_| ()),
            None => Ok(()),
        };
        let t = self.media_transition(w, TRACK_CHANGE);
        if turn < 1.0 {
            let old = self.wid.media.previous_track.as_ref().filter(|_| t < 1.0).unwrap_or(n);
            let from = lay(w, rc, old, !open);
            app(&from, old, going)?;
            self.paint_media_text(dc, w, &from, old, going, 0.0, look)?;
        }
        app(&ly, n, coming)?;
        if let Some(previous) = self.wid.media.previous_track.as_ref().filter(|_| t < 0.55 && turn >= 1.0) {
            self.paint_media_text(dc, w, &lay(w, rc, previous, open), previous, (1.0 - t / 0.55).max(0.0), -5.0 * t, look)?;
        }
        self.paint_media_text(dc, w, &ly, n, ((t - 0.30) / 0.70).clamp(0.0, 1.0) * coming, 5.0 * (1.0 - t), look)?;
        let small = size_of(w) == "s";
        if let Some(bar) = ly.bar {
            let scrub_x = self.media_scrub_x(w.id);
            let pos = scrub_x.map_or_else(
                || n.position(unix_ms()),
                |x| timeline_pos(n, bar, x),
            );
            let hot = if n.can_seek { self.widget_hot(w.id, Part::Timeline) } else { 0.0 };
            let track = hovered_track(bar, hot);
            let radius = track.h * 0.5;
            let filled = bar.w * (pos as f32 / n.end as f32).clamp(0.0, 1.0);
            // (On glass white as everything else, until it is given a color.)
            let ink = if look.glass && w.opt("accent").is_empty() { alpha(look.fg, 0.92) } else { look.accent };
            r::fill_round(dc, rf(track), radius, alpha(look.fg, if look.glass { 0.24 } else { 0.18 } + 0.09 * hot))?;
            if filled > 0.0 {
                r::fill_round(dc, r::rect(track.x, track.y, filled, track.h), radius.min(filled / 2.0), ink)?;
            }
            if hot > 0.0 && !look.glass {
                let x = bar.x + filled.clamp(3.0, bar.w - 3.0);
                let mid = track.y + radius;
                let knob = 2.0 + 2.5 * hot;
                dc.fill(r::Shape::Circle(x, mid, knob + 1.0), alpha(look.on_accent, 0.72 * hot))?;
                dc.fill(r::Shape::Circle(x, mid, knob), alpha(look.accent, hot))?;
            }
            if ly.times {
                let small = small || ly.middle;
                let y = if small { bar.y + bar.h / 2.0 + 4.2 } else { bar.bottom() + 14.0 };
                let width = if small { bar.x - ly.x - 3.0 } else { 65.0 };
                // (The small one's are beside the bar, the others' under its ends.)
                let (x0, x1) = if small { (ly.x, ly.x + ly.text_w) } else { (bar.x, bar.right()) };
                self.text(dc, &clock(pos), Face::Small, 12.0, 400, x0, y, 0.0, width, look.fg2)?;
                self.text(dc, &clock(n.end), Face::Small, 12.0, 400, x1, y, 1.0, width, look.fg2)?;
            }
        }
        self.paint_media_buttons(dc, w, &ly, n, look)
    }

    fn paint_media_text(&self, dc: &Dc, w: &Widget, ly: &Lay, n: &Playing, opacity: f32, dy: f32, look: &Look) -> r::R<()> {
        let title = if n.title.is_empty() { deskboxes_i18n::t(self.lang, deskboxes_i18n::S::WUntitled) } else { &n.title };
        let (x, align) = if ly.middle { (ly.x + ly.text_w / 2.0, 0.5) } else { (ly.x, 0.0) };
        self.text(dc, title, if ly.title < 18.0 { Face::Text } else { Face::Display }, ly.title, 600, x, ly.title_y + dy, align, ly.text_w, alpha(look.fg, opacity))?;
        if let Some(y) = ly.artist_y {
            self.text(dc, &n.artist, Face::Text, if size_of(w) == "s" { 12.0 } else { 14.0 }, 400, x, y + dy, align, ly.text_w, alpha(look.fg2, opacity))?;
        }
        Ok(())
    }

    fn paint_media_buttons(&self, dc: &Dc, w: &Widget, ly: &Lay, n: &Playing, look: &Look) -> r::R<()> {
        let (cx, cy, radius, gap) = ly.ctl;
        let style = w.opt("buttonstyle");
        let (pill, tiles) = (style == "pill", style == "tiles");
        if pill && !matches!(w.opt("controls"), "play" | "none") {
            let hw = gap + radius + 1.5;
            let h = radius + 2.0;
            let tray = Rect::new(cx - hw, cy - h, 2.0 * hw, 2.0 * h);
            r::fill_round(dc, rf(tray), h, alpha(look.fg, 0.09))?;
            r::stroke_round(dc, rf(tray.inflate(-0.5)), h - 0.5, alpha(look.fg, 0.12), 1.0)?;
        }
        for (part, x) in ly.buttons(w) {
            let play = part == Part::Play;
            let available = enabled(n, part);
            let hot = if available { self.widget_hot(w.id, part) } else { 0.0 };
            // (Only a style of its own gives play the accent color.)
            let primary = play && available && (pill || tiles);
            // Half as high and as wide as it is.
            let hh = if pill && !play { radius * 0.83 } else { radius.max(if pill { 0.0 } else { 16.0 * f32::from(button_scale(w)) / 100.0 }) };
            let hw = if pill && play { (radius + 5.0).min(gap * 0.48) } else { hh };
            let back = if primary {
                alpha(look.accent, 1.0 - 0.1 * hot)
            } else {
                alpha(look.fg, if tiles { 0.07 + 0.05 * hot } else { 0.09 * hot })
            };
            let color = match (available, primary) {
                (true, true) => style::on_fill(look.accent),
                (true, false) => look.fg,
                _ => alpha(look.fg, 0.36),
            };
            let icon = match part {
                Part::Play if n.shows_playing() => &icons::PAUSE,
                Part::Play => &icons::PLAY,
                Part::Prev if ly.signs > 0.0 => &icons::BACKWARD,
                _ if ly.signs > 0.0 => &icons::FORWARD,
                Part::Prev => &icons::PREVIOUS,
                _ => &icons::NEXT,
            };
            let size = if size_of(w) == "l" { 20.0 } else { 16.0 } * f32::from(button_scale(w)) / 100.0;
            let size = if ly.signs > 0.0 { ly.signs * if play { 1.12 } else { 1.0 } } else { size };
            let (at, rad, press) = (Rect::new(x - hw, cy - hh, 2.0 * hw, 2.0 * hh), if pill || look.glass { hh } else { 4.0 }, (w.id, Pressed::Part(part)));
            let draw = || {
                r::fill_round(dc, rf(at), rad, back)?;
                self.icon_sized(dc, icon, size, x, cy, alpha(color, color.a * self.sign_alpha(press.0, press.1)))
            };
            // (Only a sign with something behind it gives way.)
            if tiles || primary { self.flexed(dc, press, at, rad, draw)? } else { draw()? }
        }
        Ok(())
    }
}

impl MediaState {
    /// A cover shows, or the last one is still going.
    pub(super) fn covered(&self) -> bool {
        self.now.is_some() && (self.art.is_some() || self.previous_art.is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(pos: i64, at: i64) -> Playing {
        Playing { playing: true, pos, at, end: 202_333, ..Default::default() }
    }

    #[test]
    fn skipping_after_seeking_discards_the_old_offset_even_with_fresh_timestamps() {
        let mut clock = Clock::default();
        let mut old = sample(154_421, 1_000);
        old.end = 244_200;
        clock.sync(&mut old, 1_100);
        assert_eq!(old.position(1_100), 154_521);

        clock.track_changed = true;
        let mut next = sample(154_421, 2_000);
        next.end = 258_506;
        next.playing = false;
        clock.sync(&mut next, 2_100);
        assert_eq!(next.position(2_100), 0);
        for at in [2_300, 3_000, 4_000] {
            let mut update = sample(154_421, at);
            update.end = 258_507;
            update.playing = at >= 3_000;
            clock.sync(&mut update, at);
            assert_eq!(update.position(at), (at - 3_000).max(0));
        }

        // A real seek in the new song must still win, including a seek back
        // to the same offset after a different position has been reported.
        let mut seek = sample(35_000, 5_000);
        clock.sync(&mut seek, 5_100);
        assert_eq!(seek.position(5_100), 35_100);
        let mut again = sample(154_421, 6_000);
        clock.sync(&mut again, 6_100);
        assert_eq!(again.position(6_100), 154_521);
    }

    /// What the watcher does with each look: (title, artist, position, its time stamp, the clock).
    fn played(looks: &[(&str, &str, i64, i64, i64)]) -> Vec<i64> {
        let (mut clock, mut song) = (Clock::default(), Song::default());
        looks
            .iter()
            .map(|&(title, artist, pos, at, now)| {
                clock.track_changed |= song.says(title, artist, now);
                let mut n = Playing { playing: true, pos, at, end: 200_000, ..Default::default() };
                clock.sync(&mut n, now);
                n.position(now)
            })
            .collect()
    }

    #[test]
    fn details_that_come_later_do_not_restart_the_song() {
        // Deskboxes starts in the middle of a song. Its artist comes a second after its title.
        assert_eq!(played(&[("Song", "", 90_000, 1_000, 11_000), ("Song", "Artist", 90_000, 1_000, 12_000)]), [100_000, 101_000]);
        // Its title comes late: the first look finds nothing said yet.
        assert_eq!(played(&[("", "", 90_000, 1_000, 11_000), ("Song", "Artist", 90_000, 1_000, 12_000)]), [100_000, 101_000]);
        // Another song that starts with the last one's offset still starts anew, once: its own
        // artist half a second later does not start it again.
        assert_eq!(played(&[("Song", "Artist", 90_000, 1_000, 11_000), ("Next", "Artist", 90_000, 1_000, 15_000), ("Next", "Other", 90_000, 1_000, 15_500)]), [100_000, 0, 500]);
        // The same title by somebody else, later on, is another song.
        assert_eq!(played(&[("Song", "One", 90_000, 1_000, 11_000), ("Song", "Two", 90_000, 1_000, 15_000)]), [100_000, 0]);
        // Nothing said between two songs.
        assert_eq!(played(&[("Song", "One", 90_000, 1_000, 11_000), ("", "", 90_000, 1_000, 12_000), ("Next", "One", 90_000, 1_000, 13_000)]), [100_000, 101_000, 0]);
        // Nothing said for a moment.
        assert_eq!(played(&[("Song", "One", 90_000, 1_000, 11_000), ("", "", 90_000, 1_000, 12_000), ("Song", "One", 90_000, 1_000, 13_000)]), [100_000, 101_000, 102_000]);
    }

    #[test]
    fn skipping_does_not_carry_elapsed_time_across_songs() {
        let mut clock = Clock::default();
        let mut first = sample(0, 1_000);
        clock.track_changed = true;
        clock.sync(&mut first, 95_000);
        assert_eq!(first.position(98_000), 97_000); // joining a track in progress
        let mut next = sample(0, 1_000);
        clock.track_changed = true;
        clock.sync(&mut next, 98_000);
        for now in [99_000, 101_000, 108_000, 128_000] {
            let mut reread = sample(0, 1_000);
            clock.sync(&mut reread, now);
            assert_eq!(reread, next);
        }
        assert_eq!(next.position(133_000), 35_000);
        let mut replay = sample(0, 133_000);
        clock.sync(&mut replay, 133_100);
        assert_eq!(replay.position(134_000), 1_000);
    }

    #[test]
    fn stale_timeline_freezes_on_pause_and_excludes_paused_time() {
        let mut clock = Clock::default();
        clock.track_changed = true;
        clock.sync(&mut sample(0, 1_000), 10_000);
        let mut paused = sample(0, 1_000);
        paused.playing = false;
        clock.sync(&mut paused, 21_000);
        assert_eq!(paused.position(115_000), 20_000);
        let mut resumed = sample(0, 1_000);
        clock.sync(&mut resumed, 118_000);
        assert_eq!(resumed.position(133_000), 35_000);
    }

    #[test]
    fn position_changes_with_a_reused_or_missing_timestamp_apply_once() {
        for stamp in [0, 1_000] {
            let mut clock = Clock::default();
            clock.track_changed = true;
            clock.sync(&mut sample(0, stamp), 1_000);
            let mut seek = sample(35_000, stamp);
            clock.sync(&mut seek, 98_000);
            assert_eq!(seek.position(98_000), 35_000);
            let mut reread = sample(35_000, stamp);
            clock.sync(&mut reread, 108_000);
            assert_eq!(reread.position(108_000), 45_000);
        }
    }

    #[test]
    fn a_skip_does_not_show_as_a_stop() {
        let t = Instant::now();
        let ms = |n| t + Duration::from_millis(n);
        let mut rest = None;
        // Skipped: it stands still for a fifth of a second.
        assert!(brief(&mut rest, false, true, true, t) && brief(&mut rest, false, true, false, ms(200)));
        assert!(!brief(&mut rest, true, true, false, ms(210)) && rest.is_none());
        // Stopped for good: shown a moment later, and then stays so.
        assert!(brief(&mut rest, false, true, false, t) && !brief(&mut rest, false, true, false, ms(400)));
        assert!(!brief(&mut rest, false, false, false, ms(401)) && rest.is_none());
        // It was not playing, or was stopped here.
        assert!(!brief(&mut rest, false, false, true, t));
    }

    #[test]
    fn changing_songs_is_not_a_pause() {
        assert!(is_playing(4, false));
        assert!(is_playing(2, true));
        assert!(!is_playing(2, false));
        assert!(!is_playing(5, true));
    }

    #[test]
    fn covers_are_told_apart_by_their_bytes() {
        assert_eq!(art_hash(None), 0);
        assert_ne!(art_hash(Some(&[])), 0);
        assert_ne!(art_hash(Some(&[1, 2, 3])), art_hash(Some(&[1, 2, 4])));
        assert_eq!(art_hash(Some(&[1, 2, 3])), art_hash(Some(&[1, 2, 3])));
    }

    #[test]
    fn scrubbing_past_either_end_stops_at_the_track_bounds() {
        let n = Playing { end: 100_000, ..Default::default() };
        let bar = Rect::new(40.0, 100.0, 80.0, 4.0);
        assert_eq!(timeline_pos(&n, bar, 10.0), 0);
        assert_eq!(timeline_pos(&n, bar, 80.0), 50_000);
        assert_eq!(timeline_pos(&n, bar, 150.0), n.end);
    }

    #[test]
    fn hovering_keeps_the_seek_position_and_center_still() {
        let n = Playing { end: 100_000, ..Default::default() };
        let bar = Rect::new(40.0, 100.0, 80.0, 4.0);
        for hot in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let track = hovered_track(bar, hot);
            assert_eq!(track.y + track.h / 2.0, 102.0);
            assert_eq!(track.h, 4.0 + 2.0 * hot);
            for x in [40.0, 60.0, 120.0] {
                assert_eq!(timeline_pos(&n, track, x), timeline_pos(&n, bar, x));
            }
        }
    }

    #[test]
    fn a_number_is_no_apps_name() {
        assert_eq!(name_from_id("308046B0AF4A39CB"), "");
        assert_eq!((name_from_id("Spotify.exe"), name_from_id("Chrome"), name_from_id(r"C:\Apps\vlc.exe")), ("Spotify".into(), "Chrome".into(), "Vlc".into()));
    }

    /// What this PC calls the apps: `cargo test -p deskboxes -- --ignored apps_as_the_start_menu --nocapture`.
    #[test]
    #[ignore]
    fn apps_as_the_start_menu_calls_them() {
        // (As on the watching thread.)
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
        for id in ["308046B0AF4A39CB", "Chrome", "MSEdge", "Spotify.exe", "Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic", "no.such.app"] {
            println!("{id}: {:?}", app_name(id));
        }
    }

    #[test]
    fn seeking_does_not_overlap_the_largest_playback_buttons() {
        let n = Playing { end: 9_000_000, artist: "Artist".into(), ..Default::default() };
        for size in ["s", "m", "l"] {
            for (art, words, theme) in [("0", false), ("1", false), ("0", true), ("1", true)].into_iter().flat_map(|(a, w)| ["windows", "glass"].map(|t| (a, w, t))) {
                if words && size != "l" {
                    continue;
                }
                let w = Widget {
                    kind: "media".into(),
                    size: size.into(),
                    opts: [("art".into(), art.into()), ("buttonscale".into(), "120".into()), ("timestamps".into(), "1".into()), ("theme".into(), theme.into())].into(),
                    ..Default::default()
                };
                let (width, height) = super::super::dims(&w);
                let ly = lay(&w, Rect::new(0.0, 0.0, width, height), &n, words);
                let (_, button_y, radius, _) = ly.ctl;
                let bar = ly.bar.unwrap();
                assert!(bar.w > 0.0 && bar.inflate(5.0).bottom() <= button_y - (radius + 2.0).max(17.0));
            }
        }
    }
}

#[cfg(all(debug_assertions, feature = "settings-art"))]
include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/art/samples/media.rs"));
