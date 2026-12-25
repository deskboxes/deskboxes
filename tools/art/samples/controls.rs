// Sample data for the gallery's pictures (tools/art/gallery.py).
impl State {
    pub(super) fn sample(volume: u8, brightness: u8) -> Self {
        State { volume: Some(Audio { percent: volume, mute: false }), brightness: Some(brightness), got_audio: true, got_hardware: true, ..Default::default() }
    }
}
