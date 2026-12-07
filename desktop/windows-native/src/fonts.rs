use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::Graphics::Gdi::{AddFontMemResourceEx, RemoveFontMemResourceEx};

pub const MANROPE: &[u8] = include_bytes!("../../../smd-core/fonts/Manrope.ttf");
pub const JETBRAINS_MONO: &[u8] = include_bytes!("../../../smd-core/fonts/JetBrainsMono.ttf");

/// Keep the fonts private to Super MD and available until its windows close.
pub struct Bundled([HANDLE; 2]);

impl Bundled {
    pub fn register() -> Self {
        Self([MANROPE, JETBRAINS_MONO].map(|bytes| {
            let mut count = 0;
            // GDI copies the resource into the current process.
            unsafe {
                AddFontMemResourceEx(
                    bytes.as_ptr().cast(),
                    bytes.len() as u32,
                    std::ptr::null(),
                    &mut count,
                )
            }
        }))
    }
}

impl Drop for Bundled {
    fn drop(&mut self) {
        for font in self.0.into_iter().filter(|font| !font.is_null()) {
            unsafe { RemoveFontMemResourceEx(font) };
        }
    }
}
