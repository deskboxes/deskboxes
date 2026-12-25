// Sample data for the gallery's pictures (tools/art/gallery.py).
impl State {
    pub(super) fn sample() -> Self {
        const M: u64 = 60_000;
        let app = |name: &str, minutes: u64| AppTotal { name: name.into(), millis: minutes * M };
        let snapshot = Snapshot { today: 252 * M, top: vec![app("Blender", 118), app("Code", 74), app("Spotify", 38)], days: [186 * M, 241 * M, 158 * M, 302 * M, 214 * M, 122 * M, 252 * M], message: None };
        State { snapshot: Some(snapshot), ..Default::default() }
    }
}
