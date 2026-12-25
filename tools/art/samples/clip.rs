// Sample data for the gallery's pictures (tools/art/gallery.py).
impl State {
    pub(super) fn sample(picture: &std::path::Path, copied: bool) -> Self {
        let bytes = std::fs::read(picture).unwrap_or_default();
        let mut all = vec![Content::Text("Trail map and packing list for Saturday".into()), Content::Picture(bytes, (1920, 1080)), Content::Text("https://github.com/deskboxes/deskboxes".into())];
        if copied {
            all.insert(1, Content::Text("Platform 4, 9:42".into()));
        }
        let rows = all.into_iter().enumerate().map(|(i, content)| row_of(&Item { id: i as u64 + 1, thumb: Thumb::of(&content), content, pinned: i == 0 })).collect();
        State { snapshot: Snapshot { rows, message: None }, ..Default::default() }
    }
}
