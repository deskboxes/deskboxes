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
//! a play or pause asked for here is shown as asked until the app says so (at most 2 seconds),
//! never what the app still said just before.

use super::data::Got;
pub mod lyrics;
#[cfg(debug_assertions)]
mod sample;
mod style;
mod sung;
pub(super) use style::{art_backdrop, button_scale, num_blur, strength, BLUR, BUTTON_SCALE, STRENGTH};

use super::gfx::{self, alpha, rf, round_clipped, Face};
use super::{on, size_of, Look, Part};
use crate::app::{ease_out, App};
use deskboxes_core::snapshot::IconImage;
use deskboxes_core::{Rect, Widget};
use deskboxes_render::{self as r, Color, Dc};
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
    /// Where it was (ms) at `at` (ms since 1970), and how long it is (0: not known).
    pub pos: i64,
    pub at: i64,
    pub end: i64,
    start: i64,
}

#[derive(Default)]
pub struct MediaState {
    pub now: Option<Playing>,
    pending_seek: Option<PendingSeek>,
    previous_track: Option<Playing>,
    art: Option<style::Artwork>,
    previous_art: Option<style::Artwork>,
    pub lyrics: lyrics::Lyrics,
}

/// The drag has ended, but Windows may still report the position from before it.
#[derive(Clone, Copy)]
struct PendingSeek {
    pos: i64,
    at: Instant,
}

impl PendingSeek {
    fn position(self, n: &Playing, now: Instant) -> i64 {
        let elapsed = if n.playing { now.saturating_duration_since(self.at).as_millis() as i64 } else { 0 };
        self.pos.saturating_add(elapsed).clamp(0, n.end)
    }

    fn waiting(self, n: &Playing, now: Instant, wall_ms: i64) -> bool {
        if !n.can_seek || n.end <= 0 || now >= self.at + HOLD {
            return false;
        }
        // Some players publish whole seconds, others the exact requested position.
        let target = self.position(n, now);
        n.position(wall_ms).abs_diff(target) > 750
    }
}

impl Playing {
    /// Whether it plays, as shown.
    pub fn shows_playing(&self) -> bool {
        self.playing || self.brief
    }

    fn position(&self, wall_ms: i64) -> i64 {
        let elapsed = if self.playing { wall_ms.saturating_sub(self.at).max(0) } else { 0 };
        self.pos.saturating_add(elapsed).clamp(0, self.end.max(0))
    }
}

/// Windows can keep returning the same (position, timestamp) across a skip or
/// a pause. Keep that raw sample separate from our running clock, so cover
/// updates and periodic reads cannot undo a restart or add back paused time.
#[derive(Default)]
struct Timeline {
    sample: Option<(i64, i64)>,
    carried_position: bool,
    track_changed: bool,
    pos: i64,
    at: i64,
    playing: bool,
}

