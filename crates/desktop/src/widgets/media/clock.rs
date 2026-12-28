//! Where the song is, from what its player tells: a position now and then, often seconds after it
//! changed, a little off, late, or from before a skip. Shown is one steady run: it goes back only
//! when the song did. (The light on the words and the bar are drawn from it many times a second.)

use super::Playing;

/// A position this near to the one shown (ms) is the same place, told a little off (some players
/// tell whole seconds, read a moment later): evened out. Further away, the song was moved.
const SAME_PLACE: i64 = 1_500;
/// So long after the song was moved (ms) its player may still tell where it was before.
const LATE: i64 = 2_000;
/// So long after a new song began (ms) its player may still say the last one's place of it; and the
/// longest after it came, however long it loads.
const CARRIED: i64 = 4_000;
const LOADS: i64 = 15_000;
/// How long a play or pause asked for is shown before the player has said so (ms).
pub(super) const ASKED: i64 = 2_000;

/// A run through the song: at `pos` at `at` (ms since 1970), on from there while `playing`; shown
/// `ahead` of that (behind: less than 0) at `ahead_at`, evened out since.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Run {
    pub pos: i64,
    pub at: i64,
    pub playing: bool,
    ahead: i64,
    ahead_at: i64,
}

impl Run {
    pub fn new(pos: i64, at: i64, playing: bool) -> Run {
        Run { pos, at, playing, ahead: 0, ahead_at: at }
    }

    fn since(&self, at: i64, now: i64) -> i64 {
        if self.playing { now.saturating_sub(at).max(0) } else { 0 }
    }

    /// Where the player says it is.
    fn told(&self, now: i64) -> i64 {
        self.pos.saturating_add(self.since(self.at, now))
    }

    /// What is left of being ahead: the song runs up to 15 % slower (or faster) until it is where
    /// the player says, so it never goes back for that.
    fn left(&self, now: i64) -> i64 {
        self.ahead.signum() * (self.ahead.abs() - self.since(self.ahead_at, now).saturating_mul(3) / 20).max(0)
    }

    /// Where it is shown.
    pub fn shown(&self, now: i64) -> i64 {
        self.told(now).saturating_add(self.left(now))
    }

    /// Stopped or going on at `now`, right where it is.
    pub fn turned(&self, playing: bool, now: i64) -> Run {
        Run { pos: self.told(now), at: now, playing, ahead: self.left(now), ahead_at: now }
    }

    /// `next` from now on, with no jump there.
    fn evened(&self, next: Run, now: i64) -> Run {
        Run { ahead: self.shown(now) - next.told(now), ahead_at: now, ..next }
    }
}

fn near(a: i64, b: i64, by: i64) -> bool {
    a.abs_diff(b) <= by as u64
}

/// What the watching thread makes of what the player tells.
#[derive(Default)]
pub(super) struct Clock {
    /// What it told last: Windows can keep returning the same position and time across a skip or
    /// a pause, and its cover comes with them again.
    pub sample: Option<(i64, i64)>,
    /// The last song's position, told again under the new one's title.
    pub carried: bool,
    /// Where the last song was, and might have been said to be, as this one came; when that was, and
    /// when this one began to play (None: it still loads).
    last_song: Option<(Vec<i64>, i64, Option<i64>)>,
    /// Another song plays than when it was last heard.
    pub track_changed: bool,
    pub run: Run,
    /// The runs it was moved away from lately, when, and whether from here.
    before: Vec<(Run, i64, bool)>,
    /// Told to be on one of those again, or elsewhere right after it was moved from here: its last
    /// word, if no other comes in time.
    doubt: Option<Run>,
    /// A play or pause asked for here, until when it is shown, and the run without it.
    asked: Option<(bool, i64, Run)>,
}

impl Clock {
    /// It was moved to `pos` from here at `at`, and the player took it.
    pub fn seek(&mut self, pos: i64, at: i64) {
        // (Where it was said to be, too.)
        self.before.extend(self.doubt.map(|run| (run, at, true)));
        self.leave(at, true);
        self.carried = false;
        self.run = Run::new(pos, at, self.run.playing);
        if let Some((_, _, run)) = &mut self.asked {
            *run = Run::new(pos, at, run.playing);
        }
    }

    /// A play or pause was asked for here at `now`.
    pub fn ask(&mut self, playing: bool, now: i64) {
        self.asked = Some((playing, now.saturating_add(ASKED), self.run));
        self.run = self.run.turned(playing, now);
    }

    /// The player did not take it.
    pub fn refused(&mut self) {
        if let Some((_, _, run)) = self.asked.take() {
            self.run = run;
        }
    }

    pub fn asked(&self) -> Option<bool> {
        self.asked.map(|a| a.0)
    }

    /// When to look again though the player says nothing (ms since 1970).
    pub fn due(&self) -> Option<i64> {
        let doubt = self.doubt.and_then(|_| self.before.iter().map(|b| b.1 + LATE).max());
        doubt.into_iter().chain(self.asked.map(|a| a.1)).min()
    }

