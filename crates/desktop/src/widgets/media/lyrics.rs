//! The words of the song that plays, line by line as it goes (a Now playing widget's "Lyrics", off
//! until turned on). They come from LRCLIB (lrclib.net), a free library anyone can read, asked
//! once per song by its title, artist and length, and are kept in memory only.

use super::super::data::{enc, post_widget, Got};
use super::super::gfx::{alpha, faded, Face};
use super::super::{on, size_of, Look};
use super::{unix_ms, Playing};
use crate::app::{ease_out, App};
use deskboxes_core::{Rect, Widget};
use deskboxes_render as r;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

const HOST: &str = "lrclib.net";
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
}

pub(super) fn wanted(w: &Widget) -> bool {
    w.kind == "media" && on(w, "lyrics", false) && size_of(w) != "s"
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
        (sec.is_finite() && (0.0..60.0).contains(&sec)).then_some(m.parse::<u32>().ok()? as i64 * 60_000 + (sec * 1000.0).round() as i64)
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
    if let Some(v) = super::sample::answer() {
        return Ok(v);
    }
    let b = crate::update::web_get(url, &[HOST])?;
    serde_json::from_slice(&b).map_err(|e| e.to_string())
}

fn ask(title: &str, artist: &str, seconds: i64, get: &mut dyn FnMut(&str) -> Result<Value, String>) -> Result<Words, String> {
    let words = |v: &Value| {
        if let Some(l) = v["syncedLyrics"].as_str().map(read).filter(|l| !l.is_empty()) {
            return Some(Words::Lines(Arc::new(l)));
        }
        (v["instrumental"].as_bool() == Some(true)).then_some(Words::Instrumental)
    };
    let guesses = guesses(title, artist);
    if let Some((t, a)) = guesses.first() {
        match get(&format!("https://{HOST}/api/get?track_name={}&artist_name={}&duration={seconds}", enc(t), enc(a))) {
            Ok(v) => {
                if let Some(w) = words(&v) {
                    return Ok(w);
                }
            }
            Err(e) if e.contains("404") => {}
            Err(e) => return Err(e),
        }
    }
    for (t, a) in &guesses {
        // Any recording of about the same length (its words come at the same times).
        let v = get(&format!("https://{HOST}/api/search?track_name={}&artist_name={}", enc(t), enc(a)))?;
        let near = |x: &&Value| x["duration"].as_f64().is_some_and(|d| (d - seconds as f64).abs() <= 3.0);
        let found: Vec<Words> = v.as_array().into_iter().flatten().filter(near).filter_map(words).collect();
        if let Some(w) = found.iter().find(|w| matches!(w, Words::Lines(_))).or(found.first()) {
            return Ok(w.clone());
        }
    }
    Ok(Words::None)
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
            return None;
        }
        let n = self.wid.media.now.clone()?;
        let s = &mut self.wid.media.lyrics;
        if s.song.as_ref().is_none_or(|(k, _)| *k != n.track_key) {
            s.song = Some((n.track_key.clone(), now));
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
        let Some(Words::Lines(lines)) = s.kept.get(&n.track_key).cloned() else { return None };
        let pos = self.song_pos(&n);
        let at = (n.track_key.clone(), line_at(&lines, pos));
        if self.wid.media.lyrics.at != at {
            let turned = self.wid.media.lyrics.at.0 == at.0;
            self.wid.media.lyrics.at = at.clone();
            for (id, moves) in show {
                self.wid.damage.insert(id);
                if turned && moves {
                    self.reply_animation(id, TURN, TURN_S);
                }
            }
        }
        let next = lines.get(at.1.map_or(0, |i| i + 1))?;
        n.playing.then(|| now + Duration::from_millis((next.0 - pos).clamp(20, 60_000) as u64))
    }

    pub(in crate::widgets) fn lyrics_got(&mut self, key: String, words: Words) {
        let s = &mut self.wid.media.lyrics;
        if s.asking.as_ref() == Some(&key) {
            s.asking = None;
        }
        if s.kept.len() >= KEPT {
            s.kept.clear();
        }
        s.kept.insert(key, words);
        self.widget_due_all(true);
    }

    /// The line shown now (part of what a widget without a background shows).
    pub(in crate::widgets) fn lyric_line(&self) -> Option<usize> {
        self.wid.media.lyrics.at.1
    }

    /// The words in `at`: the line sung now bright, those around it quiet, all going up as the
    /// song goes on. Or why there are none.
    pub(super) fn paint_lyrics(&self, dc: &r::Dc, w: &Widget, at: Rect, look: &Look) -> r::R<()> {
        let Some(n) = self.wid.media.now.as_ref() else { return Ok(()) };
        let lines = match self.words() {
            Some(Words::Lines(l)) => l,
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
        let tall = at.h > 100.0;
        // A long line goes on under itself, smaller if that is not enough (a wide or tall font):
        // cut short only when nothing else helps.
        let (size, most) = if tall { (16.0, 72.0) } else { (15.0, at.h - 6.0) };
        let para = |i: usize| {
            let text = if lines[i].1.is_empty() { "♪" } else { lines[i].1.as_str() };
            [size, size - 1.5, size - 3.0, 11.0]
                .into_iter()
                .filter_map(|s| self.para(text, s, 600, at.w, 0.0, 0))
                .find(|l| r::text_height(l) <= most)
                .or_else(|| self.para(text, 11.0, 600, at.w, most / 2.0, 2))
        };
        let height = |i: usize| para(i).map_or(20.0, |l| r::text_height(&l));
        // The line sung now: in the middle where there is room around it, else on top.
        let place = |i: usize| if tall { at.y + at.h * 0.44 - height(i) / 2.0 } else { at.y + 3.0 };
        let sung = line_at(lines, self.song_pos(n));
        let cur = sung.unwrap_or(0);
        let t = if self.moves(w) && cur > 0 { ease_out(self.anim_t(w.id, TURN)) } else { 1.0 };
        let from = if t < 1.0 { place(cur - 1) + height(cur - 1) + GAP } else { place(cur) };
        let top = from + (place(cur) - from) * t;
        let draw = |i: usize, y: f32| -> r::R<()> {
            // (The one before dims as this one lights up.)
            let lit = if sung.is_none() { 0.0 } else if i == cur { t } else if i + 1 == cur { 1.0 - t } else { 0.0 };
            para(i).map_or(Ok(()), |l| r::draw_text(dc, &l, at.x, y, alpha(look.fg, 0.45 + 0.55 * lit)))
        };
        faded(dc, at, if tall { 22.0 } else { 7.0 }, true, true, || {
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
        let found = json!({ "duration": 200.0, "syncedLyrics": "[00:01.00]la" });
        // Known exactly: one request.
        let mut asked = 0;
        let w = ask("S", "B", 200, &mut |_| { asked += 1; Ok(found.clone()) });
        assert!(matches!(w, Ok(Words::Lines(_))) && asked == 1);
        // Not known exactly: another recording as long, not one of another length.
        let far = json!({ "duration": 260.0, "syncedLyrics": "[00:01.00]no" });
        let list = json!([far, found]);
        let w = ask("S", "B", 201, &mut |u| if u.contains("/get") { Err("HTTP 404".into()) } else { Ok(list.clone()) }).unwrap();
        assert_eq!(w, Words::Lines(Arc::new(vec![(1_000, "la".into())])));
        assert_eq!(ask("S", "B", 200, &mut |u| if u.contains("/get") { Err("HTTP 404".into()) } else { Ok(json!([far])) }), Ok(Words::None));
        assert_eq!(ask("S", "B", 200, &mut |_| Ok(json!({ "instrumental": true }))), Ok(Words::Instrumental));
        // No answer at all is not "none": it is tried again.
        assert!(ask("S", "B", 200, &mut |_| Err("timeout".into())).is_err());
        assert_eq!(ask("S", "", 200, &mut |_| Err("not asked".into())), Ok(Words::None));
    }

    /// Against LRCLIB itself (says only how many lines): `cargo test -p deskboxes -- --ignored real_songs --nocapture`.
    #[test]
    #[ignore]
    fn real_songs_are_found() {
        for (t, a, s) in [
            ("Never Gonna Give You Up (Official Video)", "RickAstleyVEVO", 213),
            ("Rick Astley - Never Gonna Give You Up (Official Music Video)", "Rick Astley", 213),
            ("Bohemian Rhapsody - Remastered 2011", "Queen", 354),
            ("Take On Me", "a-ha", 225),
            ("No such song at all 4711", "Nobody 4711", 200),
        ] {
            let mut n = 0;
            let w = ask(t, a, s, &mut |u| { n += 1; fetch(u) });
            println!("{t} | {a}: {} in {n} requests", match w { Ok(Words::Lines(l)) => format!("{} lines", l.len()), other => format!("{other:?}") });
        }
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
