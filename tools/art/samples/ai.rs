// Sample data for the gallery's pictures (tools/art/gallery.py).
impl State {
    /// Antigravity's (the last three) only when they are given: -1 is not there, -2 the app without its tool.
    pub(super) fn sample(p: [f64; 7]) -> Self {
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
        let antigravity = match p[4] {
            -1.0 => Poll::default(),
            -2.0 => Poll { usage: Some(Reading { result: Err(Failed::NoTool), retry_delay: None }), ..poll("", 0.0, 0.0) },
            _ => {
                let mut poll = poll("Gemini", p[4], p[5]);
                if let Some(Ok(usage)) = poll.usage.as_mut().map(|r| r.result.as_mut()) {
                    usage.sampled_at_ms = None;
                    usage.limits.push(Limit { kind: WindowKind::Others { week: false }, percent: p[6], reset: usage.limits[0].reset });
                }
                poll
            }
        };
        State([poll("max", p[0], p[1]), poll("plus", p[2], p[3]), antigravity])
    }
}
