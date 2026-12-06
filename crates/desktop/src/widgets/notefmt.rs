//! A note's text as kept: plain text with a few marks, so an old note (or one written in
//! Settings) is still a note. A line can start with "# " (a heading), "## " (a smaller one),
//! "- " (a bullet), "[ ] " or "[x] " (a check box); "**" around bold words, "*" around italic,
//! "~~" around struck-through; "\" before a mark makes it text. Nobody types these: the note's
//! text box shows them as formatting (see `edit.rs`) and writes them back.

use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Kind {
    #[default]
    Plain,
    H1,
    H2,
    Bullet,
    /// A check box, ticked or not.
    Check(bool),
}

/// Words in one style.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Run {
    pub text: String,
    pub b: bool,
    pub i: bool,
    pub s: bool,
}

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Line {
    pub kind: Kind,
    pub runs: Vec<Run>,
}

impl Line {
    pub fn text(&self) -> String {
        self.runs.iter().map(|r| r.text.as_str()).collect()
    }
}

/// The marks a line can start with.
fn marker(l: &str) -> Option<(Kind, usize)> {
    for (m, k) in [("## ", Kind::H2), ("# ", Kind::H1), ("- ", Kind::Bullet)] {
        if l.starts_with(m) {
            return Some((k, m.len()));
        }
    }
    let low = l.get(..3)?.to_ascii_lowercase();
    let done = match low.as_str() {
        "[ ]" => false,
        "[x]" => true,
        _ => return None,
    };
    match l[3..].chars().next() {
        None => Some((Kind::Check(done), 3)),
        Some(' ') => Some((Kind::Check(done), 4)),
        _ => None,
    }
}

/// A line's words and their styles.
fn inline(s: &str) -> Vec<Run> {
    let mut out: Vec<Run> = vec![];
    let mut cur = Run::default();
    let mut cs = s.chars().peekable();
    let flip = |cur: &mut Run, out: &mut Vec<Run>, f: fn(&mut Run)| {
        let mut next = Run { text: String::new(), ..cur.clone() };
        f(&mut next);
        if !cur.text.is_empty() {
            out.push(std::mem::take(cur));
        }
        *cur = next;
    };
    while let Some(c) = cs.next() {
        match c {
            '\\' if cs.peek().is_some() => cur.text.push(cs.next().unwrap_or('\\')),
            '*' if cs.peek() == Some(&'*') => {
                cs.next();
                flip(&mut cur, &mut out, |r| r.b = !r.b);
            }
            '*' => flip(&mut cur, &mut out, |r| r.i = !r.i),
            '~' if cs.peek() == Some(&'~') => {
                cs.next();
                flip(&mut cur, &mut out, |r| r.s = !r.s);
            }
            _ => cur.text.push(c),
        }
    }
    if !cur.text.is_empty() {
        out.push(cur);
    }
    out
}

/// A note's lines.
pub fn lines(src: &str) -> Vec<Line> {
    src.split('\n')
        .map(|raw| {
            let l = raw.strip_suffix('\r').unwrap_or(raw);
            let (kind, skip) = if l.starts_with('\\') { (Kind::Plain, 0) } else { marker(l).unwrap_or((Kind::Plain, 0)) };
            Line { kind, runs: inline(&l[skip..]) }
        })
        .collect()
}

