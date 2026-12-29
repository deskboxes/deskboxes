// Sample data for the gallery's pictures (tools/art/gallery.py).
impl State {
    /// Headphones, a mouse and a speaker, that was asked to connect `asked` seconds ago (less than 0:
    /// it was not) and did `there` seconds ago.
    pub(super) fn sample(names: [&str; 3], asked: f64, there: f64) -> Self {
        let ago = |s: f64| Instant::now() - Duration::from_secs_f64(s.max(0.0));
        let one = |i: usize, kind, connected, battery, can| Device { id: i.to_string(), name: names[i].into(), kind, connected, battery, can, ..Default::default() };
        let (phones, mouse) = (one(0, "headphones", true, Some(80), true), one(1, "mouse", true, Some(60), false));
        let speaker = |connected, busy| Device { busy, ..one(2, "speaker", connected, None, true) };
        let shown = |devices| Snapshot { power: Power::On, known: true, devices, refused: 0 };
        let mut s = State::default();
        let mut to = |v: Vec<Device>, when: Instant| {
            let v = shown(v);
            s.moved(&v, when, view::MOVE_S);
            s.now = v;
        };
        to(vec![phones.clone(), mouse.clone(), speaker(false, None)], ago(3_600.0));
        if asked >= 0.0 {
            to(vec![phones.clone(), mouse.clone(), speaker(false, Some(true))], ago(asked));
        }
        if there >= 0.0 {
            to(vec![speaker(true, None), phones, mouse], ago(there));
        }
        s
    }
}
