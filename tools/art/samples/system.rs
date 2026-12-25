// Sample data for the gallery's pictures (tools/art/gallery.py).
impl Sys {
    pub(super) fn art_disk(&mut self) {
        self.disks.insert("C:".into(), (Instant::now(), (612_000_000_000, 1_000_000_000_000)));
    }
}
