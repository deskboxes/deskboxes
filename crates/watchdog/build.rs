include!("../../res/embed_icon.rs");
include!("../../res/link.rs");

fn main() {
    embed_icon();
    println!("cargo:rerun-if-changed=../../res/link.rs");
    static_vcruntime();
}
