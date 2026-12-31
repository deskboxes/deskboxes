//! Attribute an installed app by the identity of its window, never its title or browser tabs.
use super::*;
use std::collections::BTreeSet;
use std::io::Read;
use windows::ApplicationModel::AppInfo;
use windows::Data::Xml::Dom::{XmlDocument, XmlLoadSettings};
use windows::Storage::Streams::DataWriter;

#[derive(Default)]
pub(super) struct AppNames {
    pub(super) names: BTreeMap<String, String>,
    // Only VERIFIED ordinary packages; transient lookup/registration failures are retried.
    ordinary_packages: BTreeSet<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Registration { Shortcut, Package }

enum Lookup { Named(String), NotHosted, Unavailable }

fn uuid(s: &str) -> bool {
    s.len() == 36 && s.bytes().enumerate().all(|(i,b)| {
        if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_hexdigit() }
    })
}

fn family(s: &str) -> bool {
    let Some((name, publisher)) = s.rsplit_once('_') else { return false };
    (3..=50).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b,b'.'|b'-'))
        && publisher.len() == 13 && publisher.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn app_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b,b'.'|b'-'))
}

fn registration(id: &str, mozilla_window: impl FnOnce() -> bool) -> Option<Registration> {
    // A shell parsing name is also an icon source after a restart. Never pass a path, URI or
    // arbitrary colon through to the shell. Only the exact secondary-tile grammar permits ':'.
    if id.is_empty() || id.encode_utf16().count() > 128 || id.contains(['\\','/','*','?','"','<','>','|'])
        || id.chars().any(char::is_control) { return None; }
    let lower = id.to_ascii_lowercase();
    if let Some((pfn, suffix)) = lower.split_once('!') {
        if !family(pfn) { return None; }
        if let Some(tile) = suffix.strip_prefix("app:taskbartab-") {
            return (uuid(tile) && mozilla_window()).then_some(Registration::Shortcut);
        }
        // Verify this app (not just some other entry in the same package) is hosted.
        return app_id(suffix).then_some(Registration::Package);
    }
    if lower.contains(':') { return None; }
    if let Some((browser, rest)) = lower.split_once("._crx_") {
        // Chromium can shorten the app component to make room for a profile suffix.
        let app = rest.split('.').next()?;
        return (!browser.is_empty() && (1..=32).contains(&app.len()) && app.bytes().all(|b| matches!(b,b'a'..=b'p')))
            .then_some(Registration::Shortcut);
    }
    // Firefox's unpackaged taskbar tabs use a plain UUID. A native app may also use a UUID:
    // require a Gecko top-level window AND a registered display name. Firefox profiles use
    // a different group ID. PWAsForFirefox publishes a per-install ULID under its own prefix.
    if uuid(&lower) { return mozilla_window().then_some(Registration::Shortcut); }
    lower.strip_prefix("filips.firefoxpwa.").filter(|s| s.len() == 26 && matches!(s.as_bytes()[0],b'0'..=b'7')
        && s.bytes().all(|b| b"0123456789abcdefghjkmnpqrstvwxyz".contains(&b))).map(|_| Registration::Shortcut)
}

fn display_name(name: &str, id: &str) -> Option<String> {
    let n = name.trim();
    (!n.is_empty() && !n.starts_with('@') && !n.eq_ignore_ascii_case(id)
        && !n.to_ascii_lowercase().starts_with("shell:appsfolder\\")).then(|| n.to_owned())
}

fn resolve(
    id: &str, names: &mut AppNames, mozilla_window: impl FnOnce() -> bool,
    lookup: impl FnOnce(Registration) -> Lookup,
) -> Option<(String, String)> {
    let kind = registration(id, mozilla_window)?;
    if kind == Registration::Package && names.ordinary_packages.contains(id) { return None; }
    let path = format!("{WEB_APP_PREFIX}{id}");
    if let Some(name) = names.names.get(&path) { return Some((path, name.clone())); }
    match lookup(kind) {
        Lookup::Named(raw) => {
            let name = display_name(&raw, id)?;
            names.names.insert(path.clone(), name.clone());
            Some((path, name))
        }
        Lookup::NotHosted => {
            if kind == Registration::Package { names.ordinary_packages.insert(id.to_owned()); }
            None
        }
        Lookup::Unavailable => None,
    }
}

