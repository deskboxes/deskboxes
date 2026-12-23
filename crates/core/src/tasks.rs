//! The to-do lists' tasks: how a list is kept (one task a line), when a task is due and how it
//! repeats, and reading that from what was typed ("Call mom tomorrow 18:00", "Kosze w każdy
//! wtorek 7:30"). All times are the user's own wall clock.

use crate::cal;

/// When a task is due: a day (since 1970), and a time of it (minutes after midnight) or not.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Due {
    pub day: i64,
    pub min: Option<u32>,
}

/// When a task with a day but no time reminds.
pub const MORNING: u32 = 9 * 60;
const EVENING: u32 = 20 * 60;

impl Due {
    /// The minute it reminds (minutes since 1970, by the user's clock).
    pub fn at(self) -> i64 {
        self.day * 1440 + i64::from(self.min.unwrap_or(MORNING))
    }

    /// Too late now: its time has come, or (a day alone) its day is over.
    pub fn late(self, now: i64) -> bool {
        match self.min {
            Some(_) => self.at() <= now,
            None => self.day < now.div_euclid(1440),
        }
    }

    fn write(self) -> String {
        let (y, m, d) = cal::date(self.day);
        match self.min {
            Some(t) => format!("{y:04}-{m:02}-{d:02} {:02}:{:02}", t / 60, t % 60),
            None => format!("{y:04}-{m:02}-{d:02}"),
        }
    }

    fn read(s: &str) -> Option<Due> {
        let (date, time) = s.split_once(' ').map_or((s, None), |(d, t)| (d, Some(t)));
        let mut p = date.split('-').map(|x| x.parse::<u32>().ok());
        let (y, m, d) = (p.next()?? as i32, p.next()??, p.next()??);
        let min = match time {
            Some(t) => {
                let (h, m) = t.split_once(':')?;
                Some(clock(h.parse().ok()?, m.parse().ok()?)?)
            }
            None => None,
        };
        Some(Due { day: day_of(y, m, d)?, min })
    }
}

/// How a task comes back once it is done. A month's or year's day is kept, so the 31st comes
/// back to the 31st after a shorter month.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Repeat {
    #[default]
    Never,
    Day,
    Workdays,
    Week,
    Month(u32),
    Year(u32),
}

impl Repeat {
    /// By a menu's name, for a task due on `day`.
    pub fn named(name: &str, day: i64) -> Repeat {
        let d = cal::date(day).2;
        match name {
            "day" => Repeat::Day,
            "workdays" => Repeat::Workdays,
            "week" => Repeat::Week,
            "month" => Repeat::Month(d),
            "year" => Repeat::Year(d),
            _ => Repeat::Never,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Repeat::Never => "",
            Repeat::Day => "day",
            Repeat::Workdays => "workdays",
            Repeat::Week => "week",
            Repeat::Month(_) => "month",
            Repeat::Year(_) => "year",
        }
    }

    fn write(self) -> String {
        match self {
            Repeat::Month(d) | Repeat::Year(d) => format!("{}{d}", self.name()),
            _ => self.name().into(),
        }
    }

    fn read(s: &str, day: i64) -> Repeat {
        let name = s.trim_end_matches(|c: char| c.is_ascii_digit());
        match (Repeat::named(name, day), s[name.len()..].parse::<u32>()) {
            (Repeat::Month(_), Ok(d)) if (1..=31).contains(&d) => Repeat::Month(d),
            (Repeat::Year(_), Ok(d)) if (1..=31).contains(&d) => Repeat::Year(d),
            (r, _) => r,
        }
    }