    fn leave(&mut self, now: i64, here: bool) {
        self.before.push((self.run, now, here));
        self.doubt = None;
    }

    /// What the player says now goes into `n`: where it is, and whether it plays.
    pub fn sync(&mut self, n: &mut Playing, now: i64) {
        self.before.retain(|b| now.saturating_sub(b.1) < LATE || self.doubt.is_some());
        let sample = (n.pos, n.at);
        // (Asked for here and not done yet: as asked. Not done at all: as if it never was.)
        let mut playing = n.playing;
        let turning = self.asked.is_some();
        if let Some((want, until, _)) = self.asked {
            if playing == want {
                self.asked = None;
            } else if now >= until {
                self.refused();
            } else {
                playing = want;
            }
        }
        let same_position = self.sample.is_some_and(|s| s.0 == n.pos);
        self.carried &= same_position;
        let new_song = std::mem::take(&mut self.track_changed);
        if new_song {
            // (Where the player itself said it was, too: that may not have been believed yet.)
            let said = self.sample.map(|(pos, at)| Run::new(pos, if at > 0 && now.saturating_sub(at) < LOADS { at } else { now }, self.run.playing));
            let was = std::iter::once(&self.run).chain(self.before.iter().map(|b| &b.0)).chain(&self.doubt).chain(&said).map(|run| run.told(now)).collect();
            self.last_song = self.sample.map(|_| (was, now, None));
            self.before.clear();
            self.doubt = None;
        }
        if let Some((_, _, began)) = self.last_song.as_mut().filter(|_| playing) {
            began.get_or_insert(now);
        }
        // (A changed position with the old stamp is a seek without its time. A stamp so old that
        // the song would be over is none.)
        let on = Run::new(n.pos, n.at, playing).told(now);
        let stamped = n.at > 0 && n.at <= now && self.sample.is_none_or(|s| s.1 != n.at) && (n.end <= 0 || on <= n.end.max(n.pos) + SAME_PLACE);
        let told = Run::new(n.pos, if stamped { n.at } else { now }, playing);
        let last_songs = self.last_songs(told.told(now), if new_song { 0 } else { self.run.shown(now) }, now);
        let heard = if new_song && (last_songs || same_position && (n.pos != 0 || self.sample == Some(sample))) {
            // Some players publish the last seek offset again under the new
            // title, even with fresh timestamps on both pause and play. Ignore
            // that exact offset until the player reports a different position.
            self.carried = n.pos != 0;
            self.run = Run::new(0, now, playing);
            Some(self.run)
        } else if self.sample != Some(sample) && last_songs {
            // (The same, a little further on: it says so once and never takes it back.)
            self.carried = true;
            None
        } else if !self.carried && self.sample != Some(sample) {
            let moved = !near(told.told(now), self.run.shown(now), 2 * SAME_PLACE);
            let heard = self.hear(told, new_song, turning, now);
            if heard && moved && !new_song {
                // (It says where this song went: from now on it speaks of this one.)
                self.last_song = None;
            }
            heard.then_some(told)
        } else {
            None
        };
        // (Where it is if what was asked for is not done.)
        if let Some(((_, _, run), heard)) = self.asked.as_mut().zip(heard) {
            *run = Run { playing: n.playing, ..heard };
        }
        if self.run.playing != playing {
            self.run = self.run.turned(playing, now);
        }
        // It stays with what was doubted: so it is.
        if let Some(run) = self.doubt.filter(|_| self.before.iter().all(|b| now.saturating_sub(b.1) >= LATE)) {
            (self.run, self.doubt) = (if run.playing == playing { run } else { run.turned(playing, now) }, None);
            if let Some((_, _, saved)) = &mut self.asked {
                *saved = Run { playing: n.playing, ..run };
            }
            self.before.clear();
        }
        self.sample = Some(sample);
        n.follow(self.run);
    }

    /// Whether `there`, told of a song that has just begun, is where the last one was or would be by
    /// now, and neither where this one is shown (`here`) nor where it would be from its start.
    fn last_songs(&self, there: i64, here: i64, now: i64) -> bool {
        let Some((was, came, began)) = &self.last_song else { return false };
        let gone = now.saturating_sub(*came);
        began.is_none_or(|t| now.saturating_sub(t) < CARRIED) && gone < LOADS && !near(there, here, SAME_PLACE / 3) && !near(there, gone, SAME_PLACE / 3) && was.iter().any(|w| (w - 2 * SAME_PLACE..=w.saturating_add(gone + 2 * SAME_PLACE)).contains(&there))
    }

