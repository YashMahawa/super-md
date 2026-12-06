#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(any(windows, test))]
mod editor;
#[cfg(any(windows, test))]
mod formulas;
#[cfg(windows)]
mod platform;
#[cfg(windows)]
mod reader;
#[cfg(any(windows, test))]
mod rtf;
#[cfg(windows)]
mod session;
#[cfg(any(windows, test))]
mod storage;

fn main() {
    #[cfg(windows)]
    platform::run();
    #[cfg(not(windows))]
    eprintln!("This Super MD preview runs on Windows.");
}
