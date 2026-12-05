use std::path::PathBuf;

fn main() {
    let style = slint_build::CompilerConfiguration::new().with_style("fluent".into());
    slint_build::compile_with_config("ui/app.slint", style).expect("ui/app.slint");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        windows_icon();
    }
}

/// Embeds the app icon in static-space.exe: Explorer, the Start menu shortcut and the taskbar use it.
fn windows_icon() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("set by cargo"));
    let ico = manifest.join("../../assets/brand/static-space.ico");
    println!("cargo:rerun-if-changed={}", ico.display());
    assert!(ico.is_file(), "missing {}", ico.display());
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("set by cargo"));
    let rc = out.join("static-space.rc");
    let path = ico.to_string_lossy().replace('\\', "/");
    std::fs::write(&rc, format!("1 ICON \"{path}\"\n")).expect("write static-space.rc");
    let result = embed_resource::compile(&rc, embed_resource::NONE);
    // Releases build on Windows, where a missing icon must fail the build. Cross checks from
    // Linux without windres only warn.
    if cfg!(windows) {
        result.manifest_required().expect("embed the app icon");
    } else if let Err(why) = result.manifest_required() {
        println!("cargo:warning=app icon not embedded: {why}");
    }
}
