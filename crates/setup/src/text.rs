//! Setup's own strings, English and Polish (Windows' display language picks; `--lang en|pl`
//! overrides). Wording follows the app's: a box is "pole" in Polish, the settings window is
//! "Deskboxes settings" / "Ustawienia Deskboxes".

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    En,
    Pl,
}

impl Lang {
    pub fn detect(arg: Option<&str>) -> Lang {
        match arg {
            Some("pl") => return Lang::Pl,
            Some("en") => return Lang::En,
            _ => {}
        }
        let id = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() };
        if id & 0x3ff == 0x15 {
            Lang::Pl
        } else {
            Lang::En
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum T {
    WindowInstall,
    WindowUninstall,
    Tagline,
    Version,
    VersionUpdate,
    Location,
    Change,
    PickFolder,
    Autostart,
    StartMenu,
    StartMenuDesc,
    Nilesoft,
    NilesoftDesc,
    Footnote,
    RunningNote,
    AdminNote,
    WhatsSent,
    PrivacyPolicy,
    Cancel,
    Next,
    Back,
    Install,
    Update,
    Reinstall,
    Installing,
    Updating,
    StepClosing,
    StepCopying,
    StepRegistering,
    StepStarting,
    DoneTitle,
    DoneUpdated,
    DoneText,
    LaunchNow,
    LaunchNowDesc,
    Finish,
    Close,
    ErrorTitle,
    ErrorUninstallTitle,
    Details,
    TryAgain,
    ErrNoPayload,
    ErrShortcut,
    ErrFilesLeft,
    ErrManifest,
    ErrRunning,
    ErrLocation,
    UninstallTitle,
    UninstallText,
    RemoveData,
    RemoveDataDesc,
    UninstallButton,
    Uninstalling,
    StepRestoring,
    StepRemoving,
    StepCleanup,
    UninstalledTitle,
    UninstalledText,
    DataKept,
    DataRemoved,
    NotInstalled,
    OldWindowsTitle,
    OldWindowsText,
    Win10Note,
    On,
    Off,
    ShortcutDesc,
    InstallTitle,
    UpdateTitle,
    WorkText,
    Percent,
    ReinstallTitle,
    VersionSame,
}

pub fn t(l: Lang, k: T) -> &'static str {
    use T::*;
    let (en, pl) = match k {
        WindowInstall => ("Deskboxes Setup", "Instalator Deskboxes"),
        WindowUninstall => ("Uninstall Deskboxes", "Odinstaluj Deskboxes"),
        Tagline => (
            "Boxes, tabs and quick search for your desktop icons. Your files stay in the Desktop folder.",
            "Pola, karty i szybkie wyszukiwanie dla ikon pulpitu. Pliki zostają w folderze Pulpit.",
        ),
        Version => ("Version {}", "Wersja {}"),
        VersionUpdate => ("Version {} · you have {}", "Wersja {} · masz {}"),
        Location => ("Install location", "Miejsce instalacji"),
        Change => ("Change", "Zmień"),
        PickFolder => ("Choose where to install Deskboxes", "Wybierz miejsce instalacji Deskboxes"),
        Autostart => ("Start with Windows", "Uruchamiaj z systemem Windows"),
        StartMenu => ("Add to Start", "Dodaj do menu Start"),
        StartMenuDesc => ("Shows Deskboxes in the Start menu", "Pokazuje Deskboxes w menu Start"),
        Nilesoft => ("Use Nilesoft Shell menus", "Używaj menu Nilesoft Shell"),
        NilesoftDesc => (
            "Shows Nilesoft Shell's right-click menus on the desktop. You can change this later in Settings.",
            "Pokazuje menu Nilesoft Shell na pulpicie. Możesz to później zmienić w Ustawieniach.",
        ),
        Footnote => ("For your account only · {} MB", "Tylko dla twojego konta · {} MB"),
        RunningNote => ("Deskboxes will close during setup and open again afterwards.", "Deskboxes zamknie się na czas instalacji i otworzy się ponownie po jej zakończeniu."),
        Cancel => ("Cancel", "Anuluj"),
        Next => ("Next", "Dalej"),
        Back => ("Back", "Wstecz"),
        Install => ("Install", "Zainstaluj"),
        Update => ("Update", "Aktualizuj"),
        Reinstall => ("Reinstall", "Zainstaluj ponownie"),
        Installing => ("Installing Deskboxes", "Instalowanie Deskboxes"),
        Updating => ("Updating Deskboxes", "Aktualizowanie Deskboxes"),
        StepClosing => ("Closing Deskboxes", "Zamykanie Deskboxes"),
        StepCopying => ("Copying files ({} of {})", "Kopiowanie plików ({} z {})"),
        StepRegistering => ("Adding Deskboxes to Windows", "Dodawanie Deskboxes do systemu Windows"),
        StepStarting => ("Starting Deskboxes", "Uruchamianie Deskboxes"),
        DoneTitle => ("Deskboxes is installed", "Deskboxes jest zainstalowany"),
        DoneUpdated => ("Deskboxes is up to date", "Deskboxes jest zaktualizowany"),
        DoneText => (
            "To change its settings, right-click the desktop and choose Deskboxes › Deskboxes settings.",
            "Aby zmienić ustawienia, kliknij pulpit prawym przyciskiem i wybierz Deskboxes › Ustawienia Deskboxes.",
        ),
        LaunchNow => ("Open Deskboxes now", "Otwórz Deskboxes teraz"),
        LaunchNowDesc => ("Your desktop icons switch to Deskboxes", "Ikony pulpitu przejmie Deskboxes"),
        Finish => ("Finish", "Zakończ"),
        Close => ("Close", "Zamknij"),
        ErrorTitle => ("Setup couldn't finish", "Instalacja nie została ukończona"),
        ErrorUninstallTitle => ("Deskboxes couldn't be removed", "Nie udało się usunąć Deskboxes"),
        Details => ("Details: {}", "Szczegóły: {}"),
        TryAgain => ("Try again", "Spróbuj ponownie"),
        ErrNoPayload => (
            "This copy of the installer has no files to install. Build the full installer with build.ps1 ‑Installer.",
            "Ta kopia instalatora nie zawiera plików do zainstalowania. Pełny instalator tworzy build.ps1 ‑Installer.",
        ),
        ErrRunning => (
            "Deskboxes couldn't be closed. Turn it off in Deskboxes settings › General, then try again.",
            "Nie udało się zamknąć Deskboxes. Wyłącz go w Ustawieniach Deskboxes › Ogólne i spróbuj ponownie.",
        ),
        ErrShortcut => ("Deskboxes was installed, but couldn't be added to the Start menu. Try again, or open Deskboxes from its folder.", "Deskboxes został zainstalowany, ale nie udało się dodać go do menu Start. Spróbuj ponownie albo otwórz Deskboxes z jego folderu."),
        ErrManifest => ("Couldn't verify the installed files from {}. Nothing was uninstalled. Repair the installation, then try again.", "Nie można potwierdzić listy zainstalowanych plików w {}. Niczego nie odinstalowano. Napraw instalację i spróbuj ponownie."),
        ErrFilesLeft => ("{} files couldn't be removed, for example {}. Close any program that uses them and run the uninstaller again. Your layouts and settings were kept.", "Nie udało się usunąć plików: {}, na przykład {}. Zamknij programy, które ich używają, i uruchom deinstalator ponownie. Twoje układy i ustawienia zostały zachowane."),
        ErrLocation => ("Deskboxes can't be installed in this folder. Choose another location.", "Nie można zainstalować Deskboxes w tym folderze. Wybierz inne miejsce."),
        UninstallTitle => ("Uninstall Deskboxes", "Odinstaluj Deskboxes"),
        UninstallText => (
            "Your normal desktop icons come back. Your files are not deleted.",
            "Wrócą zwykłe ikony pulpitu. Twoje pliki nie zostaną usunięte.",
        ),
        RemoveData => ("Also remove my boxes and settings", "Usuń też moje pola i ustawienia"),
        RemoveDataDesc => (
            "Includes saved layouts and backups. If you keep them, your boxes are back when you install Deskboxes again.",
            "Także zapisane układy i kopie zapasowe. Jeśli je zachowasz, pola wrócą po ponownej instalacji.",
        ),
        UninstallButton => ("Uninstall", "Odinstaluj"),
        Uninstalling => ("Removing Deskboxes", "Usuwanie Deskboxes"),
        StepRestoring => ("Bringing back the desktop icons", "Przywracanie ikon pulpitu"),
        StepRemoving => ("Removing files", "Usuwanie plików"),
        StepCleanup => ("Removing Deskboxes from Windows", "Usuwanie Deskboxes z systemu Windows"),
        UninstalledTitle => ("Deskboxes was removed", "Deskboxes został usunięty"),
        UninstalledText => ("Your normal desktop icons are back.", "Wróciły zwykłe ikony pulpitu."),
        DataKept => ("Your boxes and settings were kept.", "Twoje pola i ustawienia zostały zachowane."),
        DataRemoved => ("Your boxes and settings were removed too.", "Twoje pola i ustawienia również zostały usunięte."),
        NotInstalled => ("Deskboxes is not installed.", "Deskboxes nie jest zainstalowany."),
        OldWindowsTitle => ("This version of Windows is too old", "Ta wersja Windows jest za stara"),
        OldWindowsText => (
            "Deskboxes needs Windows 11 or Windows 10.",
            "Deskboxes wymaga systemu Windows 11 lub Windows 10.",
        ),
        AdminNote => (
            "Windows will ask for administrator permission. Deskboxes needs it only to add “Turn on Deskboxes” to the desktop's right-click menu. If you say no, you can turn it on from the Start menu instead.",
            "Windows poprosi o uprawnienia administratora. Są potrzebne tylko do dodania „Włącz Deskboxes” do menu pulpitu. Jeśli odmówisz, włączysz Deskboxes z menu Start.",
        ),
        WhatsSent => ("What's sent", "Co jest wysyłane"),
        PrivacyPolicy => ("Privacy policy", "Polityka prywatności"),
        Win10Note => (
            "Deskboxes is made for Windows 11. Some things may look wrong or not work on Windows 10.",
            "Deskboxes jest stworzony dla systemu Windows 11. W Windows 10 niektóre rzeczy mogą źle wyglądać lub nie działać.",
        ),
        On => ("On", "Włączone"),
        Off => ("Off", "Wyłączone"),
        ShortcutDesc => ("Boxes, tabs and quick search for your desktop", "Pola, karty i szybkie wyszukiwanie na pulpicie"),
        InstallTitle => ("Install Deskboxes", "Zainstaluj Deskboxes"),
        UpdateTitle => ("Update Deskboxes", "Zaktualizuj Deskboxes"),
        WorkText => ("This takes a few seconds.", "To potrwa kilka sekund."),
        Percent => ("{}%", "{}%"),
        ReinstallTitle => ("Reinstall Deskboxes", "Zainstaluj ponownie Deskboxes"),
        VersionSame => ("Version {} · already installed", "Wersja {} · już zainstalowana"),
    };
    match l {
        Lang::En => en,
        Lang::Pl => pl,
    }
}

/// The app's own words (the usage ping's page says the same as the app's question).
pub fn app(l: Lang, k: deskboxes_i18n::S) -> &'static str {
    let l = match l {
        Lang::En => deskboxes_i18n::Lang::En,
        Lang::Pl => deskboxes_i18n::Lang::Pl,
    };
    deskboxes_i18n::t(l, k)
}

/// `t` with each `{}` replaced by the next argument.
pub fn tf(l: Lang, k: T, args: &[&str]) -> String {
    let mut out = String::new();
    let mut it = args.iter();
    let mut rest = t(l, k);
    while let Some(i) = rest.find("{}") {
        out.push_str(&rest[..i]);
        out.push_str(it.next().copied().unwrap_or(""));
        rest = &rest[i + 2..];
    }
    out.push_str(rest);
    out
}
