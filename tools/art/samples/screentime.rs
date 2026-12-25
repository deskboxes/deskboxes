// Sample data for the gallery's pictures (tools/art/gallery.py).
impl State {
    pub(super) fn sample(grown: f64) -> Self {
        const M: u64 = 60_000;
        // The day's hours count up; the week's bars rise one after another.
        let part = |n: u64, from: f64| (n as f64 * ((grown * 1.6 - from) / 1.0).clamp(0.0, 1.0)) as u64;
        let app = |name: &str, minutes: u64| AppTotal { name: name.into(), millis: part(minutes * M, 0.2) };
        let snapshot = Snapshot { today: part(252 * M, 0.2), top: vec![app("Blender", 118), app("Code", 74), app("Spotify", 38)], days: std::array::from_fn(|i| part([186, 241, 158, 302, 214, 122, 252][i] * M, i as f64 * 0.1)), message: None };
        State { snapshot: Some(snapshot), ..Default::default() }
    }
}
