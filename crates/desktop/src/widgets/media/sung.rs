//! Words timed one by one: each line lights up from its first letter to its last as it is sung.
//! Read from lrc.red's TTML and from NetEase's own format, and laid beside the lines timed for the
//! very recording that plays: another cut of the song, or another text, is not used.

use super::lyrics::{Line, Lines, BREAK};
use std::sync::Arc;

/// A word (or a part of one): when it is sung (ms), and which of its line's letters it is (UTF-16).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Word {
    pub at: i64,
    pub until: i64,
    pub from: u32,
    pub to: u32,
}

/// How a line is sung.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sing {
    /// (None: a pause, or a line timed only as a whole.)
    pub words: Vec<Word>,
    /// What others sing behind it.
    pub back: Option<(String, Vec<Word>)>,
}

impl Sing {
    /// When its last word is over.
    pub fn over(&self) -> Option<i64> {
        self.words.iter().chain(self.back.iter().flat_map(|b| &b.1)).map(|w| w.until).max()
    }
}

/// Lines, and how each is sung.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sung {
    pub lines: Lines,
    pub sings: Arc<Vec<Sing>>,
}

/// No song is longer: a number past it is none.
const LONGEST: i64 = 24 * 3_600_000;

/// A line put together from its pieces.
#[derive(Default)]
struct Build {
    text: String,
    n: u32,
    words: Vec<Word>,
}

impl Build {
    /// `piece` comes next, sung `when` (from, until).
    fn push(&mut self, piece: &str, when: Option<(i64, i64)>) {
        let (mut from, mut to) = (None, 0);
        for c in piece.chars() {
            if !c.is_whitespace() {
                from = from.or(Some(self.n));
                self.text.push(c);
                self.n += c.len_utf16() as u32;
                to = self.n;
            } else if !self.text.is_empty() && !self.text.ends_with(' ') {
                self.text.push(' ');
                self.n += 1;
            }
        }
        if let (Some(from), Some((at, until))) = (from, when) {
            // (Never back in time, whatever the file says.)
            let at = at.max(self.words.last().map_or(0, |w| w.at));
            self.words.push(Word { at, until: until.max(at), from, to });
        }
    }

    fn done(mut self) -> (String, Vec<Word>) {
        self.text.truncate(self.text.trim_end().len());
        let gone = apart(&self.text);
        if !gone.is_empty() {
            self.text = without(&self.text, &gone);
            for w in &mut self.words {
                let before = |n: u32| gone.iter().filter(|g| **g < n).count() as u32;
                (w.from, w.to) = (w.from - before(w.from), w.to - before(w.to));
            }
        }
        (self.text, self.words)
    }
}

/// The spaces around an apostrophe that a library timed as a word of its own ("Winter ' s", "don 't",
/// "rock ' n ' roll"), as places in the text (UTF-16). A quotation's marks keep theirs.
fn apart(text: &str) -> Vec<u32> {
    let c: Vec<char> = text.chars().collect();
    let mut gone = vec![];
    for i in (0..c.len()).filter(|i| matches!(c[*i], '\'' | '\u{2019}' | '\u{FF07}')) {
        let next = i + 1 + usize::from(c.get(i + 1) == Some(&' '));
        let end = (next..c.len()).find(|j| !c[*j].is_alphabetic()).unwrap_or(c.len());
        let tail: String = c[next.min(end)..end].iter().collect::<String>().to_lowercase();
        let short = matches!(tail.as_str(), "s" | "t" | "re" | "ve" | "ll" | "d" | "m");
        let and = tail == "n" && matches!(c.get(end + usize::from(c.get(end) == Some(&' '))), Some('\'' | '\u{2019}' | '\u{FF07}'));
        let clipped = matches!(tail.as_str(), "til" | "cause" | "em" | "bout" | "round" | "cuz");
        // (Behind a word only: a line can begin with one.)
        let spaced = i > 1 && c[i - 1] == ' ' && c[i - 2].is_alphabetic();
        if short && spaced {
            gone.push(i - 1);
        }
        if (short && (spaced || i > 0 && c[i - 1].is_alphabetic()) || and || clipped) && next == i + 2 {
            gone.push(i + 1);
        }
        if and && c.get(end) == Some(&' ') {
            gone.push(end);
        }
    }
    let at = |i: usize| c[..i].iter().map(|x| x.len_utf16() as u32).sum();
    gone.into_iter().map(at).collect()
}

