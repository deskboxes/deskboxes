// Sample data for the gallery's pictures (tools/art/gallery.py).
impl State {
    pub(super) fn sample(p: [f64; 4]) -> Self {
        // (10:05 here on the day of the pictures, a Friday, whenever they are made: `data::ART_NOW`.)
        let wall = cal::days(2026, 10, 16) as u64 * 86_400 + 10 * 3600 + 5 * 60;
        let there = wall + wall - super::data::local_epoch(wall).unwrap_or(wall);
        let now = (there + wall - super::data::local_epoch(there).unwrap_or(wall)) * 1000;
        *ART_NOW_MS.lock().unwrap() = Some(now);
        let poll = |plan: &str, session: f64, week: f64| {
            let limit = |kind, percent, hours: u64| Limit { kind, percent, reset: Some(now / 1000 + hours * 3600 + 600) };
            let usage = Usage { limits: vec![limit(WindowKind::Session, session, 2), limit(WindowKind::Week, week, 76)], plan: plan.into(), sampled_at_ms: Some(now) };
            Poll { enabled: true, exists: true, usage: Some(Reading { result: Ok(usage), retry_delay: None }), ..Default::default() }
        };
        State([poll("max", p[0], p[1]), poll("plus", p[2], p[3])])
    }
}
