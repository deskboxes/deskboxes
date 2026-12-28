// What the widgets in the gallery's pictures show (tools/art/gallery.py): made-up data, drawn by the
// widgets themselves. Only in builds with the feature settings-art.
use super::*;

impl App {
    /// Sample data for frame `f` ("t": seconds into its clip).
    pub(crate) fn art_widgets(&mut self, f: &serde_json::Value) -> Result<(), Box<dyn std::error::Error>> {
        if f["gallery"] != true {
            return Ok(());
        }
        let t = f["t"].as_f64().unwrap_or(0.0);
        let pl = self.lang == deskboxes_i18n::Lang::Pl;
        let word = |en: &'static str, polish: &'static str| if pl { polish } else { en };
        let path = |k: &str| std::path::PathBuf::from(f[k].as_str().unwrap_or(""));
        // A clip's frame says how far along its widget is (gallery.py, `story`); the still picture
        // says nothing.
        let num = |k: &str, or: f64| f["s"][k].as_f64().unwrap_or(or);
        *data::ART_NOW.lock().unwrap() = Some(num("clock", t));
        *weather::ART_T.lock().unwrap() = Some(num("sky", t));
        crate::app::set_art_accent(f["accent"].as_u64().unwrap_or(0x60CDFF) as u32);
        self.settings.github_token = "sample".into();
        self.wid.gen += 1;
        self.wid.shown.borrow_mut().clear();
        self.wid.anims.borrow_mut().clear();
        self.wid.ai = ai::State::sample([num("a", 42.0), num("b", 28.0), num("c", 17.0), num("d", 61.0), num("e", -1.0), num("f", 34.0), num("g", 73.0)]);
        self.wid.controls = controls::State::sample(num("volume", 64.0) as u8, num("brightness", 38.0) as u8, [word("Headphones", "Słuchawki"), word("Desk speaker", "Głośnik")]);
        self.wid.bluetooth = bluetooth::State::sample([word("Headphones", "Słuchawki"), word("Mouse", "Mysz"), word("Desk speaker", "Głośnik")], num("asked", -1.0), num("there", -1.0));
        self.wid.screentime = screentime::State::sample(num("grown", 1.0));
        self.wid.github = github::State::sample(num("grown", 1.0), [word("Snap boxes to the grid", "Przyciąganie pól do siatki"), word("Release 2.4", "Wydanie 2.4")]);
        self.wid.clip = clip::State::sample(&path("picture"), num("copied", 0.0) > 0.0, [word("Trail map and packing list for Saturday", "Mapa szlaku i lista rzeczy na sobotę"), word("Platform 4, 9:42", "Peron 4, 9:42")]);
        let sys = &mut self.wid.sys;
        *sys = Default::default();
        let mut cards = [std::collections::VecDeque::new(), std::collections::VecDeque::new()];
        for i in 0..60 {
            // (Whole turns in the clip's six seconds, so it starts over without a jump.)
            let turn = |n: f64| std::f64::consts::TAU * (n * i as f64 / 60.0 + n * t / 6.0);
            sys.cpu.push_back((0.27 + 0.10 * turn(2.0).sin() + 0.07 * (turn(5.0) + 1.0).sin() + 0.05 * turn(11.0).cos()).clamp(0.03, 0.95) as f32);
            cards[0].push_back((0.46 + 0.16 * (turn(1.0) + 2.0).sin() + 0.06 * turn(4.0).sin() + 0.03 * turn(9.0).cos()).clamp(0.03, 0.95) as f32);
            cards[1].push_back((0.08 + 0.05 * turn(3.0).sin()) as f32);
            sys.down.push_back(2.4e6 * (1.0 + 0.6 * turn(1.0).sin() + 0.3 * turn(4.0).sin()) + 4e5);
            sys.up.push_back(3.1e5 * (1.0 + 0.6 * turn(3.0).cos()));
        }
        sys.mem = ((12.7e9 + 1.1e9 * (std::f64::consts::TAU * t / 6.0).sin()) as u64, 34_200_000_000);
        sys.art_disk();
        sys.art_cards(cards);
        sys.at = Some(Instant::now());
        let widgets = self.layout.widgets.clone();
        for w in &widgets {
            match w.kind.as_str() {
                "weather" => {
                    let hour = |h: u32, temp, code| data::Hour { h, temp, code, day: (7..19).contains(&h), rain: if code > 50 { 60.0 } else { 0.0 }, symbol: String::new() };
                    let day = |d, code, max, min| data::Day { date: (2026, 9, d), code, max, min, rain: if code > 50 { 70.0 } else { 0.0 }, symbol: String::new() };
                    let (temp, code, by_day, text) = match num("weather", 0.0) as u8 {
                        0 => (21.0, 2, true, word("Partly sunny", "Częściowo słonecznie")),
                        1 => (17.0, 63, true, word("Rain", "Deszcz")),
                        _ => (12.0, 0, false, word("Clear", "Bezchmurnie")),
                    };
                    let got = data::Weather {
                        temp,
                        code,
                        day: by_day,
                        text: text.into(),
                        symbol: String::new(),
                        more: data::Details { feels: Some(temp - 1.0), humidity: Some(54.0), wind: Some(12.0), wind_from: Some(256.0), uv: Some(4.0), sunrise: Some(7 * 60 + 12), sunset: Some(18 * 60 + 5) },
                        hours: match num("weather", 0.0) as u8 {
                            0 => vec![hour(10, 21.0, 2), hour(11, 22.0, 1), hour(12, 23.0, 0), hour(13, 24.0, 0), hour(14, 24.0, 2), hour(15, 23.0, 3), hour(16, 21.0, 61), hour(17, 19.0, 3)],
                            1 => vec![hour(10, 17.0, 63), hour(11, 17.0, 63), hour(12, 18.0, 61), hour(13, 18.0, 61), hour(14, 19.0, 3), hour(15, 20.0, 2), hour(16, 20.0, 2), hour(17, 19.0, 1)],
                            _ => (0..8).map(|i| hour((22 + i) % 24, 12.0 - (i as f32 * 0.6).round(), if i == 3 { 2 } else { 0 })).collect(),
                        },
                        days: vec![day(16, 2, 24.0, 13.0), day(17, 0, 25.0, 14.0), day(18, 3, 21.0, 12.0), day(19, 61, 18.0, 11.0), day(20, 1, 22.0, 12.0), day(21, 80, 19.0, 11.0), day(22, 0, 23.0, 10.0)],
                    };
                    if let Some((key, ..)) = self.weather_key(w) {
                        self.wid.weather.insert(key, Fetched { got: Some(got), err: (num("old", 0.0) > 0.0).then(|| "no answer".into()), at: (sources::now_ms() - num("old", 0.0) as i64 * 60_000) as u64, ..Default::default() });
                    }
                }
                "stocks" => {
                    self.settings.sources.stocks = "yahoo".into();
                    let quote = |symbol: &str, name: &str, price: f64, prev: f64, seed: f64| {
                        let n = 78;
                        let series = (0..n)
                            .map(|i| {
                                let k = i as f64 / (n - 1) as f64;
                                let go = std::f64::consts::TAU * t / 6.0;
                                let wave = (k * 9.0 + seed + go).sin() * 0.0035 + (k * 23.0 + seed * 2.0 + go * 2.0).sin() * 0.0018;
                                ((prev + (price - prev) * k) * (1.0 + wave)) as f32
                            })
                            .collect::<Vec<f32>>();
                        // (The price is where the line ends.)
                        let price = series.last().copied().unwrap_or(price as f32) as f64;
                        data::Quote { symbol: symbol.into(), name: name.into(), price, prev, currency: "USD".into(), series, live: true }
                    };
                    let list = vec![quote("NOVA", "Nova Energy", 184.32, 180.10, 0.4), quote("ALPN", "Alpine Foods", 62.18, 62.90, 2.0), quote("LUMN", "Lumen Labs", 341.75, 332.60, 3.3)];
                    let key = self.quotes_key(w);
                    self.wid.quotes.insert(key, Fetched { got: Some(list), err: (num("old", 0.0) > 0.0).then(|| "no answer".into()), at: (sources::now_ms() - num("old", 0.0) as i64 * 60_000) as u64, ..Default::default() });
                }
                "photos" => {
                    let (b, _) = self.gpu.load_image_scaled(path("picture").to_str().unwrap_or(""), 1.0)?;
                    self.wid.photos.insert(
                        (self.cur, w.id),
                        Photos { listed: true, files: vec![path("picture")], cur: Some((path("picture"), b)), opaque: true, shown_at: Some(Instant::now() - std::time::Duration::from_secs(30)), every: 60, ..Default::default() },
                    );
                }
                "media" => self.wid.media = media::MediaState::sample(&self.gpu, &path("picture"), (t * 1000.0) as i64, num("song", 0.0) as usize)?,
                _ => {}
            }
        }
        self.set_art_events();
        Ok(())
    }

    fn set_art_events(&mut self) {
        let pl = self.lang == deskboxes_i18n::Lang::Pl;
        let word = |en: &'static str, polish: &'static str| if pl { polish } else { en };
        let event = |date: &str, time: &str, title: &str| deskboxes_core::model::CalEvent { date: date.into(), time: time.into(), title: title.into(), ..Default::default() };
        self.settings.calendar.events = vec![event("2026-10-16", "12:30", word("Lunch", "Obiad")), event("2026-10-17", "", word("Hiking trip", "Wycieczka w góry")), event("2026-10-21", "18:00", word("Concert", "Koncert"))];
    }
}
