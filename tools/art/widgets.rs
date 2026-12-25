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
        let path = |k: &str| std::path::PathBuf::from(f[k].as_str().unwrap_or(""));
        *data::ART_NOW.lock().unwrap() = Some(t);
        crate::app::set_art_accent(f["accent"].as_u64().unwrap_or(0x60CDFF) as u32);
        self.settings.github_token = "sample".into();
        self.wid.gen += 1;
        self.wid.shown.borrow_mut().clear();
        self.wid.anims.borrow_mut().clear();
        self.wid.ai = ai::State::sample();
        self.wid.controls = controls::State::sample(f["volume"].as_u64().unwrap_or(64) as u8, f["brightness"].as_u64().unwrap_or(38) as u8);
        self.wid.screentime = screentime::State::sample();
        self.wid.github = github::State::sample();
        self.wid.clip = clip::State::sample(&path("picture"));
        let sys = &mut self.wid.sys;
        *sys = Default::default();
        for i in 0..60 {
            let x = i as f64 + t * 2.0;
            sys.cpu.push_back((0.24 + 0.10 * (x * 0.31).sin() + 0.07 * (x * 0.83).sin() + 0.05 * (x * 1.9).cos()).clamp(0.03, 0.95) as f32);
            sys.down.push_back(2.4e6 * (1.0 + 0.8 * (x * 0.21).sin()) + 4e5);
            sys.up.push_back(3.1e5 * (1.0 + 0.6 * (x * 0.37).cos()));
        }
        sys.mem = (12_700_000_000, 34_200_000_000);
        sys.art_disk();
        sys.at = Some(Instant::now());
        let widgets = self.layout.widgets.clone();
        for w in &widgets {
            match w.kind.as_str() {
                "weather" => {
                    let hour = |h: u32, temp, code| data::Hour { h, temp, code, day: (7..19).contains(&h), rain: if code > 50 { 60.0 } else { 0.0 } };
                    let day = |d, code, max, min| data::Day { date: (2026, 9, d), code, max, min, rain: 0.0 };
                    let got = data::Weather {
                        temp: 21.0,
                        code: 2,
                        day: true,
                        text: "Partly sunny".into(),
                        more: Default::default(),
                        hours: vec![hour(10, 21.0, 2), hour(11, 22.0, 1), hour(12, 23.0, 0), hour(13, 24.0, 0), hour(14, 24.0, 2), hour(15, 23.0, 3), hour(16, 21.0, 61), hour(17, 19.0, 3)],
                        days: vec![day(16, 2, 24.0, 13.0), day(17, 0, 25.0, 14.0), day(18, 3, 21.0, 12.0), day(19, 61, 18.0, 11.0), day(20, 1, 22.0, 12.0)],
                    };
                    if let Some((key, ..)) = self.weather_key(w) {
                        self.wid.weather.insert(key, Fetched { got: Some(got), ..Default::default() });
                    }
                }
                "stocks" => {
                    self.settings.sources.stocks = "yahoo".into();
                    let quote = |symbol: &str, name: &str, price: f64, prev: f64, seed: f64| {
                        let n = 78;
                        let series = (0..n)
                            .map(|i| {
                                let k = i as f64 / (n - 1) as f64;
                                let wave = (k * 9.0 + seed).sin() * 0.0035 + (k * 23.0 + seed * 2.0).sin() * 0.0018;
                                ((prev + (price - prev) * k) * (1.0 + wave * (1.0 - k))) as f32
                            })
                            .collect();
                        data::Quote { symbol: symbol.into(), name: name.into(), price, prev, currency: "USD".into(), series, live: true }
                    };
                    let list = vec![quote("NOVA", "Nova Energy", 184.32, 180.10, 0.4), quote("ALPN", "Alpine Foods", 62.18, 62.90, 2.0), quote("LUMN", "Lumen Labs", 341.75, 332.60, 3.3)];
                    let key = self.quotes_key(w);
                    self.wid.quotes.insert(key, Fetched { got: Some(list), ..Default::default() });
                }
                "photos" => {
                    let (b, _) = self.gpu.load_image_scaled(path("picture").to_str().unwrap_or(""), 1.0)?;
                    self.wid.photos.insert(
                        (self.cur, w.id),
                        Photos { listed: true, files: vec![path("picture")], cur: Some((path("picture"), b)), opaque: true, shown_at: Some(Instant::now() - std::time::Duration::from_secs(30)), every: 60, ..Default::default() },
                    );
                }
                "media" => self.wid.media = media::MediaState::sample(&self.gpu, &path("picture"), (t * 1000.0) as i64)?,
                _ => {}
            }
        }
        self.set_art_events();
        Ok(())
    }

    fn set_art_events(&mut self) {
        let event = |date: &str, time: &str, title: &str| deskboxes_core::model::CalEvent { date: date.into(), time: time.into(), title: title.into(), yearly: false };
        self.settings.calendar.events = vec![event("2026-10-16", "12:30", "Lunch with Ola"), event("2026-10-17", "", "Hiking trip"), event("2026-10-21", "18:00", "Concert")];
    }
}