    /// The day after `day` it comes back on.
    fn next(self, day: i64) -> i64 {
        let on = |y: i32, m: u32, d: u32| cal::days(y, m, d.min(cal::days_in_month(y, m)));
        let (y, m, _) = cal::date(day);
        match self {
            Repeat::Never => day,
            Repeat::Day => day + 1,
            Repeat::Workdays => (day + 1..).find(|z| workday(*z)).unwrap_or(day + 1),
            Repeat::Week => day + 7,
            Repeat::Month(d) => {
                let (y, m) = cal::add_months(y, m, 1);
                on(y, m, d)
            }
            Repeat::Year(d) => on(y + 1, m, d),
        }
    }

    /// `due`'s next time that is still to come at `now` (always a later one).
    pub fn after(self, due: Due, now: i64) -> Due {
        if self == Repeat::Never {
            return due;
        }
        let mut d = Due { day: self.next(due.day), ..due };
        // (Years overdue: day by day would take a while, but never for ever.)
        for _ in 0..40_000 {
            if d.at() > now {
                break;
            }
            d.day = self.next(d.day);
        }
        d
    }
}

fn workday(day: i64) -> bool {
    let (y, m, d) = cal::date(day);
    cal::weekday(y, m, d) < 5
}

fn day_of(y: i32, m: u32, d: u32) -> Option<i64> {
    ((1970..=9999).contains(&y) && (1..=12).contains(&m) && d >= 1 && d <= cal::days_in_month(y, m)).then(|| cal::days(y, m, d))
}

