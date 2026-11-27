//! A widget's customize panel: a card beside the widget with two pages, its look (style,
//! background, color, opacity, blur, corners, border, shadow, text color, accent, font, weight,
//! size) and its kind's own options. Every change shows at once on the widget (and is one undo
//! step; a slider, one step when let go). Laid out and hit-tested from one list (`panel_lay`).

use super::paint::soft_shadow;
use super::*;
use crate::app::{accent, ease_out};
use deskboxes_i18n::BOX_COLORS;
use deskboxes_render::rgba;

pub(super) const OPEN_S: f32 = 0.14;
const W: f32 = 320.0;
const PADX: f32 = 16.0;
const HEAD: f32 = 92.0;
const FOOT: f32 = 14.0;

pub struct Panel {
    pub id: u32,
    /// 0: the look, 1: the kind's options.
    pub tab: u8,
    scroll: f32,
    pub since: Instant,
    hover: Option<Pt>,
    drag: Option<Held>,
}

/// A slider held: its key, range and step, its track, and the layout before (one undo step at
/// let go).
struct Held {
    key: &'static str,
    min: f32,
    max: f32,
    step: f32,
    track: Rect,
    before: Box<MonitorLayout>,
}

#[derive(Clone)]
enum Act {
    Set(&'static str, String),
    Slide(&'static str, f32, f32, f32),
    Field(EditFor),
    Cmd(&'static str),
    Tab(u8),
    Close,
}

enum Row {
    Section(String),
    Seg { label: String, opts: Vec<(String, bool, usize)> },
    Toggle { label: String, on: bool },
    Swatches { label: String, sw: Vec<(Option<Color>, bool, u8)> },
    Slider { label: String, frac: f32, text: String },
    Field { label: String, text: String, hint: String, purpose: EditFor },
    Button { label: String, glyph: &'static str },
    Note(String),
}

struct Item {
    row: Row,
    rect: Rect,
    hits: Vec<(Rect, Act)>,
}

struct Lay {
    rect: Rect,
    close: Rect,
    tabs: [Rect; 2],
    content: Rect,
    items: Vec<Item>,
    max_scroll: f32,
}

/// Rows stacked from the top of the content, `w` wide.
struct Build {
    w: f32,
    y: f32,
    items: Vec<Item>,
}

impl Build {
    fn push(&mut self, row: Row, h: f32, hits: Vec<(Rect, Act)>) {
        self.items.push(Item { row, rect: Rect::new(0.0, self.y, self.w, h), hits });
        self.y += h;
    }

    fn section(&mut self, s: &str) {
        self.y += if self.items.is_empty() { 0.0 } else { 10.0 };
        self.push(Row::Section(s.to_uppercase()), 26.0, vec![]);
    }

    fn label_h(label: &str) -> f32 {
        if label.is_empty() {
            0.0
        } else {
            21.0
        }
    }

    /// One of a few choices: (value, text), the current value, fonts shown in themselves.
    fn seg(&mut self, label: &str, key: &'static str, opts: &[(&str, &str)], cur: &str) {
        self.seg_f(label, key, &opts.iter().map(|(v, t)| (v.to_string(), t.to_string(), 0)).collect::<Vec<_>>(), cur);
    }

    fn seg_f(&mut self, label: &str, key: &'static str, opts: &[(String, String, usize)], cur: &str) {
        let lh = Build::label_h(label);
        let n = opts.len().max(1) as f32;
        let sw = self.w / n;
        let hits = opts.iter().enumerate().map(|(i, (v, _, _))| (Rect::new(sw * i as f32, self.y + lh, sw, 32.0), Act::Set(key, v.clone()))).collect();
        let row = Row::Seg { label: label.into(), opts: opts.iter().map(|(v, t, f)| (t.clone(), v == cur, *f)).collect() };
        self.push(row, lh + 32.0 + 8.0, hits);
    }

    fn toggle(&mut self, label: &str, key: &'static str, on: bool) {
        let hit = (Rect::new(0.0, self.y, self.w, 38.0), Act::Set(key, if on { "0" } else { "1" }.into()));
        self.push(Row::Toggle { label: label.into(), on }, 38.0, vec![hit]);
    }

    /// Colors to pick from: (value, color, kind: 0 a color, 1 automatic, 2 another color…).
    fn swatches(&mut self, label: &str, key: &'static str, sw: &[(String, Option<Color>, u8)], cur: &str) {
        let lh = Build::label_h(label);
        let (d, gap) = (24.0, 8.0);
        let per = ((self.w + gap) / (d + gap)).floor().max(1.0) as usize;
        let mut hits = vec![];
        let mut shown = vec![];
        for (i, (v, c, kind)) in sw.iter().enumerate() {
            let rr = Rect::new((i % per) as f32 * (d + gap), self.y + lh + (i / per) as f32 * (d + gap), d, d);
            let act = if *kind == 2 { Act::Cmd(if key == "@tint" { "tint" } else { "" }) } else { Act::Set(key, v.clone()) };
            hits.push((rr, act));
            shown.push((*c, v.eq_ignore_ascii_case(cur) && *kind != 2, *kind));
        }
        let rows = sw.len().div_ceil(per) as f32;
        self.push(Row::Swatches { label: label.into(), sw: shown }, lh + rows * (d + gap) + 4.0, hits);
    }

    #[allow(clippy::too_many_arguments)]
    fn slider(&mut self, label: &str, key: &'static str, min: f32, max: f32, step: f32, v: f32, text: String) {
        let hit = (Rect::new(0.0, self.y + 22.0, self.w, 26.0), Act::Slide(key, min, max, step));
        self.push(Row::Slider { label: label.into(), frac: ((v - min) / (max - min)).clamp(0.0, 1.0), text }, 54.0, vec![hit]);
    }

    fn field(&mut self, label: &str, purpose: EditFor, text: &str, hint: &str) {
        let lh = Build::label_h(label);
        let hit = (Rect::new(0.0, self.y + lh, self.w, 32.0), Act::Field(purpose));
        self.push(Row::Field { label: label.into(), text: text.into(), hint: hint.into(), purpose }, lh + 32.0 + 10.0, vec![hit]);
    }

    fn button(&mut self, label: &str, glyph: &'static str, cmd: &'static str) {
        let hit = (Rect::new(0.0, self.y, self.w, 34.0), Act::Cmd(cmd));
        self.push(Row::Button { label: label.into(), glyph }, 34.0 + 8.0, vec![hit]);
    }

    fn note(&mut self, s: &str) {
        self.push(Row::Note(s.into()), 22.0, vec![]);
    }
}

fn palette(auto: Option<Color>, custom: Option<Color>) -> Vec<(String, Option<Color>, u8)> {
    let mut v = vec![(String::new(), auto, 1)];
    for (_, _, (r_, g, b_)) in BOX_COLORS.iter() {
        v.push((hex(Rgba { r: *r_, g: *g, b: *b_, a: 255 }), Some(rgba(*r_, *g, *b_, 1.0)), 0));
    }
    if let Some(c) = custom {
        v.push((String::new(), Some(c), 2));
    }
    v
}

impl App {
    pub(crate) fn open_panel(&mut self, id: u32) {
        if !self.is_widget_box(id) {
            return;
        }
        self.end_rename(true);
        self.wid.panel = Some(Panel { id, tab: 0, scroll: 0.0, since: Instant::now(), hover: None, drag: None });
        crate::anim::set(true);
        self.invalidate();
    }

    pub(crate) fn close_panel(&mut self) -> bool {
        if self.wid.panel.is_none() {
            return false;
        }
        if self.wid.field_in_panel {
            self.end_rename(true);
        }
        self.wid.panel = None;
        self.invalidate();
        true
    }

    /// The panel's rows for widget `b` (content coordinates from 0).
    fn panel_rows(&self, b: &BoxModel, w: &Widget, tab: u8) -> Build {
        let l = self.lang;
        let mut bd = Build { w: W - 2.0 * PADX, y: 0.0, items: vec![] };
        let cur = |k: &str| App::wopt(w, k);
        let (ar, ag, ab) = accent();
        if tab == 0 {
            bd.section(tr(l, "Styl", "Style"));
            let names: [&str; 3] = match w.kind.as_str() {
                "clock" => [tr(l, "Cyfrowy", "Digital"), tr(l, "Tarcza", "Analog"), tr(l, "Duży", "Big")],
                "calendar" => [tr(l, "Miesiąc", "Month"), tr(l, "Kartka", "Page"), tr(l, "Plan", "Agenda")],
                "weather" => [tr(l, "Czysty", "Clean"), tr(l, "Niebo", "Sky"), tr(l, "Duży", "Big")],
                "photos" => [tr(l, "Pełne", "Full"), tr(l, "Odbitka", "Print"), tr(l, "Plakat", "Poster")],
                _ => [tr(l, "Lista", "List"), tr(l, "Wykres", "Chart"), tr(l, "Duży", "Big")],
            };
            bd.seg("", "@style", &[("clean", names[0]), ("shaped", names[1]), ("bold", names[2])], &w.style);
            bd.section(tr(l, "Tło", "Background"));
            let bg = cur("bg");
            bd.seg("", "bg", &[("glass", tr(l, "Szkło", "Glass")), ("solid", tr(l, "Kolor", "Solid")), ("none", tr(l, "Brak", "None"))], &bg);
            let auto = if self.light { rgba(0xF3, 0xF3, 0xF3, 1.0) } else { rgba(0x20, 0x20, 0x20, 1.0) };
            let tint_label = match (w.style.as_str(), w.kind.as_str()) {
                ("shaped", "clock") => tr(l, "Kolor tarczy", "Face color"),
                ("shaped", "calendar") => tr(l, "Kolor paska", "Band color"),
                _ => tr(l, "Kolor", "Color"),
            };
            let custom = b.style.color.map(|c| rgba(c.r, c.g, c.b, 1.0));
            bd.swatches(tint_label, "@tint", &palette(Some(auto), Some(custom.unwrap_or(rgba(ar, ag, ab, 1.0)))), &b.style.color.map(hex).unwrap_or_default());
            if bg != "none" {
                let op = (b.style.opacity * 100.0).round();
                bd.slider(tr(l, "Krycie", "Opacity"), "@op", 0.0, 100.0, 5.0, op, format!("{op:.0}%"));
            }
            if bg == "glass" {
                bd.seg(
                    tr(l, "Rozmycie", "Blur"),
                    "@blur",
                    &[("0", tr(l, "Brak", "Off")), ("15", tr(l, "Lekkie", "Light")), ("30", tr(l, "Średnie", "Medium")), ("60", tr(l, "Mocne", "Strong"))],
                    &(b.style.blur.round() as i32).to_string(),
                );
            }
            let rad = w.opt("radius").parse::<f32>().unwrap_or_else(|_| crate::app::radius()).round();
            bd.slider(tr(l, "Zaokrąglenie", "Corners"), "radius", 0.0, 32.0, 1.0, rad, format!("{rad:.0}"));
            bd.seg(tr(l, "Obramowanie", "Border"), "border", &[("none", tr(l, "Brak", "None")), ("faint", tr(l, "Subtelne", "Faint")), ("strong", tr(l, "Wyraźne", "Strong")), ("accent", tr(l, "Akcent", "Accent"))], &cur("border"));
            bd.toggle(tr(l, "Cień", "Shadow"), "shadow", App::on(w, "shadow"));
            bd.section(tr(l, "Tekst", "Text"));
            bd.seg(tr(l, "Kolor tekstu", "Text color"), "ink", &[("auto", tr(l, "Auto", "Auto")), ("white", tr(l, "Biały", "White")), ("black", tr(l, "Czarny", "Black"))], &cur("ink"));
            bd.swatches(tr(l, "Akcent", "Accent"), "accent", &palette(Some(rgba(ar, ag, ab, 1.0)), None), w.opt("accent"));
            let fonts: Vec<(String, String, usize)> = FONTS.iter().enumerate().map(|(i, f)| (f.0.to_string(), f.2.to_string(), i)).collect();
            bd.seg_f(tr(l, "Czcionka", "Font"), "font", &fonts, w.opt("font"));
            bd.seg(tr(l, "Grubość liczb", "Numbers"), "weight", &[("thin", tr(l, "Cienkie", "Thin")), ("regular", tr(l, "Zwykłe", "Regular")), ("bold", tr(l, "Grube", "Bold"))], &cur("weight"));
            bd.seg(tr(l, "Wielkość tekstu", "Text size"), "tsize", &[("s", tr(l, "Mały", "Small")), ("m", tr(l, "Średni", "Medium")), ("l", tr(l, "Duży", "Large"))], &cur("tsize"));
            bd.y += 6.0;
            bd.button(tr(l, "Przywróć wygląd", "Reset the look"), "\u{E777}", "resetlook");
            return bd;
        }
        match w.kind.as_str() {
            "clock" => {
                bd.section(tr(l, "Czas", "Time"));
                bd.seg(tr(l, "Godziny", "Hours"), "h24", &[("", tr(l, "Jak Windows", "System")), ("0", "12 h"), ("1", "24 h")], w.opt("h24"));
                bd.toggle(tr(l, "Sekundy", "Seconds"), "seconds", App::on(w, "seconds"));
                bd.seg(tr(l, "Data", "Date"), "date", &[("long", tr(l, "Długa", "Long")), ("short", tr(l, "Krótka", "Short")), ("none", tr(l, "Bez daty", "None"))], &cur("date"));
                if w.style == "shaped" {
                    bd.seg(tr(l, "Tarcza", "Face"), "face", &[("ticks", tr(l, "Kreski", "Ticks")), ("numbers", tr(l, "Cyfry", "Numbers")), ("minimal", tr(l, "Minimalna", "Minimal"))], &cur("face"));
                }
                bd.section(tr(l, "Miejsce", "Place"));
                bd.field(tr(l, "Czas w mieście", "Time in a city"), EditFor::City, w.opt("city"), tr(l, "Czas tego komputera", "This PC's time"));
                if !w.opt("tz").is_empty() {
                    bd.button(tr(l, "Czas tego komputera", "Use this PC's time"), "\u{E7F4}", "here");
                }
            }
            "calendar" => {
                bd.section(tr(l, "Kalendarz", "Calendar"));
                bd.seg(tr(l, "Na start", "Opens on"), "view", &[("month", tr(l, "Miesiąc", "Month")), ("day", tr(l, "Dzień", "Day"))], &cur("view"));
                bd.seg(tr(l, "Tydzień od", "Week starts on"), "week", &[("", tr(l, "Jak Windows", "System")), ("mon", tr(l, "Poniedziałku", "Monday")), ("sun", tr(l, "Niedzieli", "Sunday"))], w.opt("week"));
                bd.toggle(tr(l, "Numery tygodni", "Week numbers"), "weeknums", App::on(w, "weeknums"));
                bd.seg(tr(l, "Na czerwono", "In red"), "wkend", &[("sun", tr(l, "Niedziele", "Sundays")), ("both", tr(l, "Weekendy", "Weekends")), ("none", tr(l, "Nic", "None"))], &cur("wkend"));
                bd.toggle(tr(l, "Najbliższe wydarzenie pod spodem", "Next event at the bottom"), "upcoming", App::on(w, "upcoming"));
                bd.section(tr(l, "Święta", "Holidays"));
                bd.seg("", "@hol", &[("", tr(l, "Region", "Region")), ("PL", tr(l, "Polska", "Poland")), ("US", "US"), ("none", tr(l, "Brak", "None"))], &self.settings.calendar.holidays);
                bd.section(tr(l, "Wydarzenia", "Events"));
                bd.button(tr(l, "Dodaj wydarzenie…", "Add event…"), "\u{E710}", "addevent");
                bd.note(tr(l, "Kliknij dzień, by zobaczyć jego wydarzenia.", "Click a day to see its events."));
            }
            "weather" => {
                bd.section(tr(l, "Miejsce", "Place"));
                bd.field("", EditFor::Place, w.opt("place"), tr(l, "Wpisz miasto…", "Type a city…"));
                bd.section(tr(l, "Prognoza", "Forecast"));
                bd.seg(tr(l, "Jednostki", "Units"), "unit", &[("c", "°C"), ("f", "°F")], if App::weather_unit_f(w) { "f" } else { "c" });
                let days = cur("days").parse::<f32>().unwrap_or(5.0);
                bd.slider(tr(l, "Dni prognozy", "Forecast days"), "days", 0.0, 7.0, 1.0, days, format!("{days:.0}"));
                bd.toggle(tr(l, "Najbliższe godziny", "Next hours"), "hourly", App::on(w, "hourly"));
                bd.toggle(tr(l, "Odczuwalna, wiatr, wilgotność", "Feels like, wind, humidity"), "details", App::on(w, "details"));
                bd.button(tr(l, "Odśwież", "Refresh"), "\u{E72C}", "refresh");
                bd.note(tr(l, "Dane: Open-Meteo", "Data: Open-Meteo"));
            }
            "photos" => {
                bd.section(tr(l, "Folder", "Folder"));
                let folder = App::photos_folder(w);
                let name = std::path::Path::new(&folder).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or(folder.clone());
                bd.button(&name, "\u{ED25}", "folder");
                bd.toggle(tr(l, "Z podfolderami", "Include subfolders"), "sub", App::on(w, "sub"));
                bd.section(tr(l, "Pokaz", "Slideshow"));
                bd.seg(tr(l, "Zmieniaj co", "Change every"), "every", &[("10", "10 s"), ("30", "30 s"), ("60", "1 min"), ("300", "5 min"), ("1800", "30 min")], &cur("every"));
                bd.seg(tr(l, "Przejście", "Transition"), "trans", &[("fade", tr(l, "Przenikanie", "Fade")), ("slide", tr(l, "Przesunięcie", "Slide")), ("none", tr(l, "Brak", "None"))], &cur("trans"));
                bd.seg(tr(l, "Zdjęcie", "Photo"), "fit", &[("0", tr(l, "Wypełnij", "Fill")), ("1", tr(l, "Całe", "Whole"))], if App::on(w, "fit") { "1" } else { "0" });
                bd.toggle(tr(l, "W losowej kolejności", "Shuffle"), "shuffle", App::on(w, "shuffle"));
                bd.toggle(tr(l, "Nazwa pliku", "File name"), "caption", App::on(w, "caption"));
                bd.button(tr(l, "Następne zdjęcie", "Next photo"), "\u{E893}", "next");
            }
            _ => {
                bd.section(tr(l, "Symbole", "Symbols"));
                bd.field("", EditFor::Tickers, &App::tickers(w).join(", "), tr(l, "np. AAPL, MSFT, CDR.WA", "e.g. AAPL, MSFT, CDR.WA"));
                bd.note(tr(l, "Dane: Yahoo Finance, z opóźnieniem", "Data: Yahoo Finance, delayed"));
                bd.section(tr(l, "Pokaż", "Show"));
                bd.toggle(tr(l, "Wykres dnia", "Chart of the day"), "spark", App::on(w, "spark"));
                bd.toggle(tr(l, "Nazwy firm", "Company names"), "names", App::on(w, "names"));
                bd.seg(tr(l, "Zmiana jako", "Change as"), "chg", &[("pct", tr(l, "Procent", "Percent")), ("abs", tr(l, "Kwota", "Amount"))], &cur("chg"));
                bd.seg(tr(l, "Odświeżaj co", "Update every"), "refresh", &[("1", "1 min"), ("5", "5 min"), ("15", "15 min")], &cur("refresh"));
                bd.button(tr(l, "Odśwież", "Refresh"), "\u{E72C}", "refresh");
            }
        }
        bd
    }

    fn panel_lay(&self) -> Option<Lay> {
        let pn = self.wid.panel.as_ref()?;
        let b = self.box_by_id(pn.id)?;
        let w = b.widget.as_ref()?;
        let mut bd = self.panel_rows(b, w, pn.tab);
        let wr = self.shown_rect(b);
        let work = self.work;
        let full = HEAD + bd.y + FOOT;
        let h = full.min(work.h - 16.0);
        let x = if wr.right() + 12.0 + W <= work.right() - 8.0 { wr.right() + 12.0 } else { (wr.x - 12.0 - W).max(work.x + 8.0) };
        let y = wr.y.min(work.bottom() - 8.0 - h).max(work.y + 8.0);
        let rect = Rect::new(x, y, W, h);
        let max_scroll = (full - h).max(0.0);
        let scroll = pn.scroll.clamp(0.0, max_scroll);
        let (dx, dy) = (x + PADX, y + HEAD - scroll);
        for it in bd.items.iter_mut() {
            it.rect = it.rect.offset(dx, dy);
            for (r_, _) in it.hits.iter_mut() {
                *r_ = r_.offset(dx, dy);
            }
        }
        let tw = (W - 2.0 * PADX) / 2.0;
        Some(Lay {
            rect,
            close: Rect::new(rect.right() - 44.0, y + 10.0, 32.0, 32.0),
            tabs: [Rect::new(x + PADX, y + 50.0, tw, 32.0), Rect::new(x + PADX + tw, y + 50.0, tw, 32.0)],
            content: Rect::new(x, y + HEAD - 4.0, W, h - HEAD + 4.0),
            items: bd.items,
            max_scroll,
        })
    }

    /// The point is on the customize panel.
    pub fn on_widget_panel(&self, p: Pt) -> bool {
        self.wid.panel.is_some() && self.panel_lay().map(|l| l.rect.contains(p)).unwrap_or(false)
    }

    pub(crate) fn panel_field_rect(&self, purpose: EditFor) -> Option<Rect> {
        let lay = self.panel_lay()?;
        lay.items.iter().find_map(|it| match &it.row {
            Row::Field { purpose: p, .. } if *p == purpose => it.hits.first().map(|h| h.0),
            _ => None,
        })
    }

    fn panel_hit(&self, lay: &Lay, p: Pt) -> Option<Act> {
        if lay.close.contains(p) {
            return Some(Act::Close);
        }
        for (i, t) in lay.tabs.iter().enumerate() {
            if t.contains(p) {
                return Some(Act::Tab(i as u8));
            }
        }
        if !lay.content.contains(p) {
            return None;
        }
        lay.items.iter().flat_map(|it| it.hits.iter()).find(|(r_, _)| r_.contains(p)).map(|(_, a)| a.clone())
    }

    /// The left button pressed. True: on the panel (taken). Pressed elsewhere (not on its
    /// widget), the panel closes.
    pub fn widget_panel_down(&mut self, p: Pt) -> bool {
        let Some(lay) = self.panel_lay() else {
            self.wid.panel = None;
            return false;
        };
        let id = self.wid.panel.as_ref().map(|pn| pn.id).unwrap_or(0);
        if !lay.rect.contains(p) {
            let on_widget = self.box_by_id(id).map(|b| self.shown_rect(b).contains(p)).unwrap_or(false);
            if !on_widget {
                self.close_panel();
            }
            return false;
        }
        if self.wid.field_in_panel {
            self.end_rename(true);
        }
        let Some(act) = self.panel_hit(&lay, p) else { return true };
        match act {
            Act::Close => {
                self.close_panel();
            }
            Act::Tab(t) => {
                if let Some(pn) = self.wid.panel.as_mut() {
                    pn.tab = t;
                    pn.scroll = 0.0;
                }
            }
            Act::Set("@hol", v) => self.widget_command(&format!("hol:{v}"), Some(id), p),
            Act::Set(key, v) => {
                self.put(id, key, &v, false);
                if matches!(key, "shuffle" | "fit") {
                    self.wid.photos.remove(&id);
                    self.widgets_tick();
                }
                if key == "view" {
                    self.wid.cal.remove(&id);
                }
            }
            Act::Slide(key, min, max, step) => {
                let track = lay.items.iter().flat_map(|it| it.hits.iter()).find(|(r_, a)| r_.contains(p) && matches!(a, Act::Slide(k, ..) if *k == key)).map(|h| h.0);
                if let Some(track) = track {
                    let before = Box::new(self.layout.clone());
                    if let Some(pn) = self.wid.panel.as_mut() {
                        pn.drag = Some(Held { key, min, max, step, track, before });
                    }
                    self.panel_slide(p);
                }
            }
            Act::Field(purpose) => {
                let w = self.widget_of(id).cloned().unwrap_or_default();
                let text = match purpose {
                    EditFor::City => w.opt("city").to_string(),
                    EditFor::Place => w.opt("place").to_string(),
                    _ => App::tickers(&w).join(", "),
                };
                self.begin_widget_edit(id, purpose, &text, true);
            }
            Act::Cmd("") => {}
            Act::Cmd(c) => self.widget_command(c, Some(id), p),
        }
        self.invalidate();
        true
    }

    /// A slider follows the pointer (shown at once; recorded when let go).
    fn panel_slide(&mut self, p: Pt) {
        let Some(pn) = self.wid.panel.as_ref() else { return };
        let Some(&Held { key, min, max, step, track, .. }) = pn.drag.as_ref() else { return };
        let id = pn.id;
        let frac = ((p.x - track.x - 8.0) / (track.w - 16.0)).clamp(0.0, 1.0);
        let v = ((min + frac * (max - min)) / step).round() * step;
        self.put(id, key, &format!("{v}"), true);
    }

    /// The pointer moved. True: a slider is held (taken).
    pub fn widget_panel_move(&mut self, p: Pt) -> bool {
        let Some(pn) = self.wid.panel.as_mut() else { return false };
        if pn.drag.is_some() {
            self.panel_slide(p);
            return true;
        }
        let inside = self.on_widget_panel(p);
        let pn = self.wid.panel.as_mut().unwrap();
        let hv = inside.then_some(p);
        if hv.is_some() || pn.hover.is_some() {
            pn.hover = hv;
            self.invalidate();
        }
        false
    }

    /// The left button let go. True: a slider was held (one undo step now).
    pub fn widget_panel_up(&mut self) -> bool {
        let Some(d) = self.wid.panel.as_mut().and_then(|pn| pn.drag.take()) else { return false };
        self.hist.record_owned(*d.before);
        self.layout_changed();
        true
    }

    pub(crate) fn panel_wheel(&mut self, p: Pt, delta: i16) -> bool {
        let Some(lay) = self.panel_lay().filter(|l| l.rect.contains(p)) else { return false };
        if let Some(pn) = self.wid.panel.as_mut() {
            pn.scroll = (pn.scroll - delta as f32 / 120.0 * 48.0).clamp(0.0, lay.max_scroll);
        }
        self.invalidate();
        true
    }

    /// Over everything: the customize panel, then a widget's open field.
    pub(crate) fn paint_widget_overlays(&self, dc: &r::Dc) -> r::R<()> {
        self.paint_customize(dc)?;
        if self.box_edit.as_ref().map(|e| e.purpose != EditFor::Title).unwrap_or(false) {
            self.paint_widget_field(dc)?;
        }
        Ok(())
    }

    fn paint_customize(&self, dc: &r::Dc) -> r::R<()> {
        let Some(lay) = self.panel_lay() else { return Ok(()) };
        let Some(pn) = self.wid.panel.as_ref() else { return Ok(()) };
        let Some(b) = self.box_by_id(pn.id) else { return Ok(()) };
        let light = self.light;
        let (bg, fg) = if light { (rgba(249, 249, 249, 0.985), rgba(0, 0, 0, 0.9)) } else { (rgba(43, 43, 43, 0.985), rgba(255, 255, 255, 1.0)) };
        let dim = with_a(fg, 0.6);
        let ctl = with_a(fg, if light { 0.05 } else { 0.07 });
        let edge = with_a(fg, if light { 0.09 } else { 0.1 });
        let hover_c = with_a(fg, 0.05);
        let (ar, ag, ab) = accent();
        let acc = rgba(ar, ag, ab, 1.0);
        let on_acc = if 0.2126 * acc.r + 0.7152 * acc.g + 0.0722 * acc.b > 0.7 { rgba(0, 0, 0, 0.9) } else { rgba(255, 255, 255, 1.0) };
        let a = ease_out(pn.since.elapsed().as_secs_f32() / OPEN_S);
        let rect = lay.rect.offset(0.0, (1.0 - a) * 8.0);
        let dy = rect.y - lay.rect.y;
        let layer = a < 0.999;
        if layer {
            r::push_layer(dc, rf(rect.inflate(30.0)), a)?;
        }
        let res = r::translated(dc, 0.0, dy, || -> r::R<()> {
            let rect = lay.rect;
            soft_shadow(dc, rect, 10.0, 0.4)?;
            r::fill_round(dc, rf(rect), 10.0, bg)?;
            r::stroke_round(dc, rf(rect.inflate(-0.5)), 10.0, edge, 1.0)?;
            let hov = |r_: Rect| pn.hover.map(|h| r_.contains(h)).unwrap_or(false);
            // The head: the widget's name, close, the two pages.
            let name = App::widget_name(self.lang, b.widget.as_ref().map(|w| w.kind.as_str()).unwrap_or(""));
            self.draw_str(dc, 0, &format!("{} {}", tr(self.lang, "Dostosuj:", "Customize"), name.to_lowercase()), 15.0, 600, rect.x + PADX, rect.y + 16.0, W - 80.0, 0, fg, false)?;
            if hov(lay.close) {
                r::fill_round(dc, rf(lay.close), 6.0, hover_c)?;
            }
            self.draw_icon(dc, "\u{E711}", 12.0, lay.close.x + lay.close.w / 2.0, lay.close.y + lay.close.h / 2.0, dim)?;
            let track = Rect::new(lay.tabs[0].x, lay.tabs[0].y, lay.tabs[0].w * 2.0, lay.tabs[0].h);
            r::fill_round(dc, rf(track), 7.0, ctl)?;
            for (i, t) in lay.tabs.iter().enumerate() {
                let on = pn.tab == i as u8;
                if on {
                    r::fill_round(dc, rf(t.inflate(-3.0)), 5.0, if light { rgba(255, 255, 255, 1.0) } else { rgba(70, 70, 70, 1.0) })?;
                } else if hov(*t) {
                    r::fill_round(dc, rf(t.inflate(-3.0)), 5.0, hover_c)?;
                }
                let label = if i == 0 { tr(self.lang, "Wygląd", "Look").to_string() } else { name.to_string() };
                self.draw_str(dc, 0, &label, 13.0, if on { 600 } else { 400 }, t.x + t.w / 2.0, t.y + 7.0, t.w, 1, if on { fg } else { dim }, false)?;
            }
            r::push_clip(dc, rf(lay.content));
            for it in &lay.items {
                if it.rect.bottom() < lay.content.y || it.rect.y > lay.content.bottom() {
                    continue;
                }
                let rr = it.rect;
                match &it.row {
                    Row::Section(s) => {
                        self.draw_str(dc, 0, s, 11.0, 700, rr.x, rr.y + 8.0, rr.w, 0, dim, false)?;
                    }
                    Row::Note(s) => {
                        self.draw_str(dc, 0, s, 11.5, 400, rr.x, rr.y + 2.0, rr.w, 0, dim, false)?;
                    }
                    Row::Seg { label, opts } => {
                        if !label.is_empty() {
                            self.draw_str(dc, 0, label, 12.5, 400, rr.x, rr.y, rr.w, 0, dim, false)?;
                        }
                        let first = it.hits.first().map(|h| h.0).unwrap_or(rr);
                        let tr_ = Rect::new(rr.x, first.y, rr.w, first.h);
                        r::fill_round(dc, rf(tr_), 7.0, ctl)?;
                        for ((h, _), (text, on, font)) in it.hits.iter().zip(opts.iter()) {
                            if *on {
                                r::fill_round(dc, rf(h.inflate(-3.0)), 5.0, acc)?;
                            } else if hov(*h) {
                                r::fill_round(dc, rf(h.inflate(-3.0)), 5.0, hover_c)?;
                            }
                            self.draw_str(dc, *font, text, 12.5, if *on { 600 } else { 400 }, h.x + h.w / 2.0, h.y + 7.5, h.w - 6.0, 1, if *on { on_acc } else { fg }, false)?;
                        }
                    }
                    Row::Toggle { label, on } => {
                        if hov(rr) {
                            r::fill_round(dc, rf(rr.inflate(4.0)), 6.0, hover_c)?;
                        }
                        self.draw_str(dc, 0, label, 13.5, 400, rr.x, rr.y + 10.0, rr.w - 60.0, 0, fg, false)?;
                        let sw = Rect::new(rr.right() - 40.0, rr.y + 9.0, 40.0, 20.0);
                        if *on {
                            r::fill_round(dc, rf(sw), 10.0, acc)?;
                            r::fill_ellipse(dc, sw.right() - 10.0, sw.y + 10.0, 6.0, 6.0, on_acc)?;
                        } else {
                            r::stroke_round(dc, rf(sw.inflate(-0.5)), 10.0, with_a(fg, 0.55), 1.0)?;
                            r::fill_ellipse(dc, sw.x + 10.0, sw.y + 10.0, 5.0, 5.0, with_a(fg, 0.7))?;
                        }
                    }
                    Row::Swatches { label, sw } => {
                        if !label.is_empty() {
                            self.draw_str(dc, 0, label, 12.5, 400, rr.x, rr.y, rr.w, 0, dim, false)?;
                        }
                        for ((h, _), (c, on, kind)) in it.hits.iter().zip(sw.iter()) {
                            let (cx, cy, rad) = (h.x + h.w / 2.0, h.y + h.h / 2.0, h.w / 2.0);
                            if *on {
                                r::stroke_ellipse(dc, cx, cy, rad + 2.5, rad + 2.5, fg, 2.0)?;
                            } else if hov(*h) {
                                r::stroke_ellipse(dc, cx, cy, rad + 2.5, rad + 2.5, with_a(fg, 0.3), 2.0)?;
                            }
                            match kind {
                                1 => {
                                    // Automatic: the theme's color, marked "A".
                                    let c = c.unwrap_or(ctl);
                                    r::fill_ellipse(dc, cx, cy, rad, rad, c)?;
                                    r::stroke_ellipse(dc, cx, cy, rad - 0.5, rad - 0.5, edge, 1.0)?;
                                    let ink = if 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b > 0.6 { rgba(0, 0, 0, 0.7) } else { rgba(255, 255, 255, 0.85) };
                                    self.draw_str(dc, 0, "A", 11.0, 700, cx, cy - 7.5, h.w, 1, ink, false)?;
                                }
                                2 => {
                                    // Another color (Windows' color picker).
                                    r::stroke_ellipse(dc, cx, cy, rad - 1.0, rad - 1.0, with_a(fg, 0.45), 1.5)?;
                                    self.draw_icon(dc, "\u{E710}", 10.0, cx, cy, fg)?;
                                }
                                _ => {
                                    r::fill_ellipse(dc, cx, cy, rad, rad, c.unwrap_or(ctl))?;
                                    r::stroke_ellipse(dc, cx, cy, rad - 0.5, rad - 0.5, edge, 1.0)?;
                                }
                            }
                        }
                    }
                    Row::Slider { label, frac, text } => {
                        self.draw_str(dc, 0, label, 12.5, 400, rr.x, rr.y, rr.w - 60.0, 0, dim, false)?;
                        self.draw_str(dc, 0, text, 12.5, 600, rr.right(), rr.y, 60.0, 2, fg, false)?;
                        let ty = rr.y + 35.0;
                        let (x0, x1) = (rr.x + 8.0, rr.right() - 8.0);
                        let tx = x0 + (x1 - x0) * frac;
                        r::fill_round(dc, rf(Rect::new(x0, ty - 2.0, x1 - x0, 4.0)), 2.0, with_a(fg, 0.22))?;
                        r::fill_round(dc, rf(Rect::new(x0, ty - 2.0, tx - x0, 4.0)), 2.0, acc)?;
                        r::fill_ellipse(dc, tx, ty + 0.5, 10.0, 10.0, rgba(0, 0, 0, 0.12))?;
                        r::fill_ellipse(dc, tx, ty, 9.5, 9.5, if light { rgba(255, 255, 255, 1.0) } else { rgba(69, 69, 69, 1.0) })?;
                        let held = pn.drag.as_ref().map(|d| d.track.y <= ty && d.track.bottom() >= ty).unwrap_or(false);
                        let inner = if held { 6.0 } else if it.hits.first().map(|h| hov(h.0)).unwrap_or(false) { 5.5 } else { 4.5 };
                        r::fill_ellipse(dc, tx, ty, inner, inner, acc)?;
                    }
                    Row::Field { label, text, hint, purpose } => {
                        if !label.is_empty() {
                            self.draw_str(dc, 0, label, 12.5, 400, rr.x, rr.y, rr.w, 0, dim, false)?;
                        }
                        let f = it.hits.first().map(|h| h.0).unwrap_or(rr);
                        let editing = self.box_edit.as_ref().map(|e| e.purpose == *purpose && self.wid.field_in_panel).unwrap_or(false);
                        if !editing {
                            r::fill_round(dc, rf(f), 6.0, if hov(f) { with_a(fg, 0.08) } else { ctl })?;
                            r::stroke_round(dc, rf(f.inflate(-0.5)), 6.0, edge, 1.0)?;
                            let (s, c) = if text.is_empty() { (hint.as_str(), dim) } else { (text.as_str(), fg) };
                            self.draw_str(dc, 0, s, 13.0, 400, f.x + 10.0, f.y + 7.0, f.w - 40.0, 0, c, false)?;
                            let g = if matches!(purpose, EditFor::Tickers) { "\u{E70F}" } else { "\u{E721}" };
                            self.draw_icon(dc, g, 12.0, f.right() - 16.0, f.y + f.h / 2.0, dim)?;
                        }
                    }
                    Row::Button { label, glyph } => {
                        let f = it.hits.first().map(|h| h.0).unwrap_or(rr);
                        r::fill_round(dc, rf(f), 6.0, if hov(f) { with_a(fg, 0.09) } else { ctl })?;
                        r::stroke_round(dc, rf(f.inflate(-0.5)), 6.0, edge, 1.0)?;
                        self.draw_icon(dc, glyph, 13.0, f.x + 20.0, f.y + f.h / 2.0, fg)?;
                        self.draw_str(dc, 0, label, 13.0, 400, f.x + 38.0, f.y + 8.0, f.w - 48.0, 0, fg, false)?;
                    }
                }
            }
            r::pop_clip(dc);
            if lay.max_scroll > 0.0 {
                // A thin bar: how far down the options are.
                let c = lay.content;
                let full = c.h + lay.max_scroll;
                let h = (c.h * c.h / full).max(24.0);
                let s = pn.scroll.clamp(0.0, lay.max_scroll) / lay.max_scroll;
                r::fill_round(dc, rf(Rect::new(rect.right() - 6.0, c.y + 4.0 + (c.h - 8.0 - h) * s, 3.0, h)), 1.5, with_a(fg, 0.3))?;
                // The head stays over what scrolls under it.
                r::fill_rect(dc, rf(Rect::new(rect.x + 1.0, c.y, rect.w - 2.0, 1.0)), edge)?;
            }
            Ok(())
        });
        if layer {
            r::pop_layer(dc);
        }
        res
    }
}
