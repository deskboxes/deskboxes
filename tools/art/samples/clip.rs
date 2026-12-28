// Sample data for the gallery's pictures (tools/art/gallery.py).
impl State {
    pub(super) fn sample(picture: &std::path::Path, copied: bool, texts: [&str; 2]) -> Self {
        let bytes = std::fs::read(picture).unwrap_or_default();
        let mut all = vec![Content::Text(texts[0].into()), Content::Picture(Picture::new(bytes, (1920, 1080))), Content::Text("https://github.com/deskboxes/deskboxes".into())];
        if copied {
            all.insert(1, Content::Text(texts[1].into()));
        }
        // (Apps every PC has, so the pictures come out the same.)
        let windows = std::env::var("SystemRoot").unwrap_or_default();
        let apps = [format!("{windows}\\System32\\notepad.exe"), format!("{windows}\\explorer.exe")];
        let rows = all.into_iter().enumerate().map(|(i, content)| row_of(&Item { id: i as u64 + 1, thumb: Thumb::of(&content, None), plain: false, amount: content.amount(), content, pinned: i == 0, at: now_s() - 130 * i as u64, app: Some(app_info(&apps[i % 2], None)) })).collect();
        State { snapshot: Snapshot { rows, message: None, copied: 0 }, ..Default::default() }
    }
}