fn without(text: &str, gone: &[u32]) -> String {
    let mut n = 0;
    text.chars().filter(|c| { let at = n; n += c.len_utf16() as u32; !gone.contains(&at) }).collect()
}

/// Some files have the backslash before a quote that whoever wrote them down needed: "\'til".
fn quotes(s: &str) -> std::borrow::Cow<'_, str> {
    if s.contains('\\') { s.replace(r"\'", "'").replace(r#"\""#, "\"").into() } else { s.into() }
}

/// A line of words as it is written, its apostrophes where they belong.
pub fn written(text: &str) -> String {
    let text = &*quotes(text);
    without(text, &apart(text))
}

/// Lines in the order they are sung, with a pause where nothing is for a while. Each: when it
/// begins and ends, its text, how it is sung.
fn in_order(mut all: Vec<(i64, i64, String, Sing)>) -> Sung {
    all.sort_by_key(|l| l.0);
    let (mut lines, mut sings): (Vec<Line>, Vec<Sing>) = (vec![], vec![]);
    let mut over = 0;
    for (at, until, text, sing) in all {
        if at - over >= BREAK {
            lines.push((over, String::new()));
            sings.push(Sing::default());
        }
        over = over.max(until);
        lines.push((at, text));
        sings.push(sing);
    }
    Sung { lines: Arc::new(lines), sings: Arc::new(sings) }
}

/// "(1200,300,0)rest" or "[1200,300]rest": the first two numbers and the rest.
fn stamp(s: &str, open: char, close: char) -> Option<(i64, i64, &str)> {
    let (inside, rest) = s.strip_prefix(open)?.split_once(close)?;
    let mut n = inside.split(',').map(|x| x.parse::<i64>().ok().filter(|v| (0..=LONGEST).contains(v)));
    let (at, long) = (n.next()??, n.next()??);
    n.all(|x| x.is_some()).then_some((at, long, rest))
}

/// Where the next word's stamp begins in `s` (a bracket in the text is none).
fn next_word(s: &str) -> usize {
    s.match_indices('(').map(|(i, _)| i).find(|i| stamp(&s[*i..], '(', ')').is_some()).unwrap_or(s.len())
}

/// NetEase's: lines of "[start,length](start,length,0)word (start,length,0)word".
/// `credit`: a line that only says who wrote it.
pub fn netease(text: &str, credit: &dyn Fn(&str) -> bool) -> Sung {
    let text = &*quotes(text);
    let line = |l: &str| {
        let (start, _, mut rest) = stamp(l.trim(), '[', ']')?;
        let mut b = Build::default();
        while let Some((at, long, after)) = stamp(rest, '(', ')') {
            let (piece, more) = after.split_at(next_word(after));
            b.push(piece, Some((at, at + long)));
            rest = more;
        }
        let (text, words) = b.done();
        let (first, last) = (words.first()?.at, words.iter().map(|w| w.until).max()?);
        (!credit(&text)).then(|| (start.min(first), last, text, Sing { words, back: None }))
    };
    in_order(text.lines().filter_map(line).collect())
}

/// "8.635", "1:02.5", "1:01:02.5" or "8.6s", ms.
fn clock(s: &str) -> Option<i64> {
    let mut sum = 0.0f64;
    for part in s.trim().trim_end_matches('s').split(':') {
        sum = sum * 60.0 + part.parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0)?;
    }
    let ms = (sum * 1000.0).round();
    (ms <= LONGEST as f64).then_some(ms as i64)
}

fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let at = tag.match_indices(name).map(|(i, _)| i).find(|i| tag[..*i].ends_with(char::is_whitespace) && tag[i + name.len()..].starts_with('='))?;
    let v = &tag[at + name.len() + 1..];
    let quote = v.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    v[1..].split_once(quote).map(|x| x.0)
}

