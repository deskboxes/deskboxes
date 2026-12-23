//! The words of the song that plays, line by line as it goes (a Now playing widget's "Lyrics", off
//! until turned on; the large one only, the others have no room). They come from LRCLIB
//! (lrclib.net), a free library anyone can read, and from NetEase Cloud Music when that has none:
//! asked once per song by its title, artist and length, and kept in memory only. Words timed for
//! another version of the song (a remix, a radio edit) are shown too, but no line is lit: when it
//! is sung is a guess.

use super::super::data::{enc, post_widget, Got};
use super::super::gfx::{alpha, faded, Face};
use super::super::{on, size_of, Look};
use super::{unix_ms, Playing};
use crate::app::App;
use crate::glide::Glide;
use deskboxes_core::{Rect, Widget};
use deskboxes_render as r;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

const HOST: &str = "lrclib.net";
const NETEASE: &str = "music.163.com";
/// How many songs' words are kept (skipping back does not ask again).
const KEPT: usize = 30;
pub(super) const TURN: &str = "lyric";
const TURN_S: f32 = 0.35;

/// When each line begins (ms), in order; "" where nothing is sung for long.
pub type Lines = Arc<Vec<(i64, String)>>;
/// After the network failed: when it is tried again.
const AGAIN: Duration = Duration::from_secs(60);
/// A pause in the words this long (ms) shows as a note, as every player has it; in a shorter one
/// the last line stays lit.
const BREAK: i64 = 4_000;

/// What is known of a song's words.
#[derive(Clone, Debug, PartialEq)]
pub enum Words {
    Lines(Lines),
    /// Another version's, their times stretched to this one's length.
    Loose(Lines),
    None,
    Instrumental,
    /// The library did not answer (then).
    Failed(Instant),
}

#[derive(Default)]
pub struct Lyrics {
    /// By song.
    kept: HashMap<String, Words>,
    asking: Option<String>,
    /// The song that plays, and since when it does here.
    song: Option<(String, Instant)>,
    /// The line shown now (of which song).
    at: (String, Option<usize>),
    /// The line lit and the line in the middle, each on its way to the next (-1: before the first).
    lit: Glide,
    view: Glide,
    /// Since when the wheel has turned them away from the song.
    look: Option<Instant>,
}

/// Further than this many lines away (another part of the song): shown there, not swept to.
const FAR: f32 = 6.0;

/// The words go on to line `to`, in `seconds`.
fn turn(g: &mut Glide, to: f32, seconds: f32) {
    if (g.shown() - to).abs() > FAR {
        *g = Glide::at(to - (to - g.shown()).signum());
    }
    g.go(to, seconds);
}

/// How long the wheel's place in the words is kept.
const LOOK: Duration = Duration::from_secs(6);

pub(super) fn wanted(w: &Widget) -> bool {
    w.kind == "media" && on(w, "lyrics", false) && size_of(w) == "l"
}

/// Which line is sung at `pos` ms (None: before the first).
fn line_at(lines: &[(i64, String)], pos: i64) -> Option<usize> {
    lines.partition_point(|l| l.0 <= pos).checked_sub(1)
}

/// A title as a library knows it: without "(Official Video)" and the like, which video sites add.
fn plain_title(t: &str) -> String {
    const EXTRA: [&str; 9] = ["official", "video", "lyric", "audio", "remaster", "visualizer", "4k", "hd", "teledysk"];
    let mut s = t.to_string();
    for (a, b) in [('(', ')'), ('[', ']')] {
        while let Some((i, j)) = s.rfind(a).and_then(|i| s[i..].find(b).map(|j| (i, i + j))) {
            let inside = s[i..j].to_lowercase();
            if !EXTRA.iter().any(|e| inside.contains(e)) {
                break;
            }
            s.replace_range(i..=j, "");
        }
    }
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.is_empty() { t.to_string() } else { s }
}

