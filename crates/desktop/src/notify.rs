//! Windows notifications for the to-do lists' reminders. Deskboxes is no packaged app, so Windows
//! knows it by a key of the user's (`deskboxes_shell::NOTIFY_KEY`: its name and picture), written
//! before the first one and removed when Deskboxes is. "Snooze" and "Dismiss" are Windows' own
//! buttons: a snoozed one comes back without Deskboxes doing anything.

use windows::core::{h, HSTRING};
use windows::Data::Xml::Dom::XmlDocument;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};

/// Show `title` over `text`, with a list of how long to snooze (10 minutes, an hour, a day, in
/// the user's language). On a thread of its own: the first one takes Windows a while.
pub fn reminder(title: &str, text: &str, snooze: [&'static str; 3]) {
    let xml = toast(title, text, snooze);
    let made = std::thread::Builder::new().name("dbx-notify".into()).spawn(move || {
        let _com = deskboxes_shell::com_mta();
        if let Err(e) = register().and_then(|()| show(&xml)) {
            log::warn!("notification not shown: {e}");
        }
    });
    if let Err(e) = made {
        log::warn!("notification: no thread: {e}");
    }
}

fn register() -> windows::core::Result<()> {
    use deskboxes_shell::reg;
    let key = deskboxes_shell::NOTIFY_KEY;
    if reg::get_string(key, "DisplayName").as_deref() != Some("Deskboxes") {
        reg::set_string(key, "DisplayName", "Deskboxes")?;
    }
    let icon = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("menu-logo.png"))).filter(|p| p.is_file());
    if let Some(p) = icon.map(|p| p.display().to_string()) {
        if reg::get_string(key, "IconUri").as_deref() != Some(p.as_str()) {
            reg::set_string(key, "IconUri", &p)?;
        }
    }
    Ok(())
}

fn show(xml: &str) -> windows::core::Result<()> {
    let doc = XmlDocument::new()?;
    doc.LoadXml(&HSTRING::from(xml))?;
    let id = deskboxes_shell::NOTIFY_KEY.rsplit('\\').next().unwrap_or_default();
    let t = ToastNotification::CreateToastNotification(&doc)?;
    t.SetGroup(h!("todo"))?;
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(id))?.Show(&t)
}

fn escaped(s: &str) -> String {
    // (Control characters are not allowed in XML at all.)
    s.chars().filter(|c| !c.is_control()).fold(String::new(), |mut o, c| {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            _ => o.push(c),
        }
        o
    })
}

fn toast(title: &str, text: &str, snooze: [&str; 3]) -> String {
    let choices: String = ["10", "60", "1440"].iter().zip(snooze).map(|(m, t)| format!("<selection id=\"{m}\" content=\"{}\"/>", escaped(t))).collect();
    format!(
        "<toast scenario=\"reminder\"><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual>\
         <actions><input id=\"snooze\" type=\"selection\" defaultInput=\"10\">{choices}</input>\
         <action activationType=\"system\" arguments=\"snooze\" hint-inputId=\"snooze\" content=\"\"/>\
         <action activationType=\"system\" arguments=\"dismiss\" content=\"\"/></actions></toast>",
        escaped(title),
        escaped(text)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Through Windows itself, without a popup (it goes to the notification center and is taken out
    /// again): `cargo test -p deskboxes -- --ignored reaches_windows --nocapture`.
    #[test]
    #[ignore]
    fn a_reminder_reaches_windows() {
        let _com = deskboxes_shell::com_mta();
        register().unwrap();
        let id = HSTRING::from(deskboxes_shell::NOTIFY_KEY.rsplit('\\').next().unwrap());
        let doc = XmlDocument::new().unwrap();
        doc.LoadXml(&HSTRING::from(toast("Deskboxes test", "Home · 18:00", ["10 minutes", "1 hour", "1 day"]))).unwrap();
        let t = ToastNotification::CreateToastNotification(&doc).unwrap();
        t.SetTag(h!("dbx-test")).unwrap();
        t.SetGroup(h!("todo")).unwrap();
        t.SetSuppressPopup(true).unwrap();
        let notifier = ToastNotificationManager::CreateToastNotifierWithId(&id).unwrap();
        // (Not known to Windows until the first one was shown.)
        println!("allowed before: {:?} (0 = yes)", notifier.Setting());
        notifier.Show(&t).unwrap();
        let history = ToastNotificationManager::History().unwrap();
        let there = || history.GetHistoryWithId(&id).unwrap().into_iter().any(|t| t.Tag().is_ok_and(|x| x == "dbx-test"));
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !there() && std::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let got = there();
        println!("allowed after: {:?}", notifier.Setting());
        history.RemoveGroupedTagWithId(h!("dbx-test"), h!("todo"), &id).unwrap();
        assert!(got, "Windows did not take it");
        println!("in the notification center, and taken out again");
    }

    #[test]
    fn a_task_with_any_text_is_valid_xml() {
        let _com = deskboxes_shell::com_mta();
        let xml = toast("Tom & <Jerry> \"9\" \u{1}ż", "Home · 18:00", ["10 minutes", "1 hour", "1 day"]);
        let doc = XmlDocument::new().unwrap();
        doc.LoadXml(&HSTRING::from(&xml)).unwrap();
        let first = doc.GetElementsByTagName(h!("text")).unwrap().Item(0).unwrap().InnerText().unwrap();
        assert_eq!(first, "Tom & <Jerry> \"9\" ż");
    }
}