fn plain(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest.find(';').filter(|e| *e <= 10);
        let c = end.and_then(|e| match &rest[1..e] {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            n => n.strip_prefix('#').and_then(|n| n.strip_prefix(['x', 'X']).map_or_else(|| n.parse().ok(), |h| u32::from_str_radix(h, 16).ok())).and_then(char::from_u32),
        });
        match (c, end) {
            (Some(c), Some(e)) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}

/// TTML, as lrc.red has it: a paragraph a line, a span a word (or a part of one), and a span
/// around what others sing behind it.
pub fn ttml(s: &str) -> Sung {
    let s = &*quotes(s);
    #[derive(Clone, Copy, PartialEq)]
    enum Who {
        Main,
        Back,
        /// A translation, a transcription.
        Other,
    }
    let when = |tag: &str| {
        let at = clock(attr(tag, "begin")?)?;
        Some((at, attr(tag, "end").and_then(clock).unwrap_or(at).max(at)))
    };
    let mut all = vec![];
    let mut line: Option<((i64, i64), Build, Build)> = None;
    let mut spans: Vec<(Option<(i64, i64)>, Who)> = vec![];
    let mut rest = s;
    while let Some(i) = rest.find('<') {
        if let Some((_, main, back)) = &mut line {
            let (time, who) = spans.last().copied().unwrap_or((None, Who::Main));
            match who {
                Who::Main => main.push(&plain(&rest[..i]), time),
                Who::Back => back.push(&plain(&rest[..i]), time),
                Who::Other => {}
            }
        }
        rest = &rest[i + 1..];
        let Some(end) = rest.find('>') else { break };
        let tag = &rest[..end];
        rest = &rest[end + 1..];
        match tag.split(|c: char| c.is_whitespace()).next().unwrap_or("") {
            "p" if !tag.ends_with('/') => {
                spans.clear();
                line = when(tag).map(|t| (t, Build::default(), Build::default()));
            }
            "/p" => {
                let Some(((at, until), main, back)) = line.take() else { continue };
                let (mut text, mut words) = main.done();
                let mut back = Some(back.done()).filter(|b| !b.0.is_empty());
                if text.is_empty() {
                    // (Only the others sing.)
                    (text, words) = back.take().unwrap_or_default();
                }
                if !text.is_empty() {
                    let sing = Sing { words, back };
                    let at = sing.words.first().map_or(at, |w| at.min(w.at));
                    all.push((at, sing.over().unwrap_or(until), text, sing));
                }
            }
            "span" if !tag.ends_with('/') => {
                let outer = spans.last().map_or(Who::Main, |s| s.1);
                let who = match attr(tag, "ttm:role") {
                    Some("x-bg") => Who::Back,
                    Some(_) => Who::Other,
                    None => outer,
                };
                spans.push((when(tag), who));
            }
            "/span" => {
                spans.pop();
            }
            _ => {}
        }
    }
    in_order(all)
}

/// Letters and digits only, small: how two libraries' texts are compared.
fn letters(s: &str) -> impl Iterator<Item = char> + '_ {
    s.chars().flat_map(char::to_lowercase).filter(|c| c.is_alphanumeric())
}

/// Two files whose times are this near each other (ms) say the same: a tenth of a second or two is each
/// library's own way of hearing it.
pub const NEAR: i64 = 250;

/// How much later than `known` a file has the same lines (ms): `all` its letters, each with its time where it is
/// known. None: it is another text, or another cut of the song.
fn later(all: &[(char, Option<i64>)], known: &[Line]) -> Option<i64> {
    // Where each known line begins among them, the nearest place in time.
    let (mut off, mut asked) = (vec![], 0);
    for (at, line) in known.iter().filter(|l| !l.1.is_empty()) {
        let head: Vec<char> = letters(line).take(12).collect();
        if head.len() < 4 {
            continue;
        }
        asked += 1;
        let found = all.windows(head.len()).filter_map(|w| Some((w, w[0].1? - at))).filter(|(w, d)| d.abs() <= 3_000 && w.iter().zip(&head).all(|(a, b)| a.0 == *b));
        off.extend(found.map(|f| f.1).min_by_key(|d| d.abs()));
    }
    if off.len() < 4 || off.len() * 2 < asked {
        return None;
    }
    off.sort_unstable();
    let by = off[off.len() / 2];
    let near = off.iter().filter(|d| (**d - by).abs() <= 600).count();
    (near * 10 >= off.len() * 7).then_some(by)
}

/// `later` for a file that knows only when its lines begin.
pub fn lines_later(lines: &[Line], known: &[Line]) -> Option<i64> {
    let all: Vec<_> = lines.iter().flat_map(|l| letters(&l.1).enumerate().map(|(i, c)| (c, (i == 0).then_some(l.0)))).collect();
    later(&all, known)
}