/// LRC text ("[00:18.83]words") as lines.
fn read(lrc: &str) -> Vec<(i64, String)> {
    let stamp = |s: &str| -> Option<i64> {
        let (m, rest) = s.split_once(':')?;
        let sec: f64 = rest.replace(':', ".").parse().ok()?;
        let min = m.parse::<u32>().ok()? as i64;
        (0.0..60.0).contains(&sec).then(|| min * 60_000 + (sec * 1000.0).round() as i64)
    };
    let mut out = vec![];
    for line in lrc.lines() {
        // (A refrain can have several times before it.)
        let (mut rest, mut times) = (line.trim(), vec![]);
        while let Some((s, after)) = rest.strip_prefix('[').and_then(|x| x.split_once(']')) {
            match stamp(s) {
                Some(t) => times.push(t),
                None => break,
            }
            rest = after.trim_start();
        }
        out.extend(times.into_iter().map(|t| (t, rest.trim().to_string())));
    }
    out.sort_by_key(|l| l.0);
    // An empty line only says the one before is over. Kept where the next is far off.
    let next: Vec<i64> = out.iter().skip(1).map(|l| l.0).chain([i64::MAX]).collect();
    let mut i = 0;
    out.retain(|l| {
        let long = next[i] != i64::MAX && next[i] - l.0 >= BREAK;
        i += 1;
        !l.1.is_empty() || long
    });
    // (Before the first words too.)
    if out.first().is_some_and(|l| l.0 >= BREAK && !l.1.is_empty()) {
        out.insert(0, (0, String::new()));
    }
    out
}

/// The song as the library may have it, the likeliest first: (title, artist).
fn guesses(title: &str, artist: &str) -> Vec<(String, String)> {
    let title = plain_title(title);
    // (YouTube's channels: "Some One - Topic", "SomeOneVEVO".)
    let artist = artist.trim().trim_end_matches(" - Topic").trim();
    let artist = match artist.strip_suffix("VEVO") {
        Some(a) => {
            let mut before = ' ';
            a.trim().chars().fold(String::new(), |mut s, c| {
                if c.is_uppercase() && before.is_lowercase() {
                    s.push(' ');
                }
                before = c;
                s.push(c);
                s
            })
        }
        None => artist.to_string(),
    };
    let first = artist.split([',', ';']).next().unwrap_or("").trim().to_string();
    let mut v = vec![(title.clone(), artist.clone())];
    if let Some((a, b)) = title.split_once(" - ") {
        // "Song - Remastered 2011", and a video's "Someone - Song".
        v.push((a.trim().into(), first.clone()));
        v.push((b.trim().into(), a.trim().into()));
    } else if first != artist {
        v.push((title, first));
    }
    v.retain(|(t, a)| !t.is_empty() && !a.is_empty());
    v
}

fn fetch(url: &str) -> Result<Value, String> {
    #[cfg(debug_assertions)]
    if let Some(v) = super::sample::answer(url) {
        return Ok(v);
    }
    // (NetEase answers its own pages only.)
    let b = if url.contains(NETEASE) { crate::update::web_get_with(url, &[NETEASE], "Referer: https://music.163.com/\r\n")? } else { crate::update::web_get(url, &[HOST])? };
    serde_json::from_slice(&b).map_err(|e| e.to_string())
}