    /// Whether `there` is on a run it was moved away from lately (`here`: from here), and nearer to
    /// it than to where it is shown.
    fn left(&self, there: i64, here: bool, now: i64) -> bool {
        let by = (SAME_PLACE + SAME_PLACE / 2).min(there.abs_diff(self.run.shown(now)).min(i64::MAX as u64) as i64 - 1);
        self.before.iter().any(|(run, _, h)| *h == here && near(there, run.told(now), by.max(0)))
    }

    /// The player tells a new position. Whether that is where it is now.
    fn hear(&mut self, told: Run, new_song: bool, turning: bool, now: i64) -> bool {
        let (there, here) = (told.told(now), self.run.shown(now));
        // (Moved, stopped or started from here: its player may have been slow to do it.)
        let sought_at = self.before.iter().filter(|b| b.2).map(|b| b.1).max();
        let sought = sought_at.is_some();
        let by = if sought || turning { 2 * SAME_PLACE } else { SAME_PLACE };
        if self.sample.is_none() || new_song {
            self.run = told;
        } else if self.left(there, true, now) {
            // Where it was before it was moved from here: said before the player was there. (Some
            // say no more for seconds. One that stays there says so again.)
            self.doubt = None;
            return false;
        } else if near(there, here, by) && (told.playing || self.run.playing || turning || sought || near(there, self.run.told(now), 250)) {
            // Players tell where they are every few seconds, often a fifth of a second off: the
            // light on the words jumped back each time. (Told anything but the same place while it stands
            // still, it was moved.)
            self.run = self.run.evened(told, now);
            self.doubt = None;
        } else if sought_at.is_some_and(|t| told.at < t) {
            // Its own time is from before it was moved from here: it cannot say where to. (Paused, then
            // moved: a player that says only the pause had the song jump away two seconds later.)
            return false;
        } else if sought || self.left(there, false, now) {
            // Elsewhere, right after it was moved from here; or back where it just came from.
            self.doubt = Some(told);
            return false;
        } else {
            self.leave(now, false);
            self.run = told;
        }
        true
    }
}

