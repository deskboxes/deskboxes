// Sample data for the gallery's pictures (tools/art/gallery.py).
impl Sys {
    /// Two graphics cards with the last minute of each.
    pub(super) fn art_cards(&mut self, load: [VecDeque<f32>; 2]) {
        self.gpu.made_up(&["GeForce", "Radeon"]);
        self.gpus = self.cards().into_iter().map(|c| c.id).zip(load.clone()).collect();
        self.gpus.insert(String::new(), load[0].iter().zip(&load[1]).map(|(a, b)| a.max(*b)).collect());
    }

    pub(super) fn art_disk(&mut self) {
        self.disks.insert("C:".into(), (Instant::now(), (612_000_000_000, 1_000_000_000_000)));
    }
}