fn clock(h: u32, m: u32) -> Option<u32> {
    (h < 24 && m < 60).then_some(h * 60 + m)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Task {
    pub done: bool,
    pub text: String,
    pub due: Option<Due>,
    pub repeat: Repeat,
    /// Its reminder has been shown.
    pub told: bool,
}

impl Task {
    pub fn new(text: impl Into<String>) -> Task {
        Task { text: text.into(), ..Default::default() }
    }

    /// One line of a list: "1\t…" done, "0\t…" not; then, only when it is due, when, how it
    /// repeats and whether it has reminded.
    pub fn read(line: &str) -> Task {
        let mut p = line.split('\t');
        let first = p.next().unwrap_or("");
        let Some(text) = p.next() else { return Task::new(line) };
        let due = p.next().and_then(Due::read);
        let repeat = p.next().unwrap_or("");
        Task {
            done: first == "1",
            text: text.into(),
            due,
            repeat: due.map_or(Repeat::Never, |d| Repeat::read(repeat, d.day)),
            told: due.is_some() && p.next() == Some("1"),
        }
    }

    pub fn write(&self) -> String {
        let text = self.text.replace(['\t', '\n', '\r'], " ");
        let mut s = format!("{}\t{}", u8::from(self.done), text.trim());
        if let Some(d) = self.due {
            s += &format!("\t{}\t{}\t{}", d.write(), self.repeat.write(), u8::from(self.told));
        }
        s
    }

    /// Checked or unchecked at `now`. One that repeats is not done for good: it is due the next time.
    /// Returns whether it came back so.
    pub fn check(&mut self, now: i64) -> bool {
        if let (false, Some(due), true) = (self.done, self.due, self.repeat != Repeat::Never) {
            self.due = Some(self.repeat.after(due, now));
            self.told = false;
            return true;
        }
        self.done = !self.done;
        false
    }

    pub fn set_due(&mut self, due: Option<Due>, repeat: Repeat) {
        self.due = due;
        self.repeat = if due.is_some() { repeat } else { Repeat::Never };
        self.told = false;
    }

    /// The minute its reminder is still to be shown, if one is.
    pub fn reminds(&self) -> Option<i64> {
        self.due.filter(|_| !self.done && !self.told).map(Due::at)
    }
}

pub fn read(items: &str) -> Vec<Task> {
    items.split('\n').filter(|l| !l.trim().is_empty()).map(Task::read).collect()
}

pub fn write(v: &[Task]) -> String {
    v.iter().map(Task::write).collect::<Vec<_>>().join("\n")
}

// ------------------------------------------------------------------ what was typed

#[derive(Clone, Copy, Default, PartialEq)]
struct When {
    day: Option<Day>,
    min: Option<u32>,
    repeat: Option<Every>,
    /// A date said in so many words ("on 24.12"), not maybe a price ("24.12").
    sure: bool,
    /// So many minutes from now.
    ahead: Option<i64>,
}

#[derive(Clone, Copy, PartialEq)]
enum Day {
    In(i64),
    /// 0 = Monday.
    Weekday(u32),
    Date(u32, u32),
    Exact(i64),
}

#[derive(Clone, Copy, PartialEq)]
enum Every {
    Day,
    Workdays,
    Week,
    Month,
    Year,
}

/// What was typed as a task, without the "when" at its end; and that, if it has one. `now`:
/// minutes since 1970 by the user's clock.
pub fn split_when(text: &str, now: i64) -> (String, Option<(Due, Repeat)>) {
    let words: Vec<&str> = text.split_whitespace().collect();
    let low: Vec<String> = words.iter().map(|w| w.trim_end_matches([',', '.', ';']).to_lowercase()).collect();
    // The longest end of it that is all about when, leaving a task.
    for i in 1..words.len() {
        let Some(w) = phrase(&low[i..]) else { continue };
        let Some(found) = resolve(w, now) else { continue };
        let task = words[..i].join(" ").trim_end_matches([',', ';', ':']).to_string();
        // (", 9am": nothing but a time is the task itself.)
        if !task.is_empty() {
            return (task, Some(found));
        }
    }
    (words.join(" "), None)
}

/// All of `w` read as a time, a day, a repetition, in any order.
fn phrase(w: &[String]) -> Option<When> {
    let mut out = When::default();
    let mut i = 0;
    while i < w.len() {
        let n = part(&w[i..], &mut out);
        if n == 0 {
            return None;
        }
        i += n;
    }
    // ("Pay 10.12": as likely a price.)
    let maybe = matches!(out.day, Some(Day::Date(..))) && !out.sure && out.min.is_none() && out.repeat.is_none();
    (!maybe).then_some(out)
}

/// How many of the first words say one thing about when (0: none do), put in `out`.
fn part(w: &[String], out: &mut When) -> usize {
    let first = w[0].as_str();
    let next = w.get(1).map(String::as_str).unwrap_or("");
    // (Each thing once.)
    fn put<T>(slot: &mut Option<T>, v: T) -> bool {
        slot.is_none() && slot.replace(v).is_none()
    }
    let ok = |b: bool, n: usize| if b { n } else { 0 };
    match first {
        "at" | "o" => {
            if let Some((t, n)) = time(&w[1..], true) {
                return ok(put(&mut out.min, t), n + 1);
            }
            return 0;
        }
        "every" | "each" | "co" | "każdy" | "każdą" | "każde" | "kazdy" | "kazda" => {
            if let Some(wd) = weekday(next) {
                return ok(put(&mut out.repeat, Every::Week) && put(&mut out.day, Day::Weekday(wd)), 2);
            }
            if next == "dzień" && w.get(2).is_some_and(|x| x == "roboczy") {
                return ok(put(&mut out.repeat, Every::Workdays), 3);
            }
            let every = match next {
                "day" | "dzień" | "dzien" => Every::Day,
                "weekday" | "workday" => Every::Workdays,
                "week" | "tydzień" | "tydzien" => Every::Week,
                "month" | "miesiąc" | "miesiac" => Every::Month,
                "year" | "rok" => Every::Year,
                _ => return 0,
            };
            return ok(put(&mut out.repeat, every), 2);
        }
        "on" | "by" | "w" | "we" | "na" | "do" if !next.is_empty() => {
            // ("w każdy wtorek", "w dni robocze")
            if next == "dni" && w.get(2).is_some_and(|x| x == "robocze") {
                return ok(put(&mut out.repeat, Every::Workdays), 3);
            }
            let had = *out;
            let n = part(&w[1..], out);
            let day = out.day.is_some() && had.day.is_none();
            if n == 0 || !(day || out.repeat != had.repeat) {
                *out = had;
                return 0;
            }
            out.sure = true;
            return n + 1;
        }
        "in" | "za" => {
            // ("in an hour", "za godzinę", "in 20 min", "za 3 dni")
            let (n, unit, used) = match next.parse::<i64>() {
                Ok(n) if (1..=999).contains(&n) => (n, w.get(2).map(String::as_str).unwrap_or(""), 3),
                _ if matches!(next, "a" | "an" | "one" | "jeden" | "jedną") => (1, w.get(2).map(String::as_str).unwrap_or(""), 3),
                _ if first == "za" => (1, next, 2),
                _ => return 0,
            };
            return match unit {
                "min" | "mins" | "minute" | "minutes" | "minut" | "minuty" | "minutę" => ok(put(&mut out.ahead, n), used),
                "h" | "hour" | "hours" | "godz" | "godzinę" | "godzine" | "godziny" | "godzin" => ok(put(&mut out.ahead, n * 60), used),
                "day" | "days" | "dzień" | "dni" => ok(put(&mut out.day, Day::In(n)), used),
                "week" | "weeks" | "tydzień" | "tygodnie" | "tygodni" => ok(put(&mut out.day, Day::In(n * 7)), used),
                _ => 0,
            };
        }
        "daily" | "codziennie" => return ok(put(&mut out.repeat, Every::Day), 1),
        "weekly" => return ok(put(&mut out.repeat, Every::Week), 1),
        "monthly" => return ok(put(&mut out.repeat, Every::Month), 1),
        "yearly" => return ok(put(&mut out.repeat, Every::Year), 1),
        "today" | "dziś" | "dzis" | "dzisiaj" => return ok(put(&mut out.day, Day::In(0)), 1),
        "tonight" | "wieczorem" => return ok(put(&mut out.min, EVENING), 1),
        "tomorrow" | "jutro" => return ok(put(&mut out.day, Day::In(1)), 1),
        "pojutrze" => return ok(put(&mut out.day, Day::In(2)), 1),
        _ => {}
    }
    if let Some(wd) = weekday(first) {
        return ok(put(&mut out.day, Day::Weekday(wd)), 1);
    }
    if let Some((d, n)) = date(w) {
        // (Its month named, or its year given: no price looks like that.)
        out.sure |= n == 2 || matches!(d, Day::Exact(_));
        return ok(put(&mut out.day, d), n);
    }
    if let Some((t, n)) = time(w, false) {
        return ok(put(&mut out.min, t), n);
    }
    0
}

/// "18:30", "9am", "9:30 pm"; a bare hour ("9") only where one is expected.
fn time(w: &[String], bare: bool) -> Option<(u32, usize)> {
    let s = w.first()?.as_str();
    let (s, half, mut n) = if let Some(x) = s.strip_suffix("am") {
        (x, Some(false), 1)
    } else if let Some(x) = s.strip_suffix("pm") {
        (x, Some(true), 1)
    } else {
        (s, None, 1)
    };
    let half = half.or_else(|| match w.get(1).map(String::as_str) {
        Some("am") => Some(false),
        Some("pm") => Some(true),
        _ => None,
    }.inspect(|_| n = 2));
    let digits = |x: &str| (!x.is_empty() && x.len() <= 2).then(|| x.parse::<u32>().ok()).flatten();
    let (h, m) = match s.split_once(':') {
        Some((h, m)) if m.len() == 2 => (digits(h)?, digits(m)?),
        Some(_) => return None,
        None if bare || half.is_some() => (digits(s)?, 0),
        None => return None,
    };
    let h = match half {
        Some(pm) if (1..=12).contains(&h) => h % 12 + if pm { 12 } else { 0 },
        Some(_) => return None,
        None => h,
    };
    Some((clock(h, m)?, n))
}

fn weekday(w: &str) -> Option<u32> {
    Some(match w {
        "monday" | "mon" | "poniedziałek" | "poniedzialek" => 0,
        "tuesday" | "tue" | "wtorek" => 1,
        "wednesday" | "wed" | "środa" | "środę" | "sroda" | "srode" => 2,
        "thursday" | "thu" | "czwartek" => 3,
        "friday" | "fri" | "piątek" | "piatek" => 4,
        "saturday" | "sat" | "sobota" | "sobotę" | "sobote" => 5,
        "sunday" | "sun" | "niedziela" | "niedzielę" | "niedziele" => 6,
        _ => return None,
    })
}

fn month(w: &str) -> Option<u32> {
    const NAMES: [[&str; 3]; 12] = [
        ["january", "jan", "stycznia"], ["february", "feb", "lutego"], ["march", "mar", "marca"], ["april", "apr", "kwietnia"],
        ["may", "may", "maja"], ["june", "jun", "czerwca"], ["july", "jul", "lipca"], ["august", "aug", "sierpnia"],
        ["september", "sep", "września"], ["october", "oct", "października"], ["november", "nov", "listopada"], ["december", "dec", "grudnia"],
    ];
    NAMES.iter().position(|n| n.contains(&w)).map(|i| i as u32 + 1)
}

/// "24.12", "24.12.2026", "2026-12-24", "24 December", "December 24".
fn date(w: &[String]) -> Option<(Day, usize)> {
    let s = w.first()?.as_str();
    let num = |x: &str| (!x.is_empty() && x.len() <= 4).then(|| x.parse::<u32>().ok()).flatten();
    if let Some(next) = w.get(1) {
        let pair = month(next).zip(num(s)).or_else(|| month(s).zip(num(next)));
        if let Some((m, d)) = pair.filter(|(m, d)| *d >= 1 && *d <= cal::days_in_month(2024, *m)) {
            return Some((Day::Date(m, d), 2));
        }
    }
    let p: Vec<Option<u32>> = s.split('-').map(num).collect();
    if let [Some(y), Some(m), Some(d)] = p[..] {
        return Some((Day::Exact(day_of(y as i32, m, d)?), 1));
    }
    let p: Vec<Option<u32>> = s.split('.').map(num).collect();
    match p[..] {
        [Some(d), Some(m), Some(y)] => Some((Day::Exact(day_of(y as i32, m, d)?), 1)),
        [Some(d), Some(m)] if (1..=12).contains(&m) && d >= 1 && d <= cal::days_in_month(2024, m) => Some((Day::Date(m, d), 1)),
        _ => None,
    }
}

/// The first time to come that `w` means.
fn resolve(w: When, now: i64) -> Option<(Due, Repeat)> {
    let today = now.div_euclid(1440);
    if let Some(m) = w.ahead {
        // (Minutes from now go with nothing else.)
        let at = now + m;
        return (w == When { ahead: w.ahead, ..Default::default() }).then_some((Due { day: at.div_euclid(1440), min: Some(at.rem_euclid(1440) as u32) }, Repeat::Never));
    }
    let to_come = |day: i64| Due { day, min: w.min }.at() > now;
    let (y, m, d) = cal::date(today);
    let day = match w.day {
        Some(Day::In(n)) => today + n,
        Some(Day::Exact(z)) => z,
        Some(Day::Weekday(wd)) => {
            let z = today + i64::from((wd + 7 - cal::weekday(y, m, d)) % 7);
            // (Its own name said on a Friday: this one while there is a time to it still to come.)
            if z == today && !(w.min.is_some() && to_come(z)) { z + 7 } else { z }
        }
        Some(Day::Date(mo, da)) => {
            let z = (y..y + 9).find_map(|y| day_of(y, mo, da).filter(|z| *z >= today))?;
            if z == today && w.min.is_some() && !to_come(z) { day_of(y + 1, mo, da)? } else { z }
        }
        None if w.repeat == Some(Every::Workdays) => (today..).find(|z| workday(*z) && to_come(*z))?,
        None => if to_come(today) { today } else { today + 1 },
    };
    let dom = cal::date(day).2;
    let repeat = match w.repeat {
        None => Repeat::Never,
        Some(Every::Day) => Repeat::Day,
        Some(Every::Workdays) => Repeat::Workdays,
        Some(Every::Week) => Repeat::Week,
        Some(Every::Month) => Repeat::Month(dom),
        Some(Every::Year) => Repeat::Year(dom),
    };
    Some((Due { day, min: w.min }, repeat))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Wednesday 23 December 2026, 19:30.
    fn now() -> i64 {
        cal::days(2026, 12, 23) * 1440 + 19 * 60 + 30
    }

    fn on(y: i32, m: u32, d: u32, t: Option<(u32, u32)>) -> Due {
        Due { day: cal::days(y, m, d), min: t.map(|(h, m)| h * 60 + m) }
    }

    #[test]
    fn lists_from_before_reminders_read_and_write_the_same() {
        let old = "0\tBuy milk\n1\tCall mom\nplain";
        let v = read(old);
        assert_eq!(v.len(), 3);
        assert!(v.iter().all(|t| t.due.is_none() && t.repeat == Repeat::Never));
        assert_eq!(write(&v), "0\tBuy milk\n1\tCall mom\n0\tplain");
    }

    #[test]
    fn a_task_keeps_when_it_is_due() {
        for (due, repeat, told) in [
            (on(2026, 12, 24, Some((9, 5))), Repeat::Never, false),
            (on(2027, 1, 31, None), Repeat::Month(31), true),
            (on(2028, 2, 29, Some((0, 0))), Repeat::Year(29), false),
            (on(2026, 12, 24, None), Repeat::Workdays, false),
        ] {
            let t = Task { done: false, text: "Pay\trent\n".into(), due: Some(due), repeat, told };
            let back = Task::read(&t.write());
            assert_eq!(back, Task { text: "Pay rent".into(), ..t });
        }
        // Damaged ends lose only the reminder.
        assert_eq!(Task::read("0\tPay rent\t2026-13-40\tmonth\t1"), Task::new("Pay rent"));
        assert_eq!(Task::read("0\tPay rent\tsoon"), Task::new("Pay rent"));
    }

    #[test]
    fn a_repeating_task_comes_back_once_checked() {
        let mut t = Task { text: "Bins".into(), due: Some(on(2026, 12, 1, Some((7, 30)))), repeat: Repeat::Week, told: true, ..Default::default() };
        assert!(t.check(now()));
        // (Three weeks late: the next Tuesday to come, not one long gone.)
        assert_eq!((t.done, t.told, t.due), (false, false, Some(on(2026, 12, 29, Some((7, 30))))));
        let mut once = Task::new("Once");
        assert!(!once.check(now()));
        assert!(once.done);
        assert!(!once.check(now()));
        assert!(!once.done);
    }

    #[test]
    fn repeats_keep_their_day() {
        let at = now();
        let r = Repeat::Month(31);
        let feb = r.after(on(2027, 1, 31, None), at);
        assert_eq!(feb, on(2027, 2, 28, None));
        assert_eq!(r.after(feb, at), on(2027, 3, 31, None));
        assert_eq!(Repeat::Year(29).after(on(2028, 2, 29, None), at), on(2029, 2, 28, None));
        assert_eq!(Repeat::Year(29).after(on(2031, 2, 28, None), at), on(2032, 2, 29, None));
        // From a Friday to the Monday.
        assert_eq!(Repeat::Workdays.after(on(2026, 12, 25, None), at), on(2026, 12, 28, None));
        // Done ahead of time: the one after, not the same again.
        assert_eq!(Repeat::Day.after(on(2026, 12, 25, None), at), on(2026, 12, 26, None));
    }

    #[test]
    fn late_and_reminding() {
        assert!(on(2026, 12, 23, Some((19, 30))).late(now()));
        assert!(!on(2026, 12, 23, None).late(now()));
        assert!(on(2026, 12, 22, None).late(now()));
        let mut t = Task { due: Some(on(2026, 12, 24, None)), ..Task::new("x") };
        assert_eq!(t.reminds(), Some(cal::days(2026, 12, 24) * 1440 + 540));
        t.told = true;
        assert_eq!(t.reminds(), None);
    }

    #[test]
    fn typed_times_are_understood() {
        let n = now();
        let never = Repeat::Never;
        for (typed, text, due, repeat) in [
            ("Call mom tomorrow 18:00", "Call mom", on(2026, 12, 24, Some((18, 0))), never),
            ("Call mom at 6pm tomorrow", "Call mom", on(2026, 12, 24, Some((18, 0))), never),
            ("Zadzwonić jutro o 18", "Zadzwonić", on(2026, 12, 24, Some((18, 0))), never),
            ("Kosze w każdy wtorek 7:30", "Kosze", on(2026, 12, 29, Some((7, 30))), Repeat::Week),
            ("Bins every Tuesday 7:30", "Bins", on(2026, 12, 29, Some((7, 30))), Repeat::Week),
            ("Tablets every day at 8", "Tablets", on(2026, 12, 24, Some((8, 0))), Repeat::Day),
            ("Tabletki codziennie 21:00", "Tabletki", on(2026, 12, 23, Some((21, 0))), Repeat::Day),
            ("Standup every weekday 9:15", "Standup", on(2026, 12, 24, Some((9, 15))), Repeat::Workdays),
            ("Pay rent 31.12 every month", "Pay rent", on(2026, 12, 31, None), Repeat::Month(31)),
            ("Gifts on 24.12", "Gifts", on(2026, 12, 24, None), never),
            ("Dentysta 7 stycznia 10:00", "Dentysta", on(2027, 1, 7, Some((10, 0))), never),
            ("Dentist Jan 7, 10:00", "Dentist", on(2027, 1, 7, Some((10, 0))), never),
            ("Report by Friday", "Report", on(2026, 12, 25, None), never),
            ("Movie Wednesday 21:00", "Movie", on(2026, 12, 23, Some((21, 0))), never),
            ("Movie Wednesday 18:00", "Movie", on(2026, 12, 30, Some((18, 0))), never),
            ("Oven in 20 min", "Oven", on(2026, 12, 23, Some((19, 50))), never),
            ("Pranie za godzinę", "Pranie", on(2026, 12, 23, Some((20, 30))), never),
            ("Late in 5 hours", "Late", on(2026, 12, 24, Some((0, 30))), never),
            ("Trip 2027-03-01", "Trip", on(2027, 3, 1, None), never),
            ("Film tonight", "Film", on(2026, 12, 23, Some((20, 0))), never),
            ("Wake up 6:30", "Wake up", on(2026, 12, 24, Some((6, 30))), never),
        ] {
            assert_eq!(split_when(typed, n), (text.to_string(), Some((due, repeat))), "{typed}");
        }
    }

    #[test]
    fn what_is_no_time_stays_in_the_task() {
        for typed in [
            "Buy milk", "Pay 10.12", "Room 101", "Watch 24", "Screen 16:9", "tomorrow", "18:00", "Read at", "Send in 3",
            "Look every where", "Score 25:70", "Do 5 things", "Version 2.0.1", "Kup mleko na", "Aim for 100",
        ] {
            assert_eq!(split_when(typed, now()), (typed.to_string(), None), "{typed}");
        }
        // Nothing but a time: that is the task.
        assert_eq!(split_when(", 9am", now()), (", 9am".to_string(), None));
    }
}