impl Sung {
    /// How much later than `known` these words come (ms); None: another text, or another cut of the song.
    pub fn later(&self, known: &[Line]) -> Option<i64> {
        let mut all = vec![];
        for (line, sing) in self.lines.iter().zip(self.sings.iter()) {
            let text: Vec<u16> = line.1.encode_utf16().collect();
            for w in &sing.words {
                let word = String::from_utf16_lossy(&text[w.from as usize..w.to as usize]);
                all.extend(letters(&word).map(|c| (c, Some(w.at))));
            }
        }
        later(&all, known)
    }

    /// The same words, `by` ms earlier.
    pub fn earlier(self, by: i64) -> Sung {
        let moved = |v: &[Word]| v.iter().map(|w| Word { at: (w.at - by).max(0), until: (w.until - by).max(0), ..*w }).collect::<Vec<_>>();
        Sung {
            lines: Arc::new(self.lines.iter().map(|l| ((l.0 - by).max(0), l.1.clone())).collect()),
            sings: Arc::new(self.sings.iter().map(|s| Sing { words: moved(&s.words), back: s.back.as_ref().map(|b| (b.0.clone(), moved(&b.1))) }).collect()),
        }
    }
}

/// The word of a line sung at `pos`: which (None: not begun), and how much of it (0…1).
pub fn reached(words: &[Word], pos: i64) -> Option<(usize, f32)> {
    let i = words.partition_point(|w| w.at <= pos).checked_sub(1)?;
    let w = words[i];
    Some((i, if pos >= w.until { 1.0 } else { (pos - w.at) as f32 / (w.until - w.at) as f32 }))
}

