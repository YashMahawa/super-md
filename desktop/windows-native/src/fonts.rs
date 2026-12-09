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

/// Settings › Reading › Import font…: one TrueType or OpenType file under
/// 20 MB, kept in Reze's folder; Read and Live use it from the next start.
static CUSTOM: std::sync::OnceLock<Option<(String, &'static [u8], Vec<u16>)>> = std::sync::OnceLock::new();
/// A choice made in Settings this run, saved with the session.
pub static CHOSEN: std::sync::Mutex<Option<Option<std::path::PathBuf>>> = std::sync::Mutex::new(None);
pub const FONT_LIMIT: u64 = 20 * 1024 * 1024;

pub fn family_of(bytes: &[u8]) -> Option<String> {
    let mut database = resvg::usvg::fontdb::Database::new();
    database.load_font_data(bytes.to_vec());
    let face = database.faces().next()?;
    face.families.first().map(|(name, _)| name.clone())
}

pub fn load_custom(path: Option<&std::path::Path>) {
    let font = path.and_then(|path| {
        (std::fs::metadata(path).ok()?.len() <= FONT_LIMIT).then_some(())?;
        let bytes = std::fs::read(path).ok()?;
        let family = family_of(&bytes)?;
        let wide = family.encode_utf16().chain([0]).collect();
        Some((family, &*Box::leak(bytes.into_boxed_slice()), wide))
    });
    let _ = CUSTOM.set(font);
}

pub fn custom() -> Option<(&'static str, &'static [u8], &'static [u16])> {
    CUSTOM
        .get()?
        .as_ref()
        .map(|(family, bytes, wide)| (family.as_str(), *bytes, wide.as_slice()))
}

/// The reading family: the imported font, or Manrope.
pub fn body() -> &'static str {
    custom().map_or(BODY, |(family, _, _)| family)
}
const NOTO_SANS: &[u8] = include_bytes!("../../../smd-core/fonts/NotoSans-Regular.ttf");
pub const JETBRAINS_MONO: &[u8] = include_bytes!("../../../smd-core/fonts/JetBrainsMono.ttf");

/// Keep the fonts private to Super MD and available until its windows close.
pub struct Bundled(Vec<HANDLE>);

impl Bundled {
    pub fn register() -> Self {
        let mut fonts = Self::load([READING_FACES[0], NOTO_SANS]);
        if let Some((_, bytes, _)) = custom() {
            fonts.0.extend(Self::load([bytes]).0.drain(..));
        }
        fonts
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
