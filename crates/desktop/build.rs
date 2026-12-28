include!("../../res/embed_icon.rs");
include!("../../res/link.rs");

fn main() {
    embed_icon();
    println!("cargo:rerun-if-changed=../../res/link.rs");
    static_vcruntime();
    delay_load(&[
        "d3d11.dll",
        "dxgi.dll",
        "d2d1.dll",
        "dwrite.dll",
        "dcomp.dll",
        "dwmapi.dll",
        "uxtheme.dll",
        "uiautomationcore.dll",
        "winhttp.dll",
        "wtsapi32.dll",
        "iphlpapi.dll",
        "pdh.dll",
    ]);
}
