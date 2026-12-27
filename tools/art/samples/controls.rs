// Sample data for the gallery's pictures (tools/art/gallery.py).
impl State {
    /// `out`: the outputs' names, the one in use first.
    pub(super) fn sample(volume: u8, brightness: u8, out: [&str; 2]) -> Self {
        let list = out.iter().enumerate().map(|(i, n)| sound::Output { id: i.to_string(), name: n.to_string(), worn: i == 0 }).collect();
        State { volume: Some(Audio { percent: volume, mute: false }), brightness: Some(brightness), got_audio: true, got_hardware: true, outputs: sound::Outputs { list, now: Some(0) }, ..Default::default() }
    }
}