/// Whether a line is written from right to left: it lights up as a whole.
pub fn right_to_left(s: &str) -> bool {
    s.chars().any(|c| matches!(c, '\u{0590}'..='\u{08FF}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quote_has_no_backslash_before_it() {
        assert_eq!(written(r#"wait \'til I get my \"money\" right"#), "wait 'til I get my \"money\" right");
        assert_eq!(written(r"AC\DC"), r"AC\DC");
    }

    #[test]
    fn apostrophes_have_no_room_around_them() {
        for (from, to) in [("Winter ' s cityside", "Winter's cityside"), ("I don 't know", "I don't know"), ("we\u{2019} ll see", "we\u{2019}ll see"),
            ("rock ' n ' roll", "rock 'n' roll"), ("' cause I said", "'cause I said"), ("She said 'so' twice", "She said 'so' twice"), ("a 'sweet' one", "a 'sweet' one"), ("it's fine", "it's fine")] {
            assert_eq!(written(from), to);
        }
        let s = netease("[0,900](0,300,0)Winter (300,100,0)' (400,100,0)s (500,400,0)cityside", &|_| false);
        assert_eq!(s.lines[0].1, "Winter's cityside");
        let at: Vec<_> = s.sings[0].words.iter().map(|w| (w.from, w.to)).collect();
        assert_eq!(at, [(0, 6), (6, 7), (7, 8), (9, 17)]);
    }

    fn lines(s: &Sung) -> Vec<(i64, &str)> {
        s.lines.iter().map(|l| (l.0, l.1.as_str())).collect()
    }

    /// Made-up words: a line every 4 s, each word half a second.
    fn song(shift: i64) -> String {
        (0..8)
            .map(|i| {
                let t = 10_000 + i * 4_000 + shift;
                format!("[{t},2000]({t},500,0)Line ({},500,0)number ({},500,0)of{} ({},400,0)boxes\n", t + 500, t + 1_000, "abcdefgh".as_bytes()[i as usize] as char, t + 1_500)
            })
            .collect()
    }

    #[test]
    fn words_know_when_and_where_they_are() {
        let s = netease("{\"t\":0,\"c\":[]}\n[1000,900](1000,300,0)Żółć (1300,200,0)(ooh) (1500,400,0)x\nno\n[500,100](500,100,0)first", &|_| false);
        assert_eq!(lines(&s), [(500, "first"), (1_000, "Żółć (ooh) x")]);
        let w = |at, until, from, to| Word { at, until, from, to };
        assert_eq!(s.sings[1].words, [w(1_000, 1_300, 0, 4), w(1_300, 1_500, 5, 10), w(1_500, 1_900, 11, 12)]);
        // Nonsense: no line, or a word that ends where it begins.
        for bad in ["", "[1,2]", "[a,b](1,2,0)x", "[1,2](99999999999999999999,1,0)x", "[1,2](1,-5,0)x"] {
            assert!(netease(bad, &|_| false).lines.is_empty(), "{bad}");
        }
        assert!(netease("[1,2](1,2,0)Words by X", &|l| l.starts_with("Words by")).lines.is_empty());
    }

    #[test]
    fn a_ttml_line_knows_its_words_and_who_sings_behind() {
        let s = ttml(concat!(
            r#"<tt><head><songwriter>No One</songwriter></head><body dur="0:20"><div begin="1.0"><p begin="1.000" end="2.5" ttm:agent="v1">"#,
            r#"<span begin="1.0" end="1.25">Pa</span><span begin="1.25" end="1.5">per</span> <span begin="1.5" end="2">box&amp;es</span>"#,
            r#"<span ttm:role="x-bg"><span begin="2.0" end="2.2">(ooh</span> <span begin="2.2" end="2.5">ooh)</span></span>"#,
            r#"<span ttm:role="x-translation" xml:lang="pl">Pudełka</span></p>"#,
            "\n<p begin=\"0:03\" end='0:04'>A line of its own</p><p begin='1:00:00' end='x'/><p begin='no'>lost</p></div></body></tt>"
        ));
        assert_eq!(lines(&s), [(1_000, "Paper box&es"), (3_000, "A line of its own")]);
        let w = |at, until, from, to| Word { at, until, from, to };
        assert_eq!(s.sings[0].words, [w(1_000, 1_250, 0, 2), w(1_250, 1_500, 2, 5), w(1_500, 2_000, 6, 12)]);
        assert_eq!(s.sings[0].back, Some(("(ooh ooh)".to_string(), vec![w(2_000, 2_200, 0, 4), w(2_200, 2_500, 5, 9)])));
        assert_eq!((s.sings[0].over(), s.sings[1].words.len()), (Some(2_500), 0));
        // Cut short, or no such file at all.
        for bad in ["", "<p begin=\"1\"", "<p begin='1' end='2'><span begin='1'>x", "</p></span><p>", "a < b", "<p begin='1e300'>x</p>"] {
            assert!(ttml(bad).lines.is_empty(), "{bad}");
        }
        assert_eq!(plain("a&lt;&#x41;&#66;&nope;&"), "a<AB&nope;&");
    }

    #[test]
    fn a_pause_is_where_nothing_is_sung() {
        let s = netease("[9000,500](9000,500,0)a\n[12000,500](12000,500,0)b\n[20000,1](20000,1,0)c", &|_| false);
        assert_eq!(lines(&s), [(0, ""), (9_000, "a"), (12_000, "b"), (12_500, ""), (20_000, "c")]);
        assert!(s.sings[0].words.is_empty() && s.sings[3].words.is_empty());
    }

    #[test]
    fn a_word_lights_up_as_it_is_sung() {
        let s = netease("[1000,900](1000,400,0)one (1500,200,0)two", &|_| false);
        let at = |pos| reached(&s.sings[0].words, pos);
        assert_eq!((at(999), at(1_100), at(1_450), at(1_600), at(9_000)), (None, Some((0, 0.25)), Some((0, 1.0)), Some((1, 0.5)), Some((1, 1.0))));
    }

    #[test]
    fn words_of_the_same_recording_are_used_and_others_are_not() {
        let nobody = |_: &str| false;
        // The other library has two of these lines in one, and other commas.
        let known: Vec<Line> = (0..4).map(|i| (10_000 + i * 8_000, format!("line number of{}, BOXES! Line number…", "aceg".as_bytes()[i as usize] as char))).collect();
        let later = |s: &str| netease(s, &nobody).later(&known);
        assert_eq!([0, 200, 900, -1_200].map(|by| later(&song(by))), [0, 200, 900, -1_200].map(Some));
        let s = netease(&song(900), &nobody).earlier(900);
        assert_eq!((s.later(&known), s.lines.iter().find(|l| !l.1.is_empty()).unwrap().0), (Some(0), 10_000));
        // Another cut, another song.
        assert_eq!(later(&song(15_000)), None);
        assert_eq!(later(&song(0).replace("Line", "Other").replace("number", "words")), None);
        // A file of lines only.
        let lines = |by: i64| known.iter().map(|l| (l.0 + by, l.1.clone())).collect::<Vec<_>>();
        assert_eq!((lines_later(&lines(-1_300), &known), lines_later(&lines(15_000), &known)), (Some(-1_300), None));
    }

    #[test]
    fn some_scripts_light_up_as_a_whole() {
        assert!(right_to_left("שלום") && right_to_left("مرحبا") && !right_to_left("Zażółć") && !right_to_left("你好"));
    }
}
