//! The opt-in usage ping (docs/PRIVACY.md): the one-time question after an update, the switch in
//! Settings › General, and the daily ping, sent by the update check's thread when it looks whether
//! an update check is due (no thread or timer of its own). What is sent: `deskboxes_shell::telemetry`.

use crate::app::App;
use deskboxes_core::TelemetrySettings;
use deskboxes_i18n::{t, S};
use deskboxes_shell::{reg, telemetry};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const DAY: u64 = 24 * 3600;
/// The install ID while the ping is on (None: off).
static ID: Mutex<Option<String>> = Mutex::new(None);
/// Beta versions on: the ping says how many times each part crashed (`telemetry::Crashes`).
static CRASHES: AtomicBool = AtomicBool::new(false);

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn last_file(dir: &Path) -> PathBuf {
    dir.join("last-ping")
}

/// Due now: a day since the last one that got through (a clock set back counts too).
fn due(last: u64, now: u64) -> bool {
    last == 0 || now < last || now - last >= DAY
}

/// The settings as they are now, for the update thread. Off: when the last ping was is forgotten
/// too. `beta`: betas are turned on; crash counts go with the ping only while a beta runs, too
/// (docs/PRIVACY.md: a regular version never sends them).
pub fn set(dir: &Path, s: &TelemetrySettings, beta: bool) {
    CRASHES.store(sends_crashes(beta), Ordering::SeqCst);
    let id = Some(s.id.clone()).filter(|id| s.on && !id.is_empty());
    let enabled = id.is_some();
    let mut g = ID.lock().unwrap_or_else(|p| p.into_inner());
    if !enabled {
        let _ = std::fs::remove_file(last_file(dir));
    }
    *g = id;
    drop(g);
    if enabled {
        crate::update::notify_config();
    }
}

/// Whether crash counts go with the ping: betas turned on, and a beta running.
pub fn sends_crashes(beta_on: bool) -> bool {
    beta_on && crate::update::beta()
}

pub fn enabled() -> bool {
    ID.lock().unwrap_or_else(|p| p.into_inner()).is_some()
}

fn id() -> Option<String> {
    ID.lock().unwrap_or_else(|p| p.into_inner()).clone()
}

/// Called by the update thread each time it wakes (hourly). One that fails is tried again then.
pub fn daily(dir: &Path) {
    let Some(me) = id() else { return };
    let last = std::fs::read_to_string(last_file(dir)).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0);
    if !due(last, now()) {
        return;
    }
    let crashes = CRASHES.load(Ordering::SeqCst).then(|| telemetry::crashes(dir));
    match telemetry::send(&me, crate::update::current(), false, crashes) {
        Ok(false) => {}
        Ok(true) => {
            log::info!("usage ping sent{}", crashes.map_or(String::new(), |c| format!(" (crashes {c:?})")));
            if crashes.is_some() {
                telemetry::forget_crashes(dir, crashes);
            }
            // (Not if it was turned off, or off and on again, meanwhile.)
            let g = ID.lock().unwrap_or_else(|p| p.into_inner());
            if g.as_deref() == Some(me.as_str()) {
                let _ = std::fs::create_dir_all(dir);
                let _ = std::fs::write(last_file(dir), now().to_string());
            }
        }
        Err(e) => log::info!("usage ping not sent: {e}"),
    }
}

/// Setup's answer, if there is one, into the settings. Returns whether there was one.
pub fn take_setup_answer(s: &mut TelemetrySettings) -> bool {
    let Some(v) = reg::get_string(telemetry::SETUP_VALUE.0, telemetry::SETUP_VALUE.1) else { return false };
    s.set(telemetry::is_id(&v), || v.clone());
    true
}

pub fn forget_setup_answer() {
    reg::delete_value(telemetry::SETUP_VALUE.0, telemetry::SETUP_VALUE.1);
}

/// What Settings › General › See what's sent shows. `none`: what stands for the ID while there is
/// none.
pub fn shown_payload(s: &TelemetrySettings, none: &str, beta: Option<&Path>) -> String {
    telemetry::payload(if s.id.is_empty() { none } else { &s.id }, crate::update::current(), false, beta.map(telemetry::crashes))
}

impl App {
    /// The user's answer: from Settings or the one-time question.
    pub(crate) fn set_telemetry(&mut self, on: bool) {
        self.settings.telemetry.set(on, telemetry::new_id);
        log::info!("usage ping: {}", if self.settings.telemetry.on { "on" } else { "off" });
        // (Betas come only with it: off with it.)
        if !self.settings.telemetry.on && self.settings.update.beta {
            self.settings.update.beta = false;
            crate::update::set_beta(false);
            log::info!("beta versions: off with the usage ping");
        }
        set(&self.paths.update, &self.settings.telemetry, self.settings.update.beta);
        self.save_settings_soon();
        self.send_settings(false, None);
    }

    /// Beta versions on or off (Settings › Updates, after its warning; or on in a version before
    /// this one): the ping, with crash counts, comes and goes with them. Counting starts afresh.
    pub(crate) fn telemetry_for_beta(&mut self) {
        let beta = self.settings.update.beta;
        if self.settings.telemetry.for_beta(beta, telemetry::new_id) {
            log::info!("usage ping: {} with beta versions", if self.settings.telemetry.on { "on" } else { "off" });
            telemetry::forget_crashes(&self.paths.update, None);
            self.save_settings_soon();
        }
        set(&self.paths.update, &self.settings.telemetry, beta);
    }

    /// Deskboxes was updated from a version without the ping, and nobody asked yet: ask once,
    /// when the host is there and no other dialog is up. Closing the question is a no.
    /// (A fixture asks only with `DBX_TELEMETRY_ASK`, so test windows get no dialog.)
    pub(crate) fn telemetry_offer(&mut self) {
        let here = if self.args.desktop_dir.is_some() { std::env::var_os("DBX_TELEMETRY_ASK").is_some() } else { self.desktop_mode };
        if self.settings.telemetry.asked || self.settings.update.beta || !here || self.pages.dialog.is_some() {
            return;
        }
        let l = self.lang;
        // `even`: neither answer stands out, and only pressing Yes is a yes (not Enter).
        let body = serde_json::json!({
            "kind": "confirm", "even": true,
            "title": t(l, S::TelemetryTitle),
            "body": format!("{}\n\n{}", t(l, S::TelemetryBody), t(l, S::TelemetryChange)),
            "ok": t(l, S::TelemetryYes), "cancel": t(l, S::TelemetryNo),
        });
        self.open_dialog(crate::pages::Ask::Telemetry, body);
        if matches!(self.pages.dialog, Some((_, crate::pages::Ask::Telemetry))) {
            self.settings.telemetry.asked = true;
            self.save_settings_soon();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn once_a_day() {
        assert!(due(0, 1_000_000));
        assert!(!due(1_000_000, 1_000_000 + DAY - 1));
        assert!(due(1_000_000, 1_000_000 + DAY));
        assert!(due(2_000_000, 1_000_000));
    }

    #[test]
    fn shown_is_what_is_sent() {
        let mut s = TelemetrySettings::default();
        assert!(shown_payload(&s, "none yet", None).contains("none yet"));
        s.set(true, || "abc".into());
        assert_eq!(shown_payload(&s, "none yet", None), telemetry::payload("abc", crate::update::current(), false, None));
    }
}