/// What a widget shows of the player's last word: not one from before the last click here (each has
/// a number) while the player is about to do that.
pub(super) fn shown_after(clicks: Option<(u32, i64)>, was: Option<&Playing>, mut n: Playing, now: i64) -> Playing {
    let Some(((id, at), was)) = clicks.zip(was) else { return n };
    if n.done != id && was.track_key == n.track_key && now.saturating_sub(at) < ASKED {
        (n.playing, n.brief) = (was.playing, was.brief);
        n.follow(was.run());
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(pos: i64, at: i64, playing: bool) -> Playing {
        Playing { playing, pos, at, end: 300_000, ..Default::default() }
    }

    /// Where the song is shown each 20 ms, the player telling its place every 5.5 s, `off` ms from
    /// where it is by our clock (more each time, if `more`).
    fn told_off(off: i64, more: bool) -> Vec<i64> {
        let mut clock = Clock::default();
        let mut shown = vec![];
        let (mut n, mut raw) = (Playing::default(), Playing::default());
        for now in (0..30_000).step_by(20) {
            if now % 5_500 == 0 {
                let k = now / 5_500;
                raw = told(40_000 + now + if more { k * off } else { (k % 2) * off }, 1_000_000 + now, true);
            }
            if now % 500 == 0 {
                // (Looked at again meanwhile: nothing new.)
                n = raw.clone();
                clock.sync(&mut n, 1_000_000 + now);
            }
            shown.push(n.position(1_000_000 + now));
        }
        shown
    }

    #[test]
    fn a_song_never_goes_back_for_a_position_told_a_little_off() {
        for (off, more) in [(-220, true), (-220, false), (-900, false), (220, true), (900, false)] {
            let shown = told_off(off, more);
            for (i, w) in shown.windows(2).enumerate() {
                assert!((16..=24).contains(&(w[1] - w[0])), "{off} {more}: {} -> {} at {} ms", w[0], w[1], i * 20);
            }
        }
        // And it is where the player says before the next time.
        assert_eq!(told_off(-220, true)[10_900 / 20], 40_000 + 10_900 - 220);
    }

    #[test]
    fn a_skip_and_a_pause_are_where_the_player_says() {
        let mut clock = Clock::default();
        clock.sync(&mut told(10_000, 1_000, true), 1_000);
        // Skipped back three seconds: there at once.
        let mut n = told(9_000, 3_000, true);
        clock.sync(&mut n, 3_000);
        assert_eq!(n.position(3_000), 9_000);
        // Paused a little before where it was shown: it stays there, and goes on from there.
        let mut n = told(9_800, 4_000, false);
        clock.sync(&mut n, 4_000);
        assert_eq!((n.position(4_000), n.position(60_000)), (10_000, 10_000));
        let mut n = told(9_801, 60_000, true);
        clock.sync(&mut n, 60_000);
        assert_eq!((n.position(60_000), n.position(62_000)), (10_000, 11_801));
        // Moved while paused: there.
        clock.sync(&mut told(11_800, 62_000, false), 62_000);
        let mut n = told(11_300, 63_000, false);
        clock.sync(&mut n, 63_000);
        assert_eq!(n.position(64_000), 11_300);
    }

    #[test]
    fn a_seek_stays_though_the_player_says_nothing_or_the_old_place() {
        let mut clock = Clock::default();
        clock.sync(&mut told(10_000, 1_000, true), 1_000);
        clock.seek(90_000, 3_000);
        // The player says nothing for five seconds (its old word is read again meanwhile).
        for now in [3_100, 4_000, 5_100, 6_000, 8_000] {
            let mut n = told(10_000, 1_000, true);
            clock.sync(&mut n, now);
            assert_eq!(n.position(now), 90_000 + now - 3_000);
        }
        // Sought again; now it tells the old place first, then the new one.
        clock.seek(20_000, 9_000);
        let mut n = told(96_000, 9_050, true);
        clock.sync(&mut n, 9_060);
        assert_eq!(n.position(9_060), 20_060);
        assert!(clock.due().is_none());
        let mut n = told(20_010, 9_100, true);
        clock.sync(&mut n, 9_110);
        assert!(near(n.position(9_110), 20_110, 0) && clock.due().is_none());
    }

    /// Spotifast on 2026-12-28: moved forward and Next clicked right after. It said the last song's
    /// place, a little further on, of the new song, which began at 0:00, and never took it back.
    #[test]
    fn the_last_songs_place_is_not_the_new_ones() {
        // (The new song starts paused while it loads, or at once; its first word is that place, or 0.)
        for (loads, first) in [(true, 0), (false, 0), (true, 163_100), (false, 163_100)] {
            let mut clock = Clock::default();
            clock.sync(&mut told(101_000, 1_000, true), 1_000);
            clock.seek(162_500, 2_000);
            clock.track_changed = true;
            let mut n = told(first, 2_700, !loads);
            clock.sync(&mut n, 2_700);
            assert_eq!(n.position(2_700), 0, "{loads} {first}");
            for (at, now) in [(3_000, 3_010), (3_000, 4_000), (3_000, 9_000), (3_000, 60_000)] {
                let mut n = told(164_606, at, true);
                clock.sync(&mut n, now);
                let began = if loads { 3_010 } else { 2_700 };
                assert_eq!(n.position(now), now - began, "{loads} {first} at {now}");
            }
            // Paused, it says where it is; and a place far into the song is one later on.
            let mut n = told(57_200, 60_100, false);
            clock.sync(&mut n, 60_100);
            assert!(near(n.position(60_100), 57_200, 500));
            let mut n = told(164_000, 61_000, true);
            clock.sync(&mut n, 61_000);
            assert_eq!(n.position(61_000), 164_000);
        }
    }

    #[test]
    fn a_pause_told_late_does_not_undo_the_seek_after_it() {
        let mut clock = Clock::default();
        clock.sync(&mut told(10_000, 1_000, true), 1_000);
        // Moved in the player itself, which did not say so; then paused and moved from here.
        clock.ask(false, 7_920);
        clock.seek(42_100, 8_040);
        let mut n = told(48_000, 8_000, false);
        for now in [8_060, 9_000, 10_060, 20_000] {
            clock.sync(&mut n, now);
            assert_eq!(n.position(now), 42_100, "at {now}");
            n = told(48_000, 8_000, false);
        }
    }

    #[test]
    fn a_player_that_did_not_seek_is_shown_where_it_is_in_the_end() {
        let mut clock = Clock::default();
        clock.sync(&mut told(10_000, 1_000, true), 1_000);
        clock.seek(90_000, 3_000);
        // Said once, and nothing more for a while: that was from before the seek.
        let mut n = told(12_500, 3_500, true);
        clock.sync(&mut n, 3_500);
        assert_eq!((n.position(3_500), n.position(8_000)), (90_500, 95_000));
        // Said again: there it is.
        let mut n = told(17_500, 8_500, true);
        clock.sync(&mut n, 8_500);
        assert_eq!(n.position(8_500), 17_500);
        // Told to be elsewhere right after a seek: there, if it says no more.
        clock.seek(90_000, 10_000);
        let mut n = told(50_000, 10_500, true);
        clock.sync(&mut n, 10_500);
        assert_eq!((n.position(10_500), clock.due()), (90_500, Some(12_000)));
        let mut n = told(50_000, 10_500, true);
        clock.sync(&mut n, 12_000);
        assert_eq!((n.position(12_000), clock.due()), (51_500, None));
    }

    #[test]
    fn a_pause_not_done_leaves_a_seek_after_it() {
        let mut clock = Clock::default();
        clock.sync(&mut told(10_000, 1_000, true), 1_000);
        clock.ask(false, 1_500);
        clock.seek(50_000, 1_800);
        let mut n = told(50_100, 1_900, true);
        clock.sync(&mut n, 1_900);
        assert_eq!((n.playing, n.position(1_900)), (false, 50_000));
        let mut n = told(50_100, 1_900, true);
        clock.sync(&mut n, 1_500 + ASKED);
        assert_eq!((n.playing, n.position(1_500 + ASKED)), (true, 51_700));
    }

    #[test]
    fn a_stamp_from_long_ago_is_none() {
        let mut clock = Clock::default();
        let mut n = told(10_000, 77, true);
        clock.sync(&mut n, 1_000_000);
        assert_eq!((n.position(1_000_000), n.position(1_001_000)), (10_000, 11_000));
    }

    #[test]
    fn a_pause_asked_for_stands_still_until_the_player_has_done_it() {
        let mut clock = Clock::default();
        clock.sync(&mut told(10_000, 1_000, true), 1_000);
        clock.ask(false, 1_500);
        // The player still says it plays: shown paused, right where it was.
        for now in [1_600, 2_000, 3_000] {
            let mut n = told(10_000, 1_000, true);
            clock.sync(&mut n, now);
            assert_eq!((n.playing, n.position(now)), (false, 10_500));
        }
        // It has paused.
        let mut n = told(10_600, 3_100, false);
        clock.sync(&mut n, 3_100);
        assert_eq!((n.playing, n.position(3_100), clock.asked()), (false, 10_500, None));
        // Never done: it plays on where it is.
        let mut clock = Clock::default();
        clock.sync(&mut told(10_000, 1_000, true), 1_000);
        clock.ask(false, 1_500);
        let mut n = told(10_000, 1_000, true);
        clock.sync(&mut n, 1_500 + ASKED);
        assert_eq!((n.playing, n.position(1_500 + ASKED)), (true, 12_500));
    }

    #[test]
    fn a_word_from_before_the_click_does_not_undo_it() {
        let mut was = told(90_000, 3_000, true);
        was.done = 1;
        let late = told(10_000, 1_000, true);
        assert_eq!(shown_after(Some((1, 3_000)), Some(&was), late.clone(), 3_020).position(3_020), 90_020);
        // The click was dealt with, or that takes too long.
        assert_eq!(shown_after(Some((1, 3_000)), Some(&was), Playing { done: 1, ..late.clone() }, 3_020).position(3_020), 12_020);
        assert_eq!(shown_after(Some((1, 3_000)), Some(&was), late.clone(), 3_000 + ASKED).position(5_000), 14_000);
        // Another song.
        let other = Playing { track_key: "b".into(), ..late };
        assert_eq!(shown_after(Some((1, 3_000)), Some(&was), other, 3_020).position(3_020), 12_020);
    }

    // ------------------------------------------------------------ a made-up player

    /// How a player behaves.
    #[derive(Debug)]
    struct Habits {
        /// It tells its position every so often (ms), and when something happens, if it does.
        every: i64,
        tells_seeks: bool,
        /// How far off what it tells is, at most (ms), and in whole seconds.
        off: i64,
        whole: bool,
        /// The time it gives with it: 0 right, 1 none, 2 always the same.
        stamp: u8,
        /// How long it takes to do what it is told, and Windows to pass anything on.
        slow: i64,
        /// After a move it first tells the old place again.
        echoes: bool,
        /// It takes seeks and does nothing.
        deaf: bool,
        /// Of a new song it says the last one's place first.
        carries: bool,
    }

    struct Bytes<'a>(std::slice::Iter<'a, u8>);
    impl Bytes<'_> {
        fn one(&mut self) -> i64 {
            self.0.next().copied().unwrap_or(0) as i64
        }
    }

    /// The song as it is heard, the player's word, the thread that watches it, and the widget.
    struct World {
        h: Habits,
        now: i64,
        heard: Run,
        song: u32,
        /// When this song came (0: the first one).
        came: i64,
        /// What Windows has of it: position, stamp, playing, song.
        word: (i64, i64, bool, u32),
        next_word: i64,
        /// To come: when, and what.
        todo: Vec<(i64, Do)>,
        clock: Clock,
        done: u32,
        looked_song: u32,
        look: i64,
        shown: Option<Playing>,
        clicks: Option<(u32, i64)>,
        /// Since when the player's word is of where the song is now (None: not said yet).
        known: Option<i64>,
        /// When it has done what it was told.
        busy: i64,
        /// It has said where it is since it was last moved.
        said: bool,
        /// It was moved in itself right after a click here: what it says of that can pass for the
        /// place before the click.
        odd: bool,
        /// Clicked here, and the player will do it.
        aim: Option<(Run, i64)>,
        /// When the widget gets what was last sent to it: one after the other, as they were made.
        sent: i64,
        /// The player had moved and not said so when it was moved from here: where it says it is then
        /// can as well be where it went to.
        blind: bool,
        noise: u64,
        log: Vec<String>,
    }

    #[derive(Clone)]
    enum Do {
        /// The player does it.
        Move(i64, bool),
        Turn(bool),
        Song,
        /// It says the last song's place of this one.
        Carry(Run),
        /// It tells where it is (or was).
        Tell(Option<Run>),
        /// The watching thread gets a click.
        Seek(i64, i64, u32),
        Toggle(bool, i64, u32),
        /// The widget gets what the thread made of it.
        Show(Box<Playing>),
    }

    impl std::fmt::Debug for Do {
        fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            match self {
                Do::Move(to, _) => write!(f, "player: moves to {to}"),
                Do::Turn(on) => write!(f, "player: {}", if *on { "plays" } else { "pauses" }),
                Do::Song => write!(f, "player: next song"),
                Do::Carry(old) => write!(f, "player: tells the last song's place, from {}", old.pos),
                Do::Tell(old) => write!(f, "player: tells {}", if old.is_some() { "the old place" } else { "its place" }),
                Do::Seek(to, at, id) => write!(f, "thread: seek {id} to {to}, clicked at {at}"),
                Do::Toggle(on, at, id) => write!(f, "thread: play {on}, click {id} at {at}"),
                Do::Show(n) => write!(f, "widget: gets {:?} (done {})", n.run(), n.done),
            }
        }
    }

    const LEN: i64 = 240_000;

    impl World {
        fn rnd(&mut self, n: i64) -> i64 {
            self.noise = self.noise.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            ((self.noise >> 33) as i64).rem_euclid(n.max(1))
        }

        fn soon(&mut self, after: i64, what: Do) {
            self.todo.push((self.now + after, what));
        }

        fn tell(&mut self, run: Run) {
            // (Standing still, it says the same each time.)
            let off = if self.heard.playing { self.rnd(2 * self.h.off + 1) - self.h.off } else { 0 };
            let mut pos = (run.told(self.now) + off).clamp(0, LEN);
            if self.h.whole {
                pos = pos / 1_000 * 1_000;
            }
            let stamp = [self.now, 0, 77][self.h.stamp as usize % 3];
            let word = (pos, stamp, self.heard.playing, self.song);
            let old = std::mem::replace(&mut self.word, word);
            self.look = self.look.min(self.now + 60);
            if run.told(self.now) != self.heard.told(self.now) {
                self.known = None;
                return;
            }
            self.said |= !self.odd || self.sure();
            self.todo.retain(|t| !matches!(t.1, Do::Tell(Some(_))));
            // (The same word again is none.)
            if (old.0, old.1) != (pos, stamp) && self.sure() {
                self.known = self.known.or(Some(self.now));
                self.blind = false;
            }
        }

        /// It was moved, in itself or by a click here: what it says of that.
        fn moved(&mut self, from: Run, own: bool) {
            // (One that never said it was there does not say so now.)
            if self.h.echoes && self.said {
                let after = self.rnd(80);
                self.soon(after, Do::Tell(Some(from)));
            }
            if self.h.tells_seeks || own {
                let after = 100 + self.rnd(300);
                self.soon(after, Do::Tell(None));
            }
        }

        fn act(&mut self, what: Do) {
            let now = self.now;
            match what {
                Do::Move(pos, own) => {
                    let from = self.heard;
                    self.aim = None;
                    self.moved(from, own);
                    if !self.h.deaf {
                        self.heard = Run::new(pos, now, self.heard.playing);
                        (self.known, self.said, self.odd) = (None, false, own && !self.sure());
                    }
                }
                Do::Turn(on) => {
                    self.heard = self.heard.turned(on, now);
                    self.aim = None;
                    self.tell(self.heard);
                }
                Do::Song => {
                    self.log.push(format!("{now:>7} the next song"));
                    self.song += 1;
                    // (What it still had to say or do was of the last one.)
                    self.todo.retain(|t| !matches!(t.1, Do::Tell(_) | Do::Carry(_) | Do::Move(..) | Do::Turn(_)));
                    let old = self.heard;
                    self.came = now;
                    self.heard = Run::new(0, now, true);
                    self.aim = None;
                    self.tell(self.heard);
                    // (Moved in itself and not said yet: nobody can tell that it is the last song's.)
                    let heard_of = near(self.clock.run.shown(now), old.told(now), SAME_PLACE) || self.clock.sample.is_some_and(|s| near(s.0, old.told(now), SAME_PLACE));
                    if self.h.carries && heard_of {
                        let after = 10 + self.rnd(400);
                        self.soon(after, Do::Carry(old));
                    }
                }
                Do::Carry(old) => {
                    let pos = old.told(self.now).clamp(0, LEN);
                    self.word = (pos, [self.now, 0, 77][self.h.stamp as usize % 3], self.heard.playing, self.song);
                    self.look = self.look.min(self.now + 60);
                }
                Do::Tell(run) => self.tell(run.unwrap_or(self.heard)),
                Do::Seek(pos, at, id) => {
                    self.clock.seek(pos, at);
                    self.done = id;
                    self.look = self.look.min(now + 1_000);
                }
                Do::Toggle(on, at, id) => {
                    self.clock.ask(on, at);
                    self.done = id;
                    self.look = self.look.min(now + 1_000);
                }
                Do::Show(n) => self.shown = Some(shown_after(self.clicks, self.shown.as_ref(), *n, now)),
            }
        }

        fn watch(&mut self) {
            let (pos, at, playing, song) = self.word;
            let mut n = Playing { playing, pos, at, end: LEN, track_key: song.to_string(), done: self.done, ..Default::default() };
            self.clock.track_changed |= std::mem::replace(&mut self.looked_song, song) != song;
            self.clock.sync(&mut n, self.now);
            self.look = self.clock.due().map_or(i64::MAX, |d| d.max(self.now + 5)).min(self.now + 10_000);
            self.sent = (self.now + self.rnd(20)).max(self.sent);
            self.todo.push((self.sent, Do::Show(Box::new(n))));
        }

        /// Where the song is, or is about to be.
        fn truth(&self) -> i64 {
            self.aim.map_or(self.heard, |a| a.0).told(self.now).clamp(0, LEN)
        }

        /// Whether what the player says is to be believed (right after a click here it is not).
        fn sure(&self) -> bool {
            self.clicks.is_none_or(|c| self.now - c.1 > LATE + 1_000)
        }

        /// Where the widget has it, in which song.
        fn at(&self) -> Option<(i64, String)> {
            self.shown.as_ref().map(|n| (n.position(self.now), n.track_key.clone()))
        }

        /// A click gets to the player, after those before it.
        fn tell_player(&mut self, after: i64, what: Do) {
            self.busy = (self.now + after).max(self.busy + 1);
            self.todo.push((self.busy, what));
        }

        /// What is shown to click on (nobody clicks in the moment a song changes).
        fn clickable(&mut self) -> Option<&mut Playing> {
            self.shown.as_mut().filter(|n| n.track_key == self.song.to_string())
        }

        fn click_seek(&mut self, pos: i64) {
            let (now, id, truth) = (self.now, self.clicks.map_or(1, |c| c.0 + 1), self.truth());
            let Some(n) = self.clickable() else { return };
            let lost = !near(n.position(now), truth, 2 * SAME_PLACE);
            n.follow(Run::new(pos, now, n.playing));
            self.blind |= lost;
            self.clicks = Some((id, now));
            if !self.h.deaf {
                self.aim = Some((Run::new(pos, self.now, self.heard.playing), self.now));
            }
            let (a, b) = (self.rnd(15), self.rnd(self.h.slow));
            self.soon(a, Do::Seek(pos, self.now, id));
            self.tell_player(a + 1 + b, Do::Move(pos, false));
        }

        fn click_toggle(&mut self) {
            let (now, id) = (self.now, self.clicks.map_or(1, |c| c.0 + 1));
            let Some(n) = self.clickable() else { return };
            let on = !n.playing;
            n.follow(n.run().turned(on, now));
            self.clicks = Some((id, now));
            self.aim = Some((self.heard.turned(on, self.now), self.now));
            let (a, b) = (self.rnd(15), self.rnd(self.h.slow));
            self.soon(a, Do::Toggle(on, self.now, id));
            self.tell_player(a + 1 + b, Do::Turn(on));
        }

        /// One step of 10 ms.
        fn step(&mut self) {
            self.now += 10;
            if self.now >= self.next_word {
                self.next_word = self.now + self.h.every;
                if self.heard.playing {
                    self.tell(self.heard);
                }
            }
            loop {
                self.todo.sort_by_key(|t| t.0);
                match self.todo.first() {
                    Some(t) if t.0 <= self.now => {
                        let (_, what) = self.todo.remove(0);
                        self.log.push(format!("{:>7} {what:?}", self.now));
                        self.act(what);
                    }
                    _ => break,
                }
            }
            if self.now >= self.look {
                self.watch();
            }
        }
    }

    fn play(input: &[u8]) {
        let mut b = Bytes(input.iter());
        let flags = b.one();
        let h = Habits {
            every: [1_000, 5_500, 500, 9_700, 250][b.one() as usize % 5],
            tells_seeks: flags & 1 == 0,
            off: [0, 150, 400][b.one() as usize % 3] * i64::from(flags & 2 == 0),
            whole: flags & 2 != 0,
            stamp: (flags >> 2 & 3) as u8,
            slow: [1, 120, 400][b.one() as usize % 3],
            echoes: flags & 16 != 0,
            deaf: flags & 32 != 0,
            carries: flags & 64 != 0,
        };
        // How far off it can be told, evened out over a moment.
        let most = h.off + if h.whole { 1_000 } else { 0 } + 700;
        let start = 1_000_000;
        // When it was last moved in the player itself: for a while its word is all there is.
        let mut own = 0;
        let mut w = World {
            now: start,
            heard: Run::new(30_000, start, true),
            song: 0,
            came: 0,
            word: (0, 0, true, 0),
            next_word: start,
            todo: vec![],
            clock: Clock::default(),
            done: 0,
            looked_song: 0,
            look: i64::MAX,
            shown: None,
            clicks: None,
            known: None,
            busy: 0,
            said: false,
            odd: false,
            aim: None,
            sent: 0,
            blind: false,
            noise: input.iter().fold(7, |a, b| a * 31 % 1_000_003 + *b as u64),
            log: vec![],
            h,
        };
        w.look = start + 60;
        let mut event = start;
        for _ in 0..12 {
            let (what, wait, arg) = (b.one(), b.one(), b.one());
            // Wait, looking at every step; then something happens.
            let steps = [12, 20, 90, 400, 1_900][wait as usize % 5];
            for _ in 0..steps {
                let before = w.at();
                w.step();
                let (Some((a, song)), Some((z, now_song))) = (before, w.at()) else { continue };
                let truth = w.truth();
                let say = || format!("{} -> {} (it is at {truth}), {} ms after something happened\n{:?}\n{}", a, z, w.now - event, w.h, w.log[w.log.len().saturating_sub(14)..].join("\n"));
                // It jumps only to where the song is. (Right after a click a little is nothing: a
                // pause comes to the widget a moment late.)
                let little = if w.now - event < 1_000 { 700 } else { 35 };
                if song == now_song && now_song == w.song.to_string() && (z - a).abs() > little {
                    // (Shown up to a second ahead, told up to a second behind: whole seconds.)
                    let whole = (w.h.whole || w.h.off > 150) && z.abs_diff(a) < 2_000;
                    let nearer = z.abs_diff(truth) + 1 < a.abs_diff(truth);
                    assert!(nearer || whole || w.h.deaf || w.blind || w.now - own < LATE + 500, "a jump away: {}", say());
                    assert!(whole || w.known.is_none_or(|k| w.now - k < LATE + 1_000), "a jump out of nowhere: {}", say());
                }
                // (Standing still, a small difference stays.)
                if w.known.is_some_and(|k| w.now - k > LATE + 8_000) {
                    assert!(z.abs_diff(truth) as i64 <= if w.heard.playing { most } else { most.max(SAME_PLACE + most) }, "far off: {}", say());
                }
            }
            if w.truth() > LEN - 40_000 || what % 6 == 5 && arg % 4 == 0 {
                w.act(Do::Song);
                (event, w.known) = (w.now, Some(w.now));
                continue;
            }
            match what % 5 {
                // (Nobody is that quick, there and here.)
                0 | 1 if w.now - own < 600 => {}
                0 => w.click_seek(5_000 + arg * 700),
                1 => w.click_toggle(),
                2 => {
                    // Moved in the player itself.
                    let to = 5_000 + arg * 700;
                    // (In the first seconds of a song, a move in the player to where the last one had been
                    // looks the same as a player that says the last song's place. Told again later, it counts.)
                    if w.came > 0 && w.now - w.came < CARRIED + 1_000 {
                        continue;
                    }
                    own = w.now;
                    w.act(Do::Move(to, true));
                }
                3 => {
                    let on = !w.heard.playing;
                    w.act(Do::Turn(on));
                }
                _ => {}
            }
            w.log.push(format!("{:>7} (clicked or done: {})", w.now, what % 5));
            if what % 5 != 4 {
                event = w.now;
                w.known = w.known.filter(|_| what % 5 == 3).map(|_| w.now);
            }
        }
    }

    /// Any player, however it tells its position, and any clicks: the song never jumps but to where
    /// it is, and is there in the end.
    #[test]
    fn fuzz_player() {
        let words: [&[u8]; 7] = [
            // Told every 5.5 s, seeks not told: the jump back of 2026-12-24.
            &[1, 1, 1, 1, 0, 3, 100, 4, 4, 0, 0, 3, 20, 4, 4, 0],
            &[16, 0, 1, 2, 0, 1, 200, 0, 2, 5, 1, 2, 0, 1, 3, 0],
            &[2, 1, 0, 1, 2, 3, 50, 2, 2, 90, 3, 1, 0, 3, 3, 0],
            &[32, 1, 0, 0, 0, 3, 100, 4, 4, 0],
            &[8 + 4, 2, 2, 2, 5, 3, 0, 0, 1, 7, 5, 2, 4, 1, 1, 1],
            // Moved forward, then the next song with the last one's place: 2026-12-28.
            &[64, 1, 0, 0, 0, 1, 200, 5, 1, 0, 4, 3, 0, 0, 1, 120, 5, 0, 4, 4, 4, 0],
            &[1 + 16 + 2, 3, 2, 2, 0, 4, 9, 1, 3, 9, 1, 3, 9, 2, 4, 200],
        ];
        words.into_iter().fold(deskboxes_fuzz::Fuzz::bytes("player").max_len(48), |f, s| f.seed(s)).run(play);
    }
}
