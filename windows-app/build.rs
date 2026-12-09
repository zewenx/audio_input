//! Embeds the app icon and version metadata into the .exe as Windows resources.
//!
//! `resources/icon.ico` is generated from `assets/icon.svg` by
//! `scripts/build-icons.py`.

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    println!("cargo:rerun-if-changed=resources/icon.ico");

    let mut res = winresource::WindowsResource::new();
    res.set_icon("resources/icon.ico");
    res.set("FileDescription", "Audio Input");
    res.set("ProductName", "Audio Input");
    res.set("LegalCopyright", "Copyright (c) 2026 francis. MIT License.");
    res.compile().expect("failed to compile Windows resources");
}
