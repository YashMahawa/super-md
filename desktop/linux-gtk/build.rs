use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    let manifest = "src/icons.gresource.xml";
    let assets = "../icons";
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let target = output.join("supermd-icons.gresource");
    println!("cargo:rerun-if-changed={manifest}");
    println!("cargo:rerun-if-changed={assets}");
    // GTK's traditional symbolic SVG renderer can discard stroke attributes.
    // Make alpha masks of outlined icons so their geometry survives tinting.
    for icon in [
        "FolderSearch",
        "Lock",
        "LockOpen",
        "MagnifyingGlass",
        "Maximize",
        "Minimize",
        "PinLight",
        "Restore",
    ] {
        let status = Command::new("rsvg-convert")
            .args([
                "--width=88",
                "--height=88",
                "--keep-aspect-ratio",
                "--output",
            ])
            .arg(output.join(format!("{icon}.symbolic.png")))
            .arg(format!("{assets}/{icon}.svg"))
            .status()
            .expect("GTK icon bundling requires rsvg-convert");
        assert!(status.success(), "could not rasterize {icon}");
    }
    let status = Command::new("glib-compile-resources")
        .arg(manifest)
        .arg("--sourcedir")
        .arg(assets)
        .arg("--sourcedir")
        .arg(output)
        .arg("--target")
        .arg(target)
        .status()
        .expect("GTK icon bundling requires glib-compile-resources");
    assert!(status.success(), "could not compile the Super MD icons");
}
