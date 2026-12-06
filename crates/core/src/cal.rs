//! Calendar arithmetic for the calendar widget: days, weekdays, month grids, Easter and the
//! holidays of a country. Proleptic Gregorian, no time zones (the app passes today's local date).

/// Days since 1970-01-01 (negative before it).
pub fn days(y: i32, m: u32, d: u32) -> i64 {
    // (Howard Hinnant's days_from_civil.)
    let y = if m <= 2 { y as i64 - 1 } else { y as i64 };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// The date `z` days after 1970-01-01.
pub fn date(z: i64) -> (i32, u32, u32) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = (yoe + era * 400 + if m <= 2 { 1 } else { 0 }) as i32;
    (y, m, d)
}

/// 0 = Monday … 6 = Sunday.
pub fn weekday(y: i32, m: u32, d: u32) -> u32 {
    (days(y, m, d) + 3).rem_euclid(7) as u32
}

pub fn days_in_month(y: i32, m: u32) -> u32 {
    match m {
        2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// The month before / after (`by` months on, negative back).
pub fn add_months(y: i32, m: u32, by: i32) -> (i32, u32) {
    let i = y * 12 + m as i32 - 1 + by;
    (i.div_euclid(12), i.rem_euclid(12) as u32 + 1)
}

/// The first day a 6-week month grid shows (the week the 1st is in, starting on Monday, or on
/// Sunday with `sunday_first`), as days since 1970.
pub fn grid_start(y: i32, m: u32, sunday_first: bool) -> i64 {
    let first = days(y, m, 1);
    let wd = weekday(y, m, 1) as i64; // 0 = Monday
    let back = if sunday_first { (wd + 1) % 7 } else { wd };
    first - back
}

/// The ISO 8601 week number of a day (weeks start on Monday; week 1 holds the year's first
/// Thursday).
pub fn iso_week(z: i64) -> u32 {
    let (y, m, d) = date(z);
    let thursday = z + 3 - weekday(y, m, d) as i64;
    ((thursday - days(date(thursday).0, 1, 1)) / 7 + 1) as u32
}

/// Easter Sunday (anonymous Gregorian algorithm).
pub fn easter(y: i32) -> (u32, u32) {
    let a = y % 19;
    let b = y / 100;
    let c = y % 100;
    let d = b / 4;
    let e = b % 4;
    let f = (b + 8) / 25;
    let g = (b - f + 1) / 3;
    let h = (19 * a + b - d - g + 15) % 30;
    let i = c / 4;
    let k = c % 4;
    let l = (32 + 2 * e + 2 * i - h - k) % 7;
    let m = (a + 11 * h + 22 * l) / 451;
    let month = (h + l - 7 * m + 114) / 31;
    let day = (h + l - 7 * m + 114) % 31 + 1;
    (month as u32, day as u32)
}

/// The `n`th weekday `wd` (0 = Monday) of a month (1st, 2nd …).
pub fn nth_weekday(y: i32, m: u32, wd: u32, n: u32) -> u32 {
    let w1 = weekday(y, m, 1);
    1 + (wd + 7 - w1) % 7 + 7 * (n - 1)
}

/// The last weekday `wd` of a month.
pub fn last_weekday(y: i32, m: u32, wd: u32) -> u32 {
    let last = days_in_month(y, m);
    last - (weekday(y, m, last) + 7 - wd) % 7
}

/// A holiday on the calendar: `day_off` = a public holiday (drawn in red), else a day people keep
/// (Mother's Day, Halloween).
#[derive(Clone, Debug, PartialEq)]
pub struct Holiday {
    pub m: u32,
    pub d: u32,
    pub name: &'static str,
    pub day_off: bool,
}

/// The holidays of `country` ("PL", "US"; "none": none; any other: the few most places keep) in
/// year `y`, named in Polish with `pl` (cached by `(country, y, pl)`).
pub fn holidays_slice(country: &str, y: i32, pl: bool) -> std::sync::Arc<[Holiday]> {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<(String, i32, bool), Arc<[Holiday]>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let key = (country.to_string(), y, pl);
    if let Some(v) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return Arc::clone(v);
    }
    let v: Arc<[Holiday]> = compute_holidays(country, y, pl).into();
    let mut g = cache.lock().unwrap_or_else(|e| e.into_inner());
    if g.len() >= 32 {
        g.clear();
    }
    g.insert(key, Arc::clone(&v));
    v
}

/// The holidays of `country` ("PL", "US"; "none": none; any other: the few most places keep) in
/// year `y`, named in Polish with `pl`.
pub fn holidays(country: &str, y: i32, pl: bool) -> Vec<Holiday> {
    holidays_slice(country, y, pl).to_vec()
}

fn compute_holidays(country: &str, y: i32, pl: bool) -> Vec<Holiday> {
    let (em, ed) = easter(y);
    let e = days(y, em, ed);
    let rel = |off: i64| {
        let (_, m, d) = date(e + off);
        (m, d)
    };
    let mut v = vec![];
    let mut add = |(m, d): (u32, u32), name_pl: &'static str, name_en: &'static str, day_off: bool| {
        v.push(Holiday { m, d, name: if pl { name_pl } else { name_en }, day_off });
    };
    match country {
        "none" => {}
        "PL" => {
            add((1, 1), "Nowy Rok", "New Year's Day", true);
            add((1, 6), "Trzech Króli", "Epiphany", true);
            add((2, 14), "Walentynki", "Valentine's Day", false);
            add(rel(-52), "Tłusty czwartek", "Fat Thursday", false);
            add(rel(0), "Wielkanoc", "Easter Sunday", true);
            add(rel(1), "Poniedziałek Wielkanocny", "Easter Monday", true);
            add((5, 1), "Święto Pracy", "Labour Day", true);
            add((5, 3), "Święto Konstytucji 3 Maja", "Constitution Day", true);
            add((5, 26), "Dzień Matki", "Mother's Day", false);
            add(rel(49), "Zielone Świątki", "Pentecost", true);
            add((6, 1), "Dzień Dziecka", "Children's Day", false);
            add(rel(60), "Boże Ciało", "Corpus Christi", true);
            add((6, 23), "Dzień Ojca", "Father's Day", false);
            add((8, 15), "Wniebowzięcie NMP", "Assumption Day", true);
            add((11, 1), "Wszystkich Świętych", "All Saints' Day", true);
            add((11, 11), "Święto Niepodległości", "Independence Day", true);
            add((11, 30), "Andrzejki", "St Andrew's Eve", false);
            add((12, 6), "Mikołajki", "St Nicholas Day", false);
            // (A day off since 2025.)
            add((12, 24), "Wigilia", "Christmas Eve", y >= 2025);
            add((12, 25), "Boże Narodzenie", "Christmas Day", true);
            add((12, 26), "Drugi dzień Świąt", "St Stephen's Day", true);
            add((12, 31), "Sylwester", "New Year's Eve", false);
        }
        "US" => {
            add((1, 1), "Nowy Rok", "New Year's Day", true);
            add((1, nth_weekday(y, 1, 0, 3)), "Dzień Martina Luthera Kinga", "Martin Luther King Jr. Day", true);
            add((2, 14), "Walentynki", "Valentine's Day", false);
            add((2, nth_weekday(y, 2, 0, 3)), "Dzień Prezydentów", "Presidents' Day", true);
            add((3, 17), "Dzień Świętego Patryka", "St. Patrick's Day", false);
            add(rel(0), "Wielkanoc", "Easter", false);
            add((5, nth_weekday(y, 5, 6, 2)), "Dzień Matki", "Mother's Day", false);
            add((5, last_weekday(y, 5, 0)), "Memorial Day", "Memorial Day", true);
            add((6, nth_weekday(y, 6, 6, 3)), "Dzień Ojca", "Father's Day", false);
            add((6, 19), "Juneteenth", "Juneteenth", true);
            add((7, 4), "Dzień Niepodległości", "Independence Day", true);
            add((9, nth_weekday(y, 9, 0, 1)), "Labor Day", "Labor Day", true);
            add((10, nth_weekday(y, 10, 0, 2)), "Dzień Kolumba", "Columbus Day", true);
            add((10, 31), "Halloween", "Halloween", false);
            add((11, 11), "Dzień Weteranów", "Veterans Day", true);
            add((11, nth_weekday(y, 11, 3, 4)), "Święto Dziękczynienia", "Thanksgiving", true);
            add((12, 24), "Wigilia", "Christmas Eve", false);
            add((12, 25), "Boże Narodzenie", "Christmas Day", true);
            add((12, 31), "Sylwester", "New Year's Eve", false);
        }
        _ => {
            add((1, 1), "Nowy Rok", "New Year's Day", true);
            add(rel(0), "Wielkanoc", "Easter", true);
            add((12, 25), "Boże Narodzenie", "Christmas Day", true);
            add((12, 31), "Sylwester", "New Year's Eve", false);
        }
    }
    v.sort_by_key(|h| (h.m, h.d));
    v
}

/// "YYYY-MM-DD" → (y, m, d), if it is a real day.
pub fn parse_date(s: &str) -> Option<(i32, u32, u32)> {
    let mut it = s.split('-');
    let y = it.next()?.parse().ok()?;
    let m = it.next()?.parse().ok()?;
    let d = it.next()?.parse().ok()?;
    (it.next().is_none() && (1..=12).contains(&m) && d >= 1 && d <= days_in_month(y, m)).then_some((y, m, d))
}

pub fn fmt_date(y: i32, m: u32, d: u32) -> String {
    format!("{y:04}-{m:02}-{d:02}")
}

/// What was typed for a new event: an optional time first ("18:30 Dinner", "9 Dentist"), then
/// the title. Returns ("HH:MM" or "", title).
pub fn parse_event(s: &str) -> (String, String) {
    let s = s.trim();
    let (first, rest) = s.split_once(char::is_whitespace).unwrap_or((s, ""));
    let rest = rest.trim();
    if !rest.is_empty() {
        let (h, m) = match first.split_once([':', '.']) {
            Some((h, m)) => (h, m),
            None => (first, "00"),
        };
        if let (Ok(h), Ok(m)) = (h.parse::<u32>(), m.parse::<u32>()) {
            if h < 24 && m < 60 && (1..=2).contains(&first.split([':', '.']).next().unwrap_or("").len()) {
                return (format!("{h:02}:{m:02}"), rest.to_string());
            }
        }
    }
    (String::new(), s.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_weekdays() {
        assert_eq!(days(1970, 1, 1), 0);
        for z in [-800_000i64, -1, 0, 1, 19_000, 20_418, 60_000] {
            let (y, m, d) = date(z);
            assert_eq!(days(y, m, d), z);
        }
        assert_eq!(weekday(2026, 11, 26), 3); // a Thursday
        assert_eq!(weekday(2024, 2, 29), 3);
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(2100, 2), 28);
        assert_eq!(add_months(2026, 12, 1), (2027, 1));
        assert_eq!(add_months(2026, 1, -1), (2025, 12));
    }

    #[test]
    fn grid_starts_on_the_week_of_the_first() {
        // November 2026 starts on a Sunday.
        assert_eq!(date(grid_start(2026, 11, false)), (2026, 10, 26));
        assert_eq!(date(grid_start(2026, 11, true)), (2026, 11, 1));
    }

    #[test]
    fn movable_holidays() {
        assert_eq!(easter(2024), (3, 31));
        assert_eq!(easter(2025), (4, 20));
        assert_eq!(easter(2026), (4, 5));
        assert_eq!(nth_weekday(2026, 11, 3, 4), 26); // Thanksgiving 2026
        assert_eq!(last_weekday(2026, 5, 0), 25); // Memorial Day 2026
        let us = holidays("US", 2026, false);
        assert!(us.iter().any(|h| h.name == "Thanksgiving" && (h.m, h.d) == (11, 26)));
        let pl = holidays("PL", 2026, true);
        assert!(pl.iter().any(|h| h.name == "Boże Ciało" && (h.m, h.d) == (6, 4)));
        assert!(pl.iter().any(|h| h.name == "Wigilia" && h.day_off));
        assert!(holidays("none", 2026, false).is_empty());
    }

    #[test]
    fn iso_weeks() {
        assert_eq!(iso_week(days(2026, 1, 1)), 1); // a Thursday
        assert_eq!(iso_week(days(2027, 1, 1)), 53); // a Friday: 2026's last week
        assert_eq!(iso_week(days(2024, 12, 30)), 1); // a Monday: 2025's first week
        assert_eq!(iso_week(days(2026, 11, 27)), 48);
    }

    #[test]
    fn typed_events() {
        assert_eq!(parse_event("18:30 Dinner"), ("18:30".into(), "Dinner".into()));
        assert_eq!(parse_event("9 Dentist"), ("09:00".into(), "Dentist".into()));
        assert_eq!(parse_event("Birthday party"), ("".into(), "Birthday party".into()));
        assert_eq!(parse_event("2026 plans"), ("".into(), "2026 plans".into()));
        assert_eq!(parse_date("2026-02-29"), None);
        assert_eq!(parse_date("2028-02-29"), Some((2028, 2, 29)));
    }
}