/// A name with only what tells songs apart: no brackets, no " - Radio Edit", small letters and digits.
fn bare(s: &str) -> String {
    let mut depth = 0;
    let s: String = s
        .split(" - ")
        .next()
        .unwrap_or("")
        .chars()
        .filter(|c| {
            match c {
                '(' | '[' => depth += 1,
                ')' | ']' => depth -= 1,
                _ => return depth <= 0,
            }
            false
        })
        .collect();
    s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

/// Whether what a library found is this song (some version of it), not one with a like name.
fn same_song((title, artist): &(String, String), found_title: &str, found_artist: &str) -> bool {
    let (a, b) = (bare(title), bare(found_title));
    let people = |s: &str| s.split([',', ';', '/', '&']).map(bare).filter(|x| !x.is_empty()).collect::<Vec<_>>();
    let (ours, theirs) = (people(artist), people(found_artist));
    !a.is_empty() && a == b && ours.iter().any(|x| theirs.iter().any(|y| x == y || (x.len() > 3 && y.contains(x.as_str())) || (y.len() > 3 && x.contains(y.as_str()))))
}

/// NetEase puts who wrote and mixed it before the words ("作词 : …").
fn is_credit(line: &str) -> bool {
    line.split_once([':', '：']).is_some_and(|(who, _)| {
        let who = who.trim();
        !who.is_empty() && who.chars().count() <= 12 && who.chars().all(|c| matches!(c, '\u{4E00}'..='\u{9FFF}' | ' ' | '/'))
    })
}

/// Words as (seconds long, lines with times or without).
type Other = (f64, Vec<(i64, String)>);

/// Another version's words for a song of `seconds`: the times stretched to it.
fn stretched((theirs, lines): Other, seconds: i64) -> Words {
    let k = if theirs > 0.0 { seconds as f64 / theirs } else { 1.0 };
    Words::Loose(Arc::new(lines.into_iter().filter(|l| !l.1.is_empty()).map(|(t, l)| ((t as f64 * k) as i64, l)).collect()))
}

/// Words without times, spread over the song.
fn spread(plain: &str, seconds: f64) -> Vec<(i64, String)> {
    let lines: Vec<&str> = plain.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let (from, over) = (seconds * 80.0, seconds * 850.0 / lines.len().max(1) as f64);
    lines.iter().enumerate().map(|(i, l)| ((from + over * i as f64) as i64, l.to_string())).collect()
}

fn ask(title: &str, artist: &str, seconds: i64, get: &mut dyn FnMut(&str) -> Result<Value, String>) -> Result<Words, String> {
    let guesses = guesses(title, artist);
    let Some(first) = guesses.first() else { return Ok(Words::None) };
    let near = |d: f64| (d - seconds as f64).abs() <= 3.0;
    let timed = |v: &Value| v["syncedLyrics"].as_str().map(read).filter(|l| l.len() > 1);
    let mut other: Option<Other> = None;
    let mut failed = None;
    // ---- LRCLIB: this very recording, else any as long (its words come at the same times).
    match get(&format!("https://{HOST}/api/get?track_name={}&artist_name={}&duration={seconds}", enc(&first.0), enc(&first.1))) {
        Ok(v) => {
            if let Some(l) = timed(&v) {
                return Ok(Words::Lines(Arc::new(l)));
            }
            if v["instrumental"].as_bool() == Some(true) {
                return Ok(Words::Instrumental);
            }
        }
        Err(e) if e.contains("404") => {}
        Err(e) => failed = Some(e),
    }
    for g in guesses.iter().filter(|_| failed.is_none()) {
        let found = match get(&format!("https://{HOST}/api/search?track_name={}&artist_name={}", enc(&g.0), enc(&g.1))) {
            Ok(v) => v.as_array().cloned().unwrap_or_default(),
            Err(e) => {
                failed = Some(e);
                break;
            }
        };
        let long = |x: &Value| x["duration"].as_f64().unwrap_or(0.0);
        if let Some(l) = found.iter().filter(|x| near(long(x))).find_map(timed) {
            return Ok(Words::Lines(Arc::new(l)));
        }
        if found.iter().any(|x| near(long(x)) && x["instrumental"].as_bool() == Some(true)) {
            return Ok(Words::Instrumental);
        }
        if other.is_none() {
            // The version nearest in length; one with times before one without.
            let mut same: Vec<&Value> = found.iter().filter(|x| same_song(g, x["trackName"].as_str().unwrap_or(""), x["artistName"].as_str().unwrap_or(""))).collect();
            same.sort_by(|a, b| (long(a) - seconds as f64).abs().total_cmp(&(long(b) - seconds as f64).abs()));
            other = same.iter().filter(|x| long(x) > 0.0).find_map(|x| Some((long(x), timed(x)?))).or_else(|| {
                same.iter().find_map(|x| x["plainLyrics"].as_str().map(|p| spread(p, seconds as f64)).filter(|l| l.len() > 1)).map(|l| (seconds as f64, l))
            });
        }
    }
    // ---- NetEase: the same, by the plainest name.
    let plain = guesses.iter().min_by_key(|g| g.0.chars().count()).filter(|g| bare(&g.0) == bare(&first.0)).unwrap_or(first);
    match netease(plain, seconds, other.is_none(), get) {
        Ok(Some(w @ (Words::Lines(_) | Words::Instrumental))) => return Ok(w),
        Ok(Some(w)) => return Ok(w),
        Ok(None) => {}
        Err(e) => failed = failed.or(Some(e)),
    }
    match (other, failed) {
        (Some(o), _) => Ok(stretched(o, seconds)),
        // (Not "none" when one of them was not reached: it is asked again.)
        (None, Some(e)) => Err(e),
        (None, None) => Ok(Words::None),
    }
}

/// NetEase's words for the song: of a recording as long, else (`any`) of another version.
fn netease(song: &(String, String), seconds: i64, any: bool, get: &mut dyn FnMut(&str) -> Result<Value, String>) -> Result<Option<Words>, String> {
    let (title, artist) = song;
    let v = get(&format!("https://{NETEASE}/api/search/get?s={}&type=1&limit=10", enc(&format!("{artist} {title}"))))?;
    let mut found: Vec<(f64, i64)> = v["result"]["songs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|x| {
            let by = x["artists"].as_array().into_iter().flatten().filter_map(|a| a["name"].as_str()).collect::<Vec<_>>().join("/");
            same_song(song, x["name"].as_str().unwrap_or(""), &by)
        })
        .filter_map(|x| Some((x["duration"].as_f64()? / 1000.0, x["id"].as_i64()?)))
        .collect();
    let off = |d: f64| (d - seconds as f64).abs();
    found.sort_by(|a, b| off(a.0).total_cmp(&off(b.0)));
    // (A few requests at the most.)
    for (long, id) in found.into_iter().filter(|x| any || off(x.0) <= 3.0).take(3) {
        let v = get(&format!("https://{NETEASE}/api/song/lyric?id={id}&lv=1&kv=1&tv=-1"))?;
        let text = v["lrc"]["lyric"].as_str().unwrap_or("");
        if text.contains("纯音乐") && off(long) <= 3.0 {
            return Ok(Some(Words::Instrumental));
        }
        let words: String = text.lines().filter(|l| !is_credit(l.rsplit(']').next().unwrap_or(l))).collect::<Vec<_>>().join("\n");
        let lines = read(&words);
        if lines.len() > 4 {
            return Ok(Some(if off(long) <= 3.0 { Words::Lines(Arc::new(lines)) } else { stretched((long, lines), seconds) }));
        }
    }
    Ok(None)
}

