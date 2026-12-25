// Sample data for the gallery's pictures (tools/art/gallery.py).
impl State {
    pub(super) fn sample(grown: f64, titles: [&str; 2]) -> Self {
        let mut n = 7u64;
        let mut next = || {
            n = n.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (n >> 33) % 100
        };
        let weeks = (0..53).map(|w| std::array::from_fn(|d| {
            let busy = 62 + (22.0 * (w as f32 * 0.35).sin()) as i64 - if d == 0 || d == 6 { 38 } else { 0 };
            let r = next() as i64;
            Some(if r < busy && (w * 7 + d) as f64 <= grown * 371.0 { 1 + (next() % 11) } else { 0 })
        })).collect();
        let note = |id, title: &str, repo: &str, reason| Notification { id, title: title.into(), repo: repo.into(), reason, target: WebTarget { page: String::new(), details: None } };
        let latest = vec![note(1, titles[0], "studio/lantern", "wReasonReview"), note(2, titles[1], "studio/lantern", "wReasonMention")];
        State { credential: "sample".into(), snapshot: Some(Snapshot::Data { inbox: Some(Inbox { unread: 2, latest }), calendar: Some(Calendar { login: "mira".into(), total: (1284.0 * grown).round() as u64, weeks }) }), ..Default::default() }
    }
}
