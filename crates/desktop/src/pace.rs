//! How long everything that moves takes, and how it moves: these four lengths, Windows 11's own, and
//! `app::ease_out`. The same kind of change takes the same time everywhere. No length is chosen beside
//! a widget: there were more than forty of those, of twenty-five lengths, and nothing felt like one app.
//!
//! Apart from these: what goes by something else (the words of a song by the music, a photo giving way to the
//! next, the calendar going out to the year as Windows' does, a box blending into the wallpaper).

/// A shade: what is pointed at, pressed.
pub const QUICK: f32 = 0.083;
/// A change in its place: a list, a tab, a field, a number, scrolling. A tooltip. And whatever goes away.
pub const NORMAL: f32 = 0.167;
/// Something large comes: a panel, a widget, the sidebar.
pub const LARGE: f32 = 0.25;
/// Something goes across the screen.
pub const SCREEN: f32 = 0.333;

#[cfg(test)]
mod tests {
    /// A new animation takes its length from here.
    #[test]
    fn no_length_is_chosen_beside_a_widget() {
        // (By the music, the next photo, Windows' calendar and the wallpaper; the others are waits, not motion.)
        const OWN: [&str; 14] = ["TURN_S", "FAR_S", "LIGHT_S", "LEAVE_S", "ZOOM_S", "SETTLED_S", "OUT_OF_WALL_S", "INTO_WALL_S", "BOUNCE_EXTRA_S", "EDGE_HOLD_S", "FLASH_S", "WHEEL_S", "TOAST_S", "STAY_S"];
        fn look(dir: &std::path::Path, found: &mut Vec<String>) {
            for f in std::fs::read_dir(dir).unwrap().flatten().map(|f| f.path()) {
                if f.is_dir() {
                    look(&f, found);
                } else if f.extension().is_some_and(|e| e == "rs") {
                    let text = std::fs::read_to_string(&f).unwrap();
                    for l in text.lines().filter(|l| l.contains("const ") && l.contains("_S: f32 = ")) {
                        let (name, value) = l.split_once("const ").unwrap().1.split_once(": f32 = ").unwrap();
                        if value.starts_with(|c: char| c.is_ascii_digit()) && !OWN.contains(&name) && !(name == "FADE_S" && f.ends_with("photos.rs")) && !(name == "IN_S" && f.ends_with("weather.rs")) {
                            found.push(format!("{}: {name} = {value}", f.display()));
                        }
                    }
                }
            }
        }
        let mut found = vec![];
        look(std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/src")), &mut found);
        assert!(found.is_empty(), "take one of the four in pace.rs: {found:#?}");
    }
}