impl App {
    /// How far the song is, ms.
    fn song_pos(&self, n: &Playing) -> i64 {
        self.wid.media.pending_seek.map_or_else(|| n.position(unix_ms()), |s| s.position(n, Instant::now()))
    }

    fn words(&self) -> Option<&Words> {
        self.wid.media.lyrics.kept.get(&self.wid.media.now.as_ref()?.track_key)
    }

    /// Asks for the song's words when a widget shows them, and has those drawn again whose line
    /// changed. Returns when the next one begins.
    pub(in crate::widgets) fn lyrics_tick(&mut self, now: Instant) -> Option<Instant> {
        let mut show = vec![];
        super::super::visit_widget_pages(&self.layout, self.multi_screen(), |w, seen| {
            if seen && wanted(w) {
                show.push((w.id, self.moves(w)));
            }
        });
        if show.is_empty() {
            // (Seen again later, they are at the line sung then at once.)
            self.wid.media.lyrics.at = Default::default();
            return None;
        }
        let n = self.wid.media.now.clone()?;
        let s = &mut self.wid.media.lyrics;
        if s.song.as_ref().is_none_or(|(k, _)| *k != n.track_key) {
            s.song = Some((n.track_key.clone(), now));
            s.look = None;
        }
        // (The network was away: again a minute later.)
        if matches!(s.kept.get(&n.track_key), Some(Words::Failed(t)) if now.duration_since(*t) >= AGAIN) {
            s.kept.remove(&n.track_key);
        }
        if !s.kept.contains_key(&n.track_key) {
            // (One song at a time: skipping through a list asks for where it stops. A new song's
            // length comes a moment after its title.)
            if s.asking.is_none() && n.end > 0 && !n.title.is_empty() {
                s.asking = Some(n.track_key.clone());
                let (key, title, artist, seconds) = (n.track_key.clone(), n.title.clone(), n.artist.clone(), (n.end + 500) / 1000);
                let made = std::thread::Builder::new().name("lyrics-fetch".into()).spawn(move || {
                    let res = ask(&title, &artist, seconds, &mut fetch).unwrap_or_else(|e| {
                        log::warn!("lyrics: {e}");
                        Words::Failed(Instant::now())
                    });
                    match &res {
                        Words::Lines(l) => log::info!("lyrics: {} lines", l.len()),
                        Words::Loose(l) => log::info!("lyrics: {} lines of another version", l.len()),
                        Words::None => log::info!("lyrics: none for this song"),
                        Words::Instrumental => log::info!("lyrics: an instrumental"),
                        Words::Failed(_) => {}
                    }
                    post_widget(Got::Lyrics(key, res));
                });
                if made.is_err() {
                    s.asking = None;
                }
            }
            return None;
        }
        let Some(Words::Lines(lines) | Words::Loose(lines)) = s.kept.get(&n.track_key).cloned() else { return None };
        // (Looked around with the wheel long enough ago: back to where the song is.)
        let back = s.look.map(|t| t + LOOK);
        let moves = show.iter().any(|(_, m)| *m);
        let seconds = if moves { TURN_S } else { 0.0 };
        let mut moved = back.is_some_and(|t| now >= t);
        if moved {
            s.look = None;
            let to = s.lit.to().max(0.0);
            turn(&mut s.view, to, seconds);
        }
        let back = back.filter(|t| now < *t);
        let pos = self.song_pos(&n);
        let at = (n.track_key.clone(), line_at(&lines, pos));
        let s = &mut self.wid.media.lyrics;
        if s.at != at {
            let line = at.1.map_or(-1.0, |i| i as f32);
            if s.at.0 == at.0 {
                turn(&mut s.lit, line, seconds);
                if s.look.is_none() {
                    turn(&mut s.view, line.max(0.0), seconds);
                }
            } else {
                // (Just here: at the line sung now, at once.)
                (s.lit, s.view) = (Glide::at(line), Glide::at(line.max(0.0)));
            }
            s.at = at.clone();
            moved = true;
        }
        if moved {
            for (id, _) in show {
                self.wid.damage.insert(id);
                if moves {
                    self.reply_animation(id, TURN, TURN_S);
                }
            }
        }
        let next = lines.get(at.1.map_or(0, |i| i + 1)).filter(|_| n.playing).map(|l| now + Duration::from_millis((l.0 - pos).clamp(20, 60_000) as u64));
        [next, back].into_iter().flatten().min()
    }

