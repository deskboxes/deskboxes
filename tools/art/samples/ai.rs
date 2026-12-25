// Sample data for the gallery's pictures (tools/art/gallery.py).
impl State {
    pub(super) fn sample(p: [f64; 4]) -> Self {
        // (As if it were 10:05 in the morning here.)
        let real = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let here = super::data::local_epoch(real).unwrap_or(real) % 86_400;
        let now = (real + 10 * 3600 + 5 * 60 - here) * 1000;
        let poll = |plan: &str, session: f64, week: f64| {
            let limit = |kind, percent, hours: u64| Limit { kind, percent, reset: Some(now / 1000 + hours * 3600 + 600) };
            let usage = Usage { limits: vec![limit(WindowKind::Session, session, 2), limit(WindowKind::Week, week, 76)], plan: plan.into(), sampled_at_ms: Some(now) };
            Poll { enabled: true, exists: true, usage: Some(Reading { result: Ok(usage), retry_delay: None }), ..Default::default() }
        };
        State([poll("max", p[0], p[1]), poll("plus", p[2], p[3])])
    }
}
