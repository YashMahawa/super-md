//! Reze for macOS: a native AppKit window (through objc2) on the shared Rust
//! document engine. Text is drawn by TextKit (NSTextView), so selection,
//! find, spelling, dictation and accessibility come from the system.

#[cfg(target_os = "macos")]
mod app;
// Platform-free parts, also built (and tested) on other systems.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod layout;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod export;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod note;
#[cfg(target_os = "macos")]
mod math;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod seed;
#[cfg(target_os = "macos")]
mod settings;
#[cfg(target_os = "macos")]
mod style;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod theme;

#[cfg(target_os = "macos")]
fn main() {
    app::run();
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("Reze for macOS runs only on macOS.");
}