    /// The wheel over the words, a line a notch: they stay there for a moment.
    pub(in crate::widgets) fn lyrics_wheel(&mut self, w: &Widget, notches: f32) -> bool {
        let Some(Words::Lines(lines) | Words::Loose(lines)) = self.words().filter(|_| wanted(w)) else { return false };
        let last = lines.len().saturating_sub(1) as f32;
        let seconds = self.scroll_s();
        let s = &mut self.wid.media.lyrics;
        s.look = Some(Instant::now());
        s.view.go((s.view.to() + notches).clamp(0.0, last), seconds);
        // (Every widget with the words shows the same place in them.)
        let ids: Vec<u32> = self.shown_widgets().filter(|w| wanted(w)).map(|w| w.id).collect();
        for id in ids {
            self.anim_start(id, "scroll", seconds);
        }
        self.widget_changed();
        true
    }

    pub(in crate::widgets) fn lyrics_got(&mut self, key: String, words: Words) {
        let s = &mut self.wid.media.lyrics;
        if s.asking.as_ref() == Some(&key) {
            s.asking = None;
        }
        if s.kept.len() >= KEPT {
            s.kept.clear();
        }
        s.look = None;
        s.kept.insert(key, words);
        self.widget_due_all(true);
    }

    /// The line shown now (part of what a widget without a background shows).
    pub(in crate::widgets) fn lyric_line(&self) -> Option<usize> {
        self.wid.media.lyrics.at.1
    }

    /// The words in `at`: the line sung now bright, those around it quiet, all going up as the
    /// song goes on. Or why there are none.
    pub(super) fn paint_lyrics(&self, dc: &r::Dc, at: Rect, look: &Look) -> r::R<()> {
        let Some(n) = self.wid.media.now.as_ref() else { return Ok(()) };
        let (lines, loose) = match self.words() {
            Some(Words::Lines(l)) => (l, false),
            Some(Words::Loose(l)) => (l, true),
            other => {
                let since = self.wid.media.lyrics.song.as_ref().filter(|s| s.0 == n.track_key).map_or(0.0, |s| s.1.elapsed().as_secs_f32());
                let key = match other {
                    Some(Words::Instrumental) => "wLyricsInstrumental",
                    Some(Words::Failed(_)) => "wLyricsFailed",
                    Some(_) => "wLyricsNone",
                    // (Mostly there in a moment: nothing flashes by before each song's.)
                    None if since < 1.0 => return Ok(()),
                    // An app that does not say how long the song is: which line is sung can't be told.
                    None if n.end <= 0 => "wLyricsNone",
                    None => "wLyricsLooking",
                };
                return self.text(dc, self.widget_label(key), Face::Text, 13.0, 500, at.x + at.w / 2.0, at.y + at.h / 2.0 + 4.5, 0.5, at.w, look.fg2).map(|_| ());
            }
        };
        // Another version's words: said so under them.
        let at = if loose {
            self.text(dc, self.widget_label("wLyricsOther"), Face::Small, 11.0, 400, at.x + at.w / 2.0, at.bottom() - 2.0, 0.5, at.w, look.fg3)?;
            Rect::new(at.x, at.y, at.w, at.h - 17.0)
        } else {
            at
        };
        // A long line goes on under itself, smaller if that is not enough (a wide or tall font):
        // cut short only when nothing else helps.
        let (size, most) = (16.0, 72.0);
        let para = |i: usize| {
            let text = if lines[i].1.is_empty() { "♪" } else { lines[i].1.as_str() };
            [size, size - 1.5, size - 3.0, 11.0]
                .into_iter()
                .filter_map(|s| self.para(text, s, 600, at.w, 0.0, 0))
                .find(|l| r::text_height(l) <= most)
                .or_else(|| self.para(text, 11.0, 600, at.w, most / 2.0, 2))
        };
        let height = |i: usize| para(i).map_or(20.0, |l| r::text_height(&l));
        // The line sung now, a little above the middle.
        let place = |i: usize| at.y + at.h * 0.44 - height(i) / 2.0;
        let s = &self.wid.media.lyrics;
        let (sung, seen) = if s.at.0 == n.track_key {
            (s.lit.shown(), s.view.shown())
        } else {
            // (Not looked at yet by the clock.)
            let i = line_at(lines, self.song_pos(n));
            (i.map_or(-1.0, |i| i as f32), i.unwrap_or(0) as f32)
        };
        let seen = seen.clamp(0.0, (lines.len() - 1) as f32);
        // Between two lines: as much of the way from where this one stands to where the next does.
        let (cur, part) = (seen as usize, seen.fract());
        let here = place(cur);
        let next = if part > 0.0 && cur + 1 < lines.len() { place(cur + 1) - height(cur) - GAP } else { here };
        let mut top = here + (next - here) * part;
        if loose {
            // (With no line to follow, no empty room before the first or after the last.)
            let tall = |v: &mut dyn Iterator<Item = usize>| {
                let mut h = 0.0;
                for i in v {
                    h += height(i) + GAP;
                    if h > at.h {
                        break;
                    }
                }
                h
            };
            top = top.max(at.bottom() - 12.0 - tall(&mut (cur..lines.len()))).min(at.y + 12.0 + tall(&mut (0..cur).rev()));
        }
        let draw = |i: usize, y: f32| -> r::R<()> {
            // (The one before dims as this one lights up. Guessed times light none.)
            let lit = if loose { 0.6 } else { (1.0 - (i as f32 - sung).abs()).max(0.0) };
            para(i).map_or(Ok(()), |l| r::draw_text(dc, &l, at.x, y, alpha(look.fg, 0.45 + 0.55 * lit)))
        };
        faded(dc, at, 22.0, true, true, || {
            let mut y = top;
            for i in cur..lines.len() {
                if y > at.bottom() {
                    break;
                }
                draw(i, y)?;
                y += height(i) + GAP;
            }
            let mut y = top;
            for i in (0..cur).rev() {
                y -= height(i) + GAP;
                if y + height(i) < at.y {
                    break;
                }
                draw(i, y)?;
            }
            Ok(())
        })
    }
}

