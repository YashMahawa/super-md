use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::Graphics::Gdi::{AddFontMemResourceEx, RemoveFontMemResourceEx};

pub const READING_FACES: [&[u8]; 5] = [
    include_bytes!("../fonts/Manrope-400.ttf"),
    include_bytes!("../fonts/Manrope-500.ttf"),
    include_bytes!("../fonts/Manrope-650.ttf"),
    include_bytes!("../fonts/Manrope-700.ttf"),
    include_bytes!("../fonts/Manrope-800.ttf"),
];
pub const BODY: &str = "Super MD Manrope 400";
pub const CHROME: &str = "Noto Sans";
const NOTO_SANS: &[u8] = include_bytes!("../../../smd-core/fonts/NotoSans-Regular.ttf");
pub const JETBRAINS_MONO: &[u8] = include_bytes!("../../../smd-core/fonts/JetBrainsMono.ttf");

/// Keep the fonts private to Super MD and available until its windows close.
pub struct Bundled(Vec<HANDLE>);

impl Bundled {
    pub fn register() -> Self {
        Self::load([READING_FACES[0], NOTO_SANS])
    }

    pub fn editor() -> Self {
        Self::load([READING_FACES[3], READING_FACES[4], JETBRAINS_MONO])
    }

    fn load<const N: usize>(faces: [&[u8]; N]) -> Self {
        Self(
            faces
                .into_iter()
                .map(|bytes| {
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
                })
                .collect(),
        )
    }
}

impl Drop for Bundled {
    fn drop(&mut self) {
        for font in self.0.iter().copied().filter(|font| !font.is_null()) {
            unsafe { RemoveFontMemResourceEx(font) };
        }
    }
}