/// Lines written as a note's text (`lines` reads it back the same).
pub fn markup(v: &[Line]) -> String {
    let mut out = String::new();
    for (n, l) in v.iter().enumerate() {
        if n > 0 {
            out.push('\n');
        }
        let text = l.text();
        match l.kind {
            Kind::H1 => out.push_str("# "),
            Kind::H2 => out.push_str("## "),
            Kind::Bullet => out.push_str("- "),
            Kind::Check(d) => out.push_str(if d { "[x] " } else { "[ ] " }),
            Kind::Plain => {}
        }
        // (Text that would read as a mark: escaped, after its style's marks.)
        let mut esc = l.kind == Kind::Plain && text.starts_with(['#', '-', '[']) && marker(&text).is_some();
        let (mut b, mut i, mut s) = (false, false, false);
        for r in l.runs.iter().filter(|r| !r.text.is_empty()) {
            if r.b != b {
                out.push_str("**");
                b = r.b;
            }
            if r.i != i {
                out.push('*');
                i = r.i;
            }
            if r.s != s {
                out.push_str("~~");
                s = r.s;
            }
            for c in r.text.chars() {
                if std::mem::take(&mut esc) || matches!(c, '\\' | '*' | '~') {
                    out.push('\\');
                }
                out.push(c);
            }
        }
        if s {
            out.push_str("~~");
        }
        if i {
            out.push('*');
        }
        if b {
            out.push_str("**");
        }
    }
    // (A check box with nothing after it keeps no trailing space.)
    out.split('\n').map(|l| if l == "[ ] " || l == "[x] " { l.trim_end() } else { l }).collect::<Vec<_>>().join("\n")
}

/// A check box in a note as shown: its line, where its room is in the shown text, whether
/// ticked, and its words. Places are UTF-16 units.
#[derive(Clone, Debug, PartialEq)]
pub struct Check {
    pub line: usize,
    pub at: u32,
    pub done: bool,
    pub text: Range<u32>,
}

/// A note as shown: its text, and where its headings (level 1 or 2), styled words and check
/// boxes are in it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Parsed {
    pub shown: String,
    pub heads: Vec<(Range<u32>, u8)>,
    pub bold: Vec<Range<u32>>,
    pub italic: Vec<Range<u32>>,
    pub strike: Vec<Range<u32>>,
    pub checks: Vec<Check>,
}

/// A check box's room in the shown text (an em space and an en space).
pub const BOX_ROOM: &str = "\u{2003}\u{2002}";
pub const BULLET: &str = "\u{2022}\u{2002}";

fn u16len(s: &str) -> u32 {
    s.encode_utf16().count() as u32
}

pub fn parse(src: &str) -> Parsed {
    let mut p = Parsed::default();
    let mut end = 0;
    for (n, l) in lines(src).into_iter().enumerate() {
        if n > 0 {
            p.shown.push('\n');
            end += 1;
        }
        let start = end;
        let prefix = match l.kind {
            Kind::Bullet => BULLET,
            Kind::Check(_) => BOX_ROOM,
            _ => "",
        };
        p.shown.push_str(prefix);
        end += u16len(prefix);
        let words = end;
        for r in &l.runs {
            let a = end;
            p.shown.push_str(&r.text);
            end += u16len(&r.text);
            for (on, v) in [(r.b, &mut p.bold), (r.i, &mut p.italic), (r.s, &mut p.strike)] {
                if on {
                    v.push(a..end);
                }
            }
        }
        match l.kind {
            Kind::H1 if end > start => p.heads.push((start..end, 1)),
            Kind::H2 if end > start => p.heads.push((start..end, 2)),
            Kind::Check(done) => p.checks.push(Check { line: n, at: start, done, text: words..end }),
            _ => {}
        }
    }
    p
}