/// Between two lines.
const GAP: f32 = 9.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_read_in_order_with_their_times() {
        let l = read("[ar:Someone]\n[00:12.50]first\n[01:02.3][00:20.00] again \n[00:15.00]\nno time\n[99:99.00]bad");
        assert_eq!(l, [(0, String::new()), (12_500, "first".to_string()), (15_000, String::new()), (20_000, "again".into()), (62_300, "again".into())]);
        assert!(read("words without times").is_empty());
    }

    #[test]
    fn the_line_sung_now() {
        let l = read("[00:03.00]a\n[00:08.00]\n[00:11.00]b");
        assert_eq!([0, 2_999, 3_000, 9_000, 11_000, 500_000].map(|p| line_at(&l, p)), [None, None, Some(0), Some(0), Some(1), Some(1)]);
        assert_eq!(line_at(&[], 5), None);
    }

    #[test]
    fn another_part_of_the_song_is_not_swept_to() {
        // The next line: on from this one.
        let mut g = Glide::at(4.0);
        turn(&mut g, 5.0, TURN_S);
        assert!(g.shown() < 4.5 && g.moving() && g.to() == 5.0);
        // Forty lines on (or back): the last step only, not line by line through all of them.
        for (from, to, near) in [(4.0, 44.0, 43.0..44.0), (44.0, 4.0, 4.0..5.01)] {
            let mut g = Glide::at(from);
            turn(&mut g, to, TURN_S);
            assert!(near.contains(&g.shown()) && g.to() == to, "{}", g.shown());
        }
    }

    /// What the two libraries may answer, and a song called anything.
    #[test]
    fn fuzz_lyrics_answers() {
        let one = r#"{"title":"Paper Boxes (Official Video)","artist":"SomeOneVEVO","duration":200,"syncedLyrics":"[00:10.00][01:10.5]Morning\n[00:14.00]\n[00:20.00]Coffee","plainLyrics":"Morning\nCoffee"}"#;
        let found = r#"{"list":[{"trackName":"Paper Boxes","artistName":"Some One","duration":230,"syncedLyrics":"[00:10.00]Morning\n[00:14.00]Coffee"}],"instrumental":true}"#;
        let netease = r#"{"title":"Paper Boxes","artist":"Some One","result":{"songs":[{"id":5,"name":"Paper Boxes","duration":201000,"artists":[{"name":"Some One"}]}]},"lrc":{"lyric":"[00:01.00]a\n[00:02.00]b\n[00:03.00]c\n[00:04.00]d\n[00:05.00]e"}}"#;
        deskboxes_fuzz::Fuzz::json("lyrics_answers").seed(one).seed(found).seed(netease).words(&["[4294967295:59.99]", "[00:00.00]", "[", "]", " - Topic", "VEVO", " - ", "(feat. ", "syncedLyrics", "duration", "ß", "İ"]).run(|b| {
            let Ok(v) = serde_json::from_slice::<Value>(b) else { return };
            let text = |k: &str| v[k].as_str().unwrap_or("Paper Boxes").to_string();
            let seconds = v["duration"].as_i64().unwrap_or(200).clamp(1, 100_000);
            let mut asked = 0;
            let mut get = |url: &str| {
                asked += 1;
                Ok(if url.contains("/api/search?") { v["list"].clone() } else { v.clone() })
            };
            let got = ask(&text("title"), &text("artist"), seconds, &mut get);
            assert!(asked <= 12, "{asked} requests");
            if let Ok(Words::Lines(l) | Words::Loose(l)) = got {
                assert!(!l.is_empty() && l.windows(2).all(|p| p[0].0 <= p[1].0), "lines out of order");
                for pos in [i64::MIN, -1, 0, l[0].0, l[l.len() - 1].0, i64::MAX] {
                    assert!(line_at(&l, pos).is_none_or(|i| i < l.len()));
                }
            }
        });
    }

    #[test]
    fn a_pause_shows_only_when_it_is_long() {
        let l = read("[00:01.00]a\n[00:03.00]\n[00:20.00]b\n[00:22.00]\n[00:24.00]c\n[00:30.00]");
        assert_eq!(l.iter().map(|x| x.1.as_str()).collect::<Vec<_>>(), ["a", "", "b", "c"]);
    }

    #[test]
    fn a_song_is_looked_for_as_the_library_may_have_it() {
        let g = |t, a| guesses(t, a).into_iter().map(|(t, a)| format!("{t}|{a}")).collect::<Vec<_>>();
        assert_eq!(g("Song", "Band"), ["Song|Band"]);
        assert_eq!(g("Song - Remastered 2011", "Band"), ["Song - Remastered 2011|Band", "Song|Band", "Remastered 2011|Song"]);
        assert_eq!(g("Band - Song (Official Video)", "BandVEVO"), ["Band - Song|Band", "Band|Band", "Song|Band"]);
        assert_eq!(g("Song", "SomeOneVEVO"), ["Song|Some One"]);
        assert_eq!(g("Song", "ABBAVEVO"), ["Song|ABBA"]);
        assert_eq!(g("Song", "A, B"), ["Song|A, B", "Song|A"]);
        assert_eq!(g("Song", "Band - Topic"), ["Song|Band"]);
        assert!(g("Song", "").is_empty());
    }

    #[test]
    fn answers_are_told_apart() {
        use serde_json::json;
        let no = || Err("HTTP 404".to_string());
        let at = |d: f64, l: &str| json!({ "trackName": "S", "artistName": "B", "duration": d, "syncedLyrics": l });
        let lines = |v: &[(i64, &str)]| Arc::new(v.iter().map(|l| (l.0, l.1.to_string())).collect::<Vec<_>>());
        // Known exactly: one request.
        let mut asked = 0;
        let w = ask("S", "B", 200, &mut |_| { asked += 1; Ok(at(200.0, "[00:01.00]la\n[00:02.00]li")) });
        assert!(matches!(w, Ok(Words::Lines(_))) && asked == 1);
        // Another recording as long, before one of another length.
        let mut get = |u: &str| if u.contains("/api/search?") { Ok(json!([at(260.0, "[00:01.00]no\n[00:02.00]no"), at(200.0, "[00:01.00]la\n[00:02.00]li")])) } else { no() };
        assert_eq!(ask("S", "B", 201, &mut get), Ok(Words::Lines(lines(&[(1_000, "la"), (2_000, "li")]))));
        assert_eq!(ask("S", "B", 200, &mut |_| Ok(json!({ "instrumental": true }))), Ok(Words::Instrumental));
        // Only another version: its words, stretched, and never as if they were timed.
        let mut get = |u: &str| if u.contains("/api/search?") { Ok(json!([at(100.0, "[00:10.00]la\n[00:20.00]li")])) } else { Ok(json!({})) };
        assert_eq!(ask("S - Remix", "B, C", 200, &mut get), Ok(Words::Loose(lines(&[(20_000, "la"), (40_000, "li")]))));
        // Another song of that name is no version of it.
        let mut get = |u: &str| if u.contains("/api/search?") { Ok(json!([{ "trackName": "S", "artistName": "Else", "duration": 100.0, "syncedLyrics": "[00:10.00]x\n[00:20.00]y" }])) } else { Ok(json!({})) };
        assert_eq!(ask("S", "B", 200, &mut get), Ok(Words::None));
        // No answer at all is not "none": it is tried again.
        assert!(ask("S", "B", 200, &mut |_| Err("timeout".into())).is_err());
        assert_eq!(ask("S", "", 200, &mut |_| Err("not asked".into())), Ok(Words::None));
    }

    #[test]
    fn the_second_library_is_asked_when_the_first_has_none_or_is_away() {
        use serde_json::json;
        let song = json!({ "result": { "songs": [
            { "id": 1, "name": "S (Live)", "duration": 260_000, "artists": [{ "name": "B" }] },
            { "id": 2, "name": "S", "duration": 201_000, "artists": [{ "name": "A" }, { "name": "B" }] },
            { "id": 3, "name": "Other", "duration": 200_000, "artists": [{ "name": "B" }] },
        ] } });
        let text = "{\"t\":0}\n[00:00.00]作词 : 某人\n[00:01.00]one\n[00:02.00]two\n[00:03.00]three\n[00:04.00]four\n[00:05.00]five";
        for away in [false, true] {
            let w = ask("S", "B", 200, &mut |u| match u {
                u if u.contains("lrclib") => if away { Err("timeout".into()) } else if u.contains("/get") { Err("HTTP 404".into()) } else { Ok(json!([])) },
                u if u.contains("search") => Ok(song.clone()),
                u => { assert!(u.contains("id=2")); Ok(json!({ "lrc": { "lyric": text } })) }
            });
            let Ok(Words::Lines(l)) = w else { panic!("{w:?}") };
            assert_eq!((l.len(), l[0].1.as_str()), (5, "one"));
        }
        assert!(is_credit("作曲 : X") && is_credit(" 编曲：X") && !is_credit("Listen: this") && !is_credit("no colon"));
    }

    #[test]
    fn words_without_times_are_spread_over_the_song() {
        let l = spread("a\n\nb\nc\nd", 100.0);
        assert_eq!(l.iter().map(|x| x.1.as_str()).collect::<String>(), "abcd");
        assert!(l[0].0 >= 5_000 && l[3].0 < 95_000 && l.windows(2).all(|w| w[0].0 < w[1].0));
    }

    /// Against the libraries themselves (says only how many lines):
    /// `cargo test -p deskboxes -- --ignored real_songs --nocapture`.
    #[test]
    #[ignore]
    fn real_songs_are_found() {
        let mut all = vec![];
        for (t, a, s) in [
            ("Angels (Love Is The Answer) - RLS Radio Mix", "Morandi, Rls", 211),
            ("Angels (Love Is The Answer)", "Morandi", 225),
            ("Never Gonna Give You Up (Official Video)", "RickAstleyVEVO", 213),
            ("Bohemian Rhapsody - Remastered 2011", "Queen", 354),
            ("What Is Love - 7\" Mix", "Haddaway", 270),
            ("Club Bizarre", "U96", 297),
            ("Prayer in C - Robin Schulz Radio Edit", "Lilly Wood and The Prick, Robin Schulz", 189),
            ("Parostatek", "Krzysztof Krawczyk", 251),
            ("Małomiasteczkowy", "Dawid Podsiadło", 203),
            ("Children", "Robert Miles", 241),
            ("No such song at all 4711", "Nobody 4711", 200),
        ] {
            let mut n = 0;
            let w = ask(t, a, s, &mut |u| { n += 1; fetch(u) });
            let said = match &w { Ok(Words::Lines(l)) => format!("{} lines, timed", l.len()), Ok(Words::Loose(l)) => format!("{} lines of another version", l.len()), other => format!("{other:?}") };
            println!("{t} | {a}: {said} in {n} requests");
            all.push(w);
        }
        // The remix has the original's words; the original its own; no song nothing.
        assert!(matches!(all[0], Ok(Words::Loose(_))) && matches!(all[1], Ok(Words::Lines(_))));
        assert_eq!(all.last(), Some(&Ok(Words::None)));
    }

    #[test]
    fn titles_lose_only_what_video_sites_add() {
        for (t, want) in [
            ("Song (Official Video)", "Song"), ("Song [Official Audio] (4K)", "Song"), ("Song (Live)", "Song (Live)"),
            ("Song (feat. X) (Lyric Video)", "Song (feat. X)"), ("(Official)", "(Official)"), ("Plain", "Plain"), ("Odd (", "Odd ("),
        ] {
            assert_eq!(plain_title(t), want);
        }
    }
}
