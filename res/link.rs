// Shared by the build scripts of deskboxes.exe and deskboxes-watchdog.exe (`include!`d).

/// The C runtime's vcruntime part linked in (as in setup; the Universal CRT is part of Windows):
/// one file less to open before the program runs. At sign-in each one costs: until Windows
/// Defender is up, every file a program opens waits for it (0.1–0.9 s on the dev PC).
fn static_vcruntime() {
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }
    for a in ["/NODEFAULTLIB:vcruntime.lib", "/NODEFAULTLIB:vcruntimed.lib", "/NODEFAULTLIB:libvcruntimed.lib", "/DEFAULTLIB:libvcruntime.lib", "/IGNORE:4098"] {
        println!("cargo:rustc-link-arg-bins={a}");
    }
}

/// Windows' DLLs loaded when they are first called, not before the program runs: those that are no
/// "known DLLs" (which Windows keeps mapped) are files to open.
#[allow(dead_code)]
fn delay_load(dlls: &[&str]) {
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }
    println!("cargo:rustc-link-arg-bins=delayimp.lib");
    println!("cargo:rustc-link-arg-bins=/IGNORE:4199");
    for d in dlls {
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{d}");
    }
}