// Read only the registered application's local manifest, not the browser profile. A native
// packaged browser also has a PFN!App AUMID; a package-shaped ID or different name is not
// sufficient. HostId is the Windows hosted-app contract; StartPage covers older web packages.
const MAX_MANIFEST: usize = 2 * 1024 * 1024;

fn hosted_entry(bytes: &[u8], app: &str) -> Option<bool> {
    if !app_id(app) || bytes.len() > MAX_MANIFEST { return None; }
    let settings = XmlLoadSettings::new().ok()?;
    settings.SetProhibitDtd(true).ok()?;
    settings.SetResolveExternals(false).ok()?;
    settings.SetMaxElementDepth(64).ok()?;
    let writer = DataWriter::new().ok()?;
    writer.WriteBytes(bytes).ok()?;
    let doc = XmlDocument::new().ok()?;
    doc.LoadXmlFromBufferWithSettings(&writer.DetachBuffer().ok()?, &settings).ok()?;
    // The application ID is from the OS registration and restricted above before interpolation.
    let query = format!("/*[local-name()='Package']/*[local-name()='Applications']/*[local-name()='Application' and @Id='{app}']");
    let node = doc.SelectSingleNode(&HSTRING::from(query)).ok()?;
    let hosted = node.SelectNodes(&HSTRING::from("@*[local-name()='HostId' and namespace-uri()='http://schemas.microsoft.com/appx/manifest/uap/windows10/10' and string-length(.)>0] | @StartPage[string-length(.)>0]")).ok()?;
    Some(hosted.Length().ok()? > 0)
}

fn package(id: &str) -> Option<Lookup> {
    let info = AppInfo::GetFromAppUserModelId(&HSTRING::from(id)).ok()?;
    if !info.AppUserModelId().ok()?.to_string().eq_ignore_ascii_case(id) { return None; }
    let path = info.Package().ok()?.InstalledPath().ok()?.to_os_string();
    let mut bytes = Vec::new();
    std::fs::File::open(Path::new(&path).join("AppxManifest.xml")).ok()?
        .take((MAX_MANIFEST + 1) as u64).read_to_end(&mut bytes).ok()?;
    if !hosted_entry(&bytes, &info.Id().ok()?.to_string())? { return Some(Lookup::NotHosted); }
    let name = info.DisplayInfo().and_then(|d| d.DisplayName()).ok().and_then(|s| display_name(&s.to_string(), id))
        .or_else(|| super::super::media::start_menu_name(id));
    Some(name.map_or(Lookup::Unavailable, Lookup::Named))
}