/// A note as it reads, without its marks (bullets as "•", check boxes as ☐ and ☑).
pub fn plain(src: &str) -> String {
    lines(src)
        .iter()
        .map(|l| {
            let pre = match l.kind {
                Kind::Bullet => "\u{2022} ",
                Kind::Check(false) => "\u{2610} ",
                Kind::Check(true) => "\u{2611} ",
                _ => "",
            };
            format!("{pre}{}", l.text())
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The note's text with line `line`'s check box ticked or unticked.
pub fn toggle_line(src: &str, line: usize) -> String {
    let mut v = lines(src);
    match v.get_mut(line) {
        Some(Line { kind: Kind::Check(d), .. }) => *d = !*d,
        _ => return src.to_string(),
    }
    markup(&v)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(t: &str, b: bool, i: bool, s: bool) -> Run {
        Run { text: t.into(), b, i, s }
    }

    fn at(p: &Parsed, r: &Range<u32>) -> String {
        let u: Vec<u16> = p.shown.encode_utf16().collect();
        String::from_utf16_lossy(&u[r.start as usize..r.end as usize])
    }

    #[test]
    fn plain_text_stays() {
        let p = parse("Milk\nEggs and bread");
        assert_eq!(p.shown, "Milk\nEggs and bread");
        assert!(p.heads.is_empty() && p.bold.is_empty() && p.checks.is_empty());
        assert_eq!(markup(&lines("Milk\nEggs and bread")), "Milk\nEggs and bread");
    }

    #[test]
    fn lines_read() {
        let v = lines("# Shopping\r\n- milk\r\n[ ] eggs\r\n[x] **bread** *now* ~~no~~\r\n## Later");
        assert_eq!(v[0], Line { kind: Kind::H1, runs: vec![run("Shopping", false, false, false)] });
        assert_eq!(v[1].kind, Kind::Bullet);
        assert_eq!(v[2], Line { kind: Kind::Check(false), runs: vec![run("eggs", false, false, false)] });
        assert_eq!(v[3].kind, Kind::Check(true));
        assert_eq!(v[3].runs, vec![run("bread", true, false, false), run(" ", false, false, false), run("now", false, true, false), run(" ", false, false, false), run("no", false, false, true)]);
        assert_eq!(v[4].kind, Kind::H2);
    }

    #[test]
    fn shown() {
        let p = parse("# Shopping\n- milk\n[ ] eggs\n[x] **bread** now");
        assert_eq!(p.shown, format!("Shopping\n{BULLET}milk\n{BOX_ROOM}eggs\n{BOX_ROOM}bread now"));
        assert_eq!((at(&p, &p.heads[0].0), p.heads[0].1), ("Shopping".into(), 1));
        assert_eq!(p.bold.iter().map(|r| at(&p, r)).collect::<Vec<_>>(), vec!["bread"]);
        assert_eq!((p.checks[1].line, p.checks[1].done, at(&p, &p.checks[1].text)), (3, true, "bread now".into()));
        assert_eq!(at(&p, &(p.checks[0].at..p.checks[0].at + 2)), BOX_ROOM);
    }

    #[test]
    fn round_trip() {
        let v = vec![
            Line { kind: Kind::H1, runs: vec![run("Title *with* star", false, false, false)] },
            Line { kind: Kind::Plain, runs: vec![run("# not a heading", false, false, false)] },
            Line { kind: Kind::Plain, runs: vec![run("- x", true, false, false)] },
            Line { kind: Kind::Plain, runs: vec![run("[ ] y", false, true, true)] },
            Line { kind: Kind::Plain, runs: vec![run("a\\b ~ c", false, false, false), run("bold", true, false, false), run("both", true, true, false), run("struck", false, false, true)] },
            Line { kind: Kind::Check(false), runs: vec![] },
            Line { kind: Kind::Bullet, runs: vec![run("- dash", false, false, false)] },
            Line::default(),
        ];
        let m = markup(&v);
        let back = lines(&m);
        // (Runs of one style come back merged: compare their words and styles by letter.)
        let flat = |v: &[Line]| v.iter().map(|l| (l.kind, l.runs.iter().flat_map(|r| r.text.chars().map(move |c| (c, r.b, r.i, r.s))).collect::<Vec<_>>())).collect::<Vec<_>>();
        assert_eq!(flat(&back), flat(&v), "{m}");
        assert_eq!(markup(&back), m);
    }

    #[test]
    fn as_it_reads() {
        assert_eq!(plain("# Shop\n- **milk**\n[x] eggs\n\\*star"), "Shop\n\u{2022} milk\n\u{2611} eggs\n*star");
    }

    #[test]
    fn ticking_one_line() {
        let src = "# List\n[ ] one\n[X] two\nthree [ ]";
        assert_eq!(toggle_line(src, 1), "# List\n[x] one\n[x] two\nthree [ ]");
        assert_eq!(toggle_line(src, 2), "# List\n[ ] one\n[ ] two\nthree [ ]");
        assert_eq!(toggle_line(src, 3), src);
        assert_eq!(toggle_line(src, 9), src);
        assert_eq!(toggle_line("[ ]", 0), "[x]");
    }
}