impl Timeline {
    fn sync(&mut self, n: &mut Playing, now: i64) {
        let sample = (n.pos, n.at);
        let same_position = self.sample.is_some_and(|(pos, _)| pos == n.pos);
        if !same_position {
            self.carried_position = false;
        }
        let new_song = std::mem::take(&mut self.track_changed);
        if new_song && same_position && (n.pos != 0 || self.sample == Some(sample)) {
            // Some players publish the last seek offset again under the new
            // title, even with fresh timestamps on both pause and play. Ignore
            // that exact offset until the player reports a different position.
            self.carried_position = n.pos != 0;
            self.pos = 0;
            self.at = now;
        } else if !self.carried_position && self.sample != Some(sample) {
            // A changed position with the old stamp is a seek without its time.
            self.pos = n.pos;
            self.at = if n.at <= 0 || n.at > now || self.sample.is_some_and(|(_, at)| at == n.at) {
                now
            } else {
                n.at
            };
        } else if n.playing != self.playing {
            if self.playing {
                self.pos = self.pos.saturating_add(now.saturating_sub(self.at).max(0));
            }
            self.at = now;
        }
        self.sample = Some(sample);
        self.playing = n.playing;
        n.pos = self.pos;
        n.at = self.at;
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
    Toggle,
    Prev,
    Next,
    Seek(i64),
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
/// How long a play or pause asked for is shown before the app has said so.
const HOLD: Duration = Duration::from_secs(2);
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
                    match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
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
                            w.command(c);
                            props |= matches!(c, Cmd::Prev | Cmd::Next);
                            until = until.min(Instant::now() + AFTER_CMD).min(w.due());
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
    timeline: Timeline,
    song: Song,
    text: (String, String),
    art_key: String,
    /// The cover shown, by its bytes (0: none; None: not known).
    art_hash: Option<u64>,
    /// When the cover is read again.
    art_again: Vec<Instant>,
    /// A play or pause asked for here, shown until the app says so or until then.
    asked: Option<(bool, Instant)>,
    /// An early timeline event can still contain the old position. Check once more before the hold ends.
    seek_check: Option<Instant>,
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

/// What is shown while a play or pause asked for here (`asked`) is not done yet: as asked, where
/// it is now (`now`: ms since 1970), until the app says so or the time is up. Returns `true` when
/// the hold expired without the app adopting `want`.
fn hold(np: &mut Playing, asked: &mut Option<(bool, Instant)>, now: i64, t: Instant) -> bool {
    let Some((want, until)) = *asked else { return false };
    if np.playing == want {
        *asked = None;
        return false;
    }
    if t >= until {
        *asked = None;
        return true;
    }
    if np.playing {
        np.pos = np.position(now);
    }
    np.playing = want;
    np.at = now;
    false
}

impl Watcher {
    fn command(&mut self, c: Cmd) {
        let Some(s) = self.session.as_ref() else {
            if let Cmd::Toggle = c {
                self.asked = None;
                self.last = None;
            }
            return;
        };
        if let Cmd::Toggle = c {
            let was = self.asked.map(|a| a.0).or(self.last.as_ref().map(Playing::shows_playing)).unwrap_or(false);
            self.asked = Some((!was, Instant::now() + HOLD));
        }
        if matches!(c, Cmd::Seek(_)) {
            self.seek_check = Some(Instant::now() + HOLD - Duration::from_millis(300));
        }
        let r = match c {
            Cmd::Toggle => s.TryTogglePlayPauseAsync().and_then(|a| a.join()),
            Cmd::Prev => s.TrySkipPreviousAsync().and_then(|a| a.join()),
            Cmd::Next => s.TrySkipNextAsync().and_then(|a| a.join()),
            Cmd::Seek(ticks) => s.TryChangePlaybackPositionAsync(ticks).and_then(|a| a.join()),
            Cmd::Look { .. } | Cmd::ReloadArt | Cmd::Stop => return,
        };
        match r {
            Ok(true) => {
                // A deliberate seek can legitimately return to the discarded offset.
                if let Cmd::Seek(ticks) = c {
                    let start = self.last.as_ref().map_or(0, |n| n.start);
                    if self.timeline.sample.is_some_and(|(pos, _)| pos.saturating_add(start) == ticks / 10_000) {
                        self.timeline.carried_position = false;
                    }
                }
            }
            // (Not done: clear `last` so `look()` reposts the real state to undo the optimistic click.)
            Ok(false) | Err(_) => {
                if let Err(e) = r {
                    log::warn!("now playing: command failed: {e}");
                }
                if let Cmd::Toggle = c {
                    self.asked = None;
                    self.last = None;
                }
            }
        }
    }

    /// When it should look again by itself: a cover to read again, or a play or pause asked for
    /// that the app has not done in time.
    fn due(&self) -> Instant {
        let far = Instant::now() + LOOK_EVERY;
        let cover = self.art_again.first().copied().unwrap_or(far);
        let asked = self.asked.map(|a| a.1 + Duration::from_millis(5)).unwrap_or(far);
        let rest = self.rest.map(|t| t + Duration::from_millis(5)).unwrap_or(far);
        cover.min(asked).min(rest).min(self.seek_check.unwrap_or(far))
    }

    /// `props`: the app said the title and cover may have changed.
    fn look(&mut self, mut props: bool) {
        let t = Instant::now();
        if self.seek_check.is_some_and(|deadline| t >= deadline) {
            self.seek_check = None;
        }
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
            self.timeline = Timeline::default();
            self.asked = None;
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
                self.timeline = Timeline::default();
            }
            self.sid = sid.clone();
            self.session = Some(s.clone());
            self.asked = None;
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
                    self.timeline.track_changed = true;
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
            track_key: format!("{sid}|{}|{}", self.text.0, self.text.1), ..Default::default()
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
            let was = &self.timeline;
            let here = was.pos.saturating_add(if was.playing { now.saturating_sub(was.at).max(0) } else { 0 });
            far = was.sample.is_some_and(|s| s != (np.pos, np.at)) && np.pos.abs_diff(here) > 1_500;
            self.timeline.sync(&mut np, now);
        }
        let asked = self.asked.is_some();
        let expired = hold(&mut np, &mut self.asked, now, t);
        // (A stop asked for here shows at once.)
        let was = !asked && self.last.as_ref().is_some_and(Playing::shows_playing);
        np.brief = brief(&mut self.rest, np.playing, was, far, t);
        if expired || Some(&np) != self.last.as_ref() || art.is_some() {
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
}

/// The large one with the song's words: the cover small beside the title, the words in the
/// middle, the bar and the buttons under them.
fn lay_words(w: &Widget, rc: Rect, n: &Playing) -> Lay {
    const P: f32 = 14.0;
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
    let (app_h, title_h, artist_h) = (if app { 17.0 } else { 0.0 }, 24.0, if artist { 19.0 } else { 0.0 });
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
        artist_y: artist.then_some(title_y + 19.0),
        bar,
        times,
        ctl: (rc.w / 2.0, cy, radius * f32::from(button_scale(w)) / 100.0, 52.0),
        words: Some(Rect::new(P, head + 10.0, rc.w - 2.0 * P, end - head - 10.0)),
    }
}

pub(super) fn show_times(w: &Widget) -> bool {
    on(w, "timestamps", size_of(w) != "s")
}

fn lay(w: &Widget, rc: Rect, n: &Playing) -> Lay {
    let art = on(w, "art", true);
    let artist = on(w, "artist", true) && !n.artist.is_empty();
    let app = on(w, "appname", true) && !n.app.is_empty();
    let progress = on(w, "progress", true) && n.end > 0;
    let times = progress && show_times(w);
    let (p, s) = (14.0, size_of(w));
    if lyrics::wanted(w) {
        return lay_words(w, rc, n);
    }
    let scale = f32::from(button_scale(w)) / 100.0;
    let (cover, x, mut cy, radius, gap) = match s {
        "s" => (Rect::new(if app { p } else { (rc.w - 42.0) / 2.0 }, p, 42.0, 42.0), p, 137.0, 15.0, 38.0),
        "m" => (Rect::new(p, p, 136.0, rc.h - 2.0 * p), if art { 136.0 + 2.0 * p } else { p }, 132.0, 17.0, 43.0),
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
    let inset = if s == "s" && times { if n.end >= 3_600_000 { 43.0 } else { 31.0 } } else { 0.0 };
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

fn draw_icon(dc: &Dc, factory: &windows::Win32::Graphics::Direct2D::ID2D1Factory1, part: Part, playing: bool, at: (f32, f32), s: f32, scale: f32, color: Color) -> r::R<()> {
    let (x, y) = at;
    let pill = |left, right, top, bottom| {
        r::fill_round(dc, r::rect(x + left * s, y + top * s, (right - left) * s, (bottom - top) * s), s * 0.09, color)
    };
    let triangle = |a: f32, b: f32| {
        let path = gfx::polyline(factory, &[(x + a * s, y - 0.54 * s), (x + b * s, y), (x + a * s, y + 0.54 * s)], true)?;
        gfx::fill_c(dc, &path, color)
    };
    match part {
        Part::Play if playing => {
            let snap = |d: f32| (d * scale).round() / scale;
            let width = snap(s * 0.35).max(1.0 / scale);
            let gap = snap(s * 0.30).max(1.0 / scale);
            let height = snap(s * 1.14);
            let left = snap(x - width - gap / 2.0);
            let top = snap(y - height / 2.0);
            r::fill_rect(dc, r::rect(left, top, width, height), color)?;
            r::fill_rect(dc, r::rect(left + width + gap, top, width, height), color)
        }
        Part::Play => triangle(-0.37, 0.67),
        Part::Prev => {
            pill(-0.66, -0.46, -0.56, 0.56)?;
            triangle(0.52, -0.48)
        }
        Part::Next => {
            pill(0.46, 0.66, -0.56, 0.56)?;
            triangle(-0.52, 0.48)
        }
        _ => Ok(()),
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
    pub(super) fn media_parts(&self, w: &Widget, rc: Rect) -> Vec<(Rect, Part)> {
        let Some(n) = self.wid.media.now.as_ref() else { return vec![] };
        let ly = lay(w, rc, n);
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
        let Some(bar) = lay(w, at, n).bar else { return };
        let pos = timeline_pos(n, bar, x);
        self.media_seek_to(pos);
    }

    fn media_seek_to(&mut self, pos: i64) {
        let Some(n) = self.wid.media.now.as_ref().filter(|n| n.can_seek) else { return };
        let ms = n.start.saturating_add(pos);
        self.wid.media.pending_seek = Some(PendingSeek { pos, at: Instant::now() });
        send(Cmd::Seek(ms.saturating_mul(10_000)));
        self.wid.gen += 1;
        self.widget_tick();
    }

    /// Keep a deadline even while paused, in case the player rejects the seek silently.
    pub(super) fn media_seek_deadline(&mut self, now: Instant) -> Option<Instant> {
        let until = self.wid.media.pending_seek?.at + HOLD;
        if now < until {
            return Some(until);
        }
        self.wid.media.pending_seek = None;
        self.widget_redraw();
        None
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
        let Some(n) = self.wid.media.now.as_mut() else { return };
        match part {
            Part::Prev if n.can_prev => send(Cmd::Prev),
            Part::Next if n.can_next => send(Cmd::Next),
            Part::Play if n.can_toggle => {
                // (Shown at once, where it is now; the app does it a moment later.)
                let want = !n.shows_playing();
                n.brief = false;
                let _ = hold(n, &mut Some((want, Instant::now() + HOLD)), unix_ms(), Instant::now());
                send(Cmd::Toggle);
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
        if let Some(seek) = self.wid.media.pending_seek {
            if song_changed || !now.as_ref().is_some_and(|n| seek.waiting(n, Instant::now(), unix_ms())) {
                self.wid.media.pending_seek = None;
            }
        }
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
                        app.reply_animation(w.id, TRACK_CHANGE, 0.30);
                    }
                    if art_motion {
                        app.reply_animation(w.id, ART_CHANGE, 0.48);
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

    fn media_transition(&self, w: &Widget, what: &'static str) -> f32 {
        if self.moves(w) { ease_out(self.anim_t(w.id, what)) } else { 1.0 }
    }

    pub(super) fn paint_media(&self, dc: &Dc, w: &Widget, rc: Rect, look: &Look) -> r::R<()> {
        let l = self.lang;
        let Some(n) = self.wid.media.now.as_ref() else {
            self.widget_mark(dc, "\u{E8D6}", rc.w / 2.0, rc.h / 2.0 - 20.0, look)?;
            self.text(dc, deskboxes_i18n::t(l, deskboxes_i18n::S::WNothingPlaying), Face::Text, if size_of(w) == "s" { 12.0 } else { 14.0 }, 600, rc.w / 2.0, rc.h / 2.0 + 25.0, 0.5, rc.w - 24.0, look.fg)?;
            if size_of(w) != "s" {
                self.text(dc, deskboxes_i18n::t(l, deskboxes_i18n::S::WPlayMusicOrAVideo), Face::Text, 12.0, 400, rc.w / 2.0, rc.h / 2.0 + 44.0, 0.5, rc.w - 24.0, look.fg2)?;
            }
            return Ok(());
        };
        let ly = lay(w, rc, n);
        if let Some(at) = ly.words {
            self.paint_lyrics(dc, w, at, look)?;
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
                    self.glyph(dc, "\u{E8D6}", (a.h * 0.43).min(38.0), a.x + a.w / 2.0, a.y + a.h / 2.0, alpha(look.fg3, opacity))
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
        if let Some((x, y, width)) = ly.app {
            self.text(dc, &n.app, Face::Small, 11.5, 600, x, y, 0.0, width, look.fg2)?;
        }
        let t = self.media_transition(w, TRACK_CHANGE);
        if let Some(previous) = self.wid.media.previous_track.as_ref().filter(|_| t < 0.55) {
            self.paint_media_text(dc, w, &lay(w, rc, previous), previous, (1.0 - t / 0.55).max(0.0), -5.0 * t, look)?;
        }
        self.paint_media_text(dc, w, &ly, n, ((t - 0.30) / 0.70).clamp(0.0, 1.0), 5.0 * (1.0 - t), look)?;
        let small = size_of(w) == "s";
        if let Some(bar) = ly.bar {
            let scrub_x = self.media_scrub_x(w.id);
            let pos = scrub_x.map_or_else(
                || self.wid.media.pending_seek.map_or_else(|| n.position(unix_ms()), |seek| seek.position(n, Instant::now())),
                |x| timeline_pos(n, bar, x),
            );
            let hot = if n.can_seek { self.widget_hot(w.id, Part::Timeline) } else { 0.0 };
            let track = hovered_track(bar, hot);
            let radius = track.h * 0.5;
            let filled = bar.w * (pos as f32 / n.end as f32).clamp(0.0, 1.0);
            r::fill_round(dc, rf(track), radius, alpha(look.fg, 0.18 + 0.09 * hot))?;
            if filled > 0.0 {
                r::fill_round(dc, r::rect(track.x, track.y, filled, track.h), radius.min(filled / 2.0), look.accent)?;
            }
            if hot > 0.0 {
                let x = bar.x + filled.clamp(3.0, bar.w - 3.0);
                let mid = track.y + radius;
                let knob = 2.0 + 2.5 * hot;
                dc.fill(r::Shape::Circle(x, mid, knob + 1.0), alpha(look.on_accent, 0.72 * hot))?;
                dc.fill(r::Shape::Circle(x, mid, knob), alpha(look.accent, hot))?;
            }
            if ly.times {
                let y = if small { bar.bottom() + 1.5 } else { bar.bottom() + 13.0 };
                let width = if small { bar.x - ly.x - 3.0 } else { 65.0 };
                let size = if small { 10.0 } else { 11.0 };
                // (The small one's are beside the bar, the others' under its ends.)
                let (x0, x1) = if small { (ly.x, ly.x + ly.text_w) } else { (bar.x, bar.right()) };
                self.text(dc, &clock(pos), Face::Small, size, 400, x0, y, 0.0, width, look.fg2)?;
                self.text(dc, &clock(n.end), Face::Small, size, 400, x1, y, 1.0, width, look.fg2)?;
            }
        }
        self.paint_media_buttons(dc, w, &ly, n, look)
    }

    fn paint_media_text(&self, dc: &Dc, w: &Widget, ly: &Lay, n: &Playing, opacity: f32, dy: f32, look: &Look) -> r::R<()> {
        let title = if n.title.is_empty() { deskboxes_i18n::t(self.lang, deskboxes_i18n::S::WUntitled) } else { &n.title };
        let size = match size_of(w) { "s" => 14.5, "m" => 17.0, _ if ly.words.is_some() => 18.0, _ => 21.0 };
        self.text(dc, title, Face::Display, size, 650, ly.x, ly.title_y + dy, 0.0, ly.text_w, alpha(look.fg, opacity))?;
        if let Some(y) = ly.artist_y {
            self.text(dc, &n.artist, Face::Text, if size_of(w) == "s" { 12.0 } else { 13.0 }, 400, ly.x, y + dy, 0.0, ly.text_w, alpha(look.fg2, opacity))?;
        }
        Ok(())
    }

    fn paint_media_buttons(&self, dc: &Dc, w: &Widget, ly: &Lay, n: &Playing, look: &Look) -> r::R<()> {
        let (cx, cy, radius, gap) = ly.ctl;
        let style = w.opt("buttonstyle");
        let pill = !matches!(style, "tiles" | "bare");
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
            let primary = play && available && style != "bare";
            let rr = if play { radius + 0.7 * hot } else { radius * (0.83 + 0.06 * hot) };
            let corner = if style == "tiles" { rr * 0.45 } else { rr };
            let hw = if pill && play { (rr + 5.0).min(gap * 0.48) } else { rr };
            let fill = gfx::mix(look.accent, look.fg, 0.18 * hot);
            if primary || style == "tiles" || hot > 0.0 {
                let bg = if primary { fill } else { alpha(look.fg, if style == "tiles" { 0.08 + 0.12 * hot } else { 0.20 * hot }) };
                r::fill_round(dc, r::rect(x - hw, cy - rr, 2.0 * hw, 2.0 * rr), corner, bg)?;
            }
            let color = match (available, play, primary) {
                (true, _, true) => style::on_fill(look.accent),
                (true, true, false) => fill,
                (true, false, false) => look.fg,
                _ => alpha(look.fg, 0.33),
            };
            // Keep the pixel-aligned pause bars steady as the button grows.
            let icon = radius * if play { 0.61 } else { 0.83 * 0.62 };
            draw_icon(dc, &self.gpu.factory, part, n.shows_playing(), (x, cy), icon, self.scale, color)?;
        }
        Ok(())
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
        let mut clock = Timeline::default();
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
        let (mut clock, mut song) = (Timeline::default(), Song::default());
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
        let mut clock = Timeline::default();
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
        let mut clock = Timeline::default();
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
            let mut clock = Timeline::default();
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
    fn a_pause_asked_for_shows_until_the_app_has_done_it() {
        let t = Instant::now();
        let mut asked = Some((false, t + HOLD));
        // The app still says it plays (it was at 10 s at 1,000 ms): shown paused where it is now.
        let mut np = Playing { playing: true, pos: 10_000, at: 1_000, end: 60_000, ..Default::default() };
        hold(&mut np, &mut asked, 1_500, t);
        assert!(!np.playing);
        assert_eq!((np.pos, np.at), (10_500, 1_500));
        assert!(asked.is_some());
        // It has paused: as it says, and nothing held any more.
        let mut np = Playing { playing: false, pos: 10_600, at: 1_600, ..Default::default() };
        hold(&mut np, &mut asked, 1_700, t);
        assert!(!np.playing && asked.is_none());
        assert_eq!(np.pos, 10_600);
    }

    #[test]
    fn an_app_that_does_not_do_it_is_shown_as_it_is_in_the_end() {
        let t = Instant::now();
        let mut asked = Some((true, t + HOLD));
        let mut np = Playing { playing: false, ..Default::default() };
        hold(&mut np, &mut asked, 0, t + HOLD);
        assert!(!np.playing && asked.is_none());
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
    fn seek_ignores_stale_playback_until_acknowledged_or_expired() {
        let at = Instant::now();
        let seek = PendingSeek { pos: 80_000, at };
        let mut n = Playing { playing: true, can_seek: true, pos: 12_000, at: 1000, end: 100_000, ..Default::default() };
        let later = at + Duration::from_millis(300);
        assert!(seek.waiting(&n, later, 1300));
        assert_eq!(seek.position(&n, later), 80_300);
        n.playing = false;
        assert_eq!(seek.position(&n, later), 80_000);
        assert!(!seek.waiting(&n, at + HOLD, 3000));
        n.pos = 80_000;
        assert!(!seek.waiting(&n, later, 1300));
        let next = PendingSeek { pos: 4_000, at: later };
        assert!(next.waiting(&n, later, 1300));
        n.can_seek = false;
        assert!(!next.waiting(&n, later, 1300));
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
    fn seeking_does_not_overlap_the_largest_playback_buttons() {
        let n = Playing { end: 9_000_000, artist: "Artist".into(), ..Default::default() };
        for size in ["s", "m", "l"] {
            for art in ["0", "1"] {
                let w = Widget {
                    kind: "media".into(),
                    size: size.into(),
                    opts: [("art".into(), art.into()), ("buttonscale".into(), "120".into()), ("timestamps".into(), "1".into())].into(),
                    ..Default::default()
                };
                let (width, height) = super::super::dims(&w);
                let ly = lay(&w, Rect::new(0.0, 0.0, width, height), &n);
                let (_, button_y, radius, _) = ly.ctl;
                let bar = ly.bar.unwrap();
                assert!(bar.w > 0.0 && bar.inflate(5.0).bottom() <= button_y - (radius + 2.0).max(17.0));
            }
        }
    }
}