pub(super) fn web_app(hwnd: HWND, names: &mut AppNames) -> Option<(String, String)> {
    let store: IPropertyStore = unsafe { SHGetPropertyStoreForWindow(hwnd) }.ok()?;
    let id = unsafe { store.GetValue(&APP_ID) }.ok()?.to_string();
    resolve(&id, names, || {
        let mut class = [0u16; 64];
        let n = unsafe { GetClassNameW(hwnd, &mut class) }.max(0) as usize;
        String::from_utf16_lossy(&class[..n]).eq_ignore_ascii_case("MozillaWindowClass")
    }, |kind| match kind {
        Registration::Package => package(&id).unwrap_or(Lookup::Unavailable),
        Registration::Shortcut => {
            let name = super::super::media::start_menu_name(&id).and_then(|s| display_name(&s,&id)).or_else(|| {
                let text = unsafe { store.GetValue(&APP_NAME) }.ok()?.to_string();
                display_name(&text,&id)
            });
            name.map_or(Lookup::Unavailable, Lookup::Named)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const YOUTUBE: &str = "example.video-1234ABCD_0123456789abc!App";
    const UUID: &str = "00000000-0000-4000-8000-000000000001";
    // These are Windows identity/registration fields, not visits, titles or browsing records.
    fn known(id: &str, gecko: bool, kind: Registration, label: &str) -> Option<(String, String)> {
        resolve(id, &mut AppNames::default(), || gecko, |actual| {
            assert_eq!(actual, kind);
            Lookup::Named(label.to_owned())
        })
    }

    #[test]
    fn edge_same_process_ordinary_and_installed_youtube_keep_exact_time() {
        // Simulate two windows that use the same Edge process but have different registered IDs.
        let browser = (r"C:\fixture\msedge.exe".into(), "Microsoft Edge".into());
        let ordinary = known("MSEdge", false, Registration::Shortcut, "Microsoft Edge").unwrap_or_else(|| browser.clone());
        let pwa = known(YOUTUBE, false, Registration::Package, "YouTube").unwrap_or_else(|| browser.clone());
        let mut h = History::new();
        let at = |t| Sample { tick: t, input: t, day: 50, day_ms: t, active: true };
        let row = || AppTotal { name: browser.1.clone(), millis: 60_000, app: None };
        h.entry(date(50)).or_default().insert(browser.0.clone(), row());
        for (i, app) in [&ordinary, &pwa, &pwa].into_iter().enumerate() {
            let t = i as u64 * 2_000;
            assert!(record(&mut h, app, at(t), at(t + 2_000)));
        }
        let restored: History = serde_json::from_slice(&serde_json::to_vec(&h).unwrap()).unwrap();
        let today = &restored[&date(50)];
        assert_eq!(today[&browser.0].millis, 62_000, "do not charge installed YouTube to Edge or rewrite its old minute");
        let yt = &today[&format!("{WEB_APP_PREFIX}{YOUTUBE}")];
        assert_eq!((yt.name.as_str(), yt.millis, today.len()), ("YouTube", 4_000, 2));
        assert_eq!(today.values().map(|a| a.millis).sum::<u64>(), 66_000);
    }

    #[test]
    fn gecko_taskbar_apps_use_the_registered_window_not_browser_profile_or_titles() {
        for id in [UUID.to_owned(), format!("Mozilla.Firefox_n80bbvh6b1yt2!App:taskbartab-{UUID}"),
                   "filips.firefoxpwa.00000000000000000000000001".into()] {
            assert_eq!(known(&id,true,Registration::Shortcut,"Maps"),Some((format!("{WEB_APP_PREFIX}{id}"),"Maps".into())));
        }
        assert!(known(UUID,false,Registration::Shortcut,"Unrelated native app").is_none());
        assert!(known("308046B0AF4A39CB",true,Registration::Shortcut,"Firefox").is_none());
    }

    #[test]
    fn chromium_window_convention_is_not_a_browser_executable_allowlist() {
        for prefix in ["Chrome","MSEdge","Brave","Vivaldi","Opera","Chromium","OtherBrowser"] {
            for suffix in ["._crx_abcdefghijklmnopabcdefghijklmnop","._crx_abcdefghijklmno.UserData.Profile2"] {
                let id = format!("{prefix}{suffix}");
                assert_eq!(known(&id, false, Registration::Shortcut,"Mail"),
                    Some((format!("{WEB_APP_PREFIX}{id}"),"Mail".into())));
            }
            assert!(known(&format!("{prefix}.UserData.Profile2"), false, Registration::Shortcut,"Mail").is_none());
        }
    }

    #[test]
    fn only_a_hosted_application_in_its_own_manifest_is_classified() {
        let _com = deskboxes_shell::com_mta(); // local XML buffer only, no window or device
        let xml = br#"<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10"
            xmlns:host="http://schemas.microsoft.com/appx/manifest/uap/windows10/10" xmlns:other="urn:other">
            <Applications>
            <Application Id="Native" Executable="browser.exe"/>
            <Application Id="App" host:HostId="PWA"/>
            <Application Id="OtherRuntime" host:HostId="OtherBrowserRuntime"/>
            <Application Id="Legacy" StartPage="local.html"/>
            <Application Id="NotAHost" other:HostId="PWA"/>
            </Applications></Package>"#;
        for id in ["App","OtherRuntime","Legacy"] { assert_eq!(hosted_entry(xml,id),Some(true),"{id}"); }
        for id in ["Native","NotAHost"] { assert_eq!(hosted_entry(xml,id),Some(false),"{id}"); }
        assert_eq!(hosted_entry(xml,"Missing"),None);
        assert_eq!(hosted_entry(xml,"App' or @Id='Native"),None);
        assert_eq!(hosted_entry(b"not xml","App"),None);
        assert_eq!(hosted_entry(b"<!DOCTYPE Package [<!ENTITY x 'test'>]><Package/>","App"),None);
    }

    #[test]
    fn ordinary_packages_bad_ids_and_unavailable_registration_do_not_invent_apps() {
        let mut names = AppNames::default();
        let package = "Vendor.Browser_8wekyb3d8bbwe!App";
        assert!(resolve(package,&mut names,||false,|k| {
            assert_eq!(k,Registration::Package); Lookup::NotHosted
        }).is_none());
        assert!(resolve(package,&mut names,||false,|_|panic!("reopened ordinary package")).is_none());
        for id in ["", "MSEdge", "Chrome.Profile.2", "file:///C:/test", r"folder\chrome._crx_a",
                   "a._crx_a:bad", "Wrong!App", "Bad._crx_123", "Mozilla.Firefox_8wekyb3d8bbwe!App:arbitrary",
                   "filips.firefoxpwa.abc", "01234567-aaaa-aaaa-aaaa-xyz", "x._crx_a\n"] {
            assert!(resolve(id,&mut names,||false,|_|panic!("unexpected resolution of {id}")).is_none());
        }
        let id = "OtherBrowser._CRX_ABCDEFGHIJKLMNOP";
        assert!(resolve(id,&mut names,||false,|_|Lookup::Unavailable).is_none());
        for raw in [" @resource ", "", id] {
            assert!(resolve(id,&mut names,||false,|_|Lookup::Named(raw.into())).is_none());
        }
        let mail = resolve(id,&mut names,||false,|_|Lookup::Named("Mail".into())).unwrap();
        assert_eq!(resolve(id,&mut names,||false,|_|panic!("duplicate shell query")),Some(mail.clone()));
        let news = known("OtherBrowser._crx_bbbbbbbb",false,Registration::Shortcut,"Mail").unwrap();
        assert_ne!(mail.0,news.0,"separate registered apps may have identical display names");
    }

    /// Opt-in smoke test of Windows' installed app registration. No browser, hook, screen time
    /// collection, HWND, renderer or GPU. Both variables must designate one known installed app.
    #[test]
    #[ignore = "set DESKBOXES_TEST_PWA_ID and DESKBOXES_TEST_PWA_NAME to an installed hosted PWA"]
    fn registered_hosted_app_uses_its_real_windows_app_info() {
        let _com = deskboxes_shell::com_mta();
        let id = std::env::var("DESKBOXES_TEST_PWA_ID").unwrap();
        let name = std::env::var("DESKBOXES_TEST_PWA_NAME").unwrap();
        let app = resolve(&id,&mut AppNames::default(),||false,|k| {
            assert_eq!(k,Registration::Package);
            package(&id).unwrap_or(Lookup::Unavailable)
        });
        assert_eq!(app,Some((format!("{WEB_APP_PREFIX}{id}"),name)));
    }
}
