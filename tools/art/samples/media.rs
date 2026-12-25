// Sample data for the gallery's pictures (tools/art/gallery.py).
impl MediaState {
    pub(super) fn sample(gpu: &r::Gpu, cover: &std::path::Path, ms: i64, song: usize) -> Result<Self, Box<dyn std::error::Error>> {
        let image = super::data::decode_bytes(&std::fs::read(cover)?, (600, 600)).map_err(|e| format!("{e:?}"))?;
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_millis() as i64;
        let playing = Playing {
            app: "Spotify".into(),
            title: ["Northern Lights", "Paper Boats"][song].into(),
            artist: ["Aurora Lane", "Juniper Hall"][song].into(),
            playing: true,
            can_prev: true,
            can_next: true,
            can_toggle: true,
            can_seek: true,
            pos: [83_000, 0][song] + ms,
            at: now,
            end: 214_000,
            ..Default::default()
        };
        Ok(MediaState { now: Some(playing), art: Some(style::Artwork::new(gpu, &image)?), ..Default::default() })
    }
}
