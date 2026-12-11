use windows_sys::Win32::Foundation::GlobalFree;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW,
    SetClipboardData,
};
use windows_sys::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows_sys::Win32::System::Ole::{CF_HDROP, CF_UNICODETEXT};
use windows_sys::Win32::UI::Shell::{DragQueryFileW, HDROP};

pub struct Clipboard {
    pub text: Option<String>,
    pub html: Option<String>,
    /// A picture: PNG, JPEG, GIF or WebP as copied, else a bitmap as PNG.
    pub image: Option<Vec<u8>>,
    /// Files copied in File Explorer (CF_HDROP).
    pub files: Vec<std::path::PathBuf>,
}

/// Text and HTML stay small; pictures may be as large as a note takes, and
/// a bitmap (uncompressed) larger still before it becomes a PNG.
const TEXT_LIMIT: usize = 8 * 1024 * 1024;
const BITMAP_LIMIT: usize = 128 * 1024 * 1024;

/// The paths in a dropped or copied file list.
pub unsafe fn drop_paths(drop: HDROP) -> Vec<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    let count = DragQueryFileW(drop, u32::MAX, std::ptr::null_mut(), 0);
    (0..count.min(256))
        .filter_map(|index| {
            let units = DragQueryFileW(drop, index, std::ptr::null_mut(), 0);
            let mut path = vec![0u16; units as usize + 1];
            let read = DragQueryFileW(drop, index, path.as_mut_ptr(), units + 1);
            (read > 0).then(|| std::path::PathBuf::from(std::ffi::OsString::from_wide(&path[..read as usize])))
        })
        .collect()
}

pub unsafe fn read(hwnd: HWND) -> Option<Clipboard> {
    if OpenClipboard(hwnd) == 0 {
        return None;
    }
    let text = read_bytes(CF_UNICODETEXT as u32, TEXT_LIMIT, |bytes| {
        let units: Vec<_> = bytes
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .take_while(|unit| *unit != 0)
            .collect();
        String::from_utf16(&units).ok()
    });
    let html = RegisterClipboardFormatW(windows_sys::w!("HTML Format"));
    let html = if html == 0 {
        None
    } else {
        read_bytes(html, TEXT_LIMIT, |bytes| {
            let header = std::str::from_utf8(bytes).ok()?;
            let start_marker = "<!--StartFragment-->";
            if let Some((_, fragment)) = header.split_once(start_marker) {
                return fragment
                    .split_once("<!--EndFragment-->")
                    .map(|(html, _)| html.to_owned());
            }
            let offset = |key| {
                header.lines().take(16).find_map(|line| {
                    line.strip_prefix(key)
                        .and_then(|value| value.trim().parse::<usize>().ok())
                })
            };
            let start = offset("StartFragment:")?;
            let end = offset("EndFragment:")?;
            header.get(start..end).map(str::to_owned)
        })
    };
    // Browsers and editors register their encoded picture under these names.
    let image = [
        windows_sys::w!("PNG"),
        windows_sys::w!("image/png"),
        windows_sys::w!("JFIF"),
        windows_sys::w!("image/jpeg"),
        windows_sys::w!("GIF"),
        windows_sys::w!("image/gif"),
        windows_sys::w!("image/webp"),
    ]
    .into_iter()
    .find_map(|name| {
        let format = RegisterClipboardFormatW(name);
        (format != 0).then(|| {
            read_bytes(format, smd_portable::MAX_IMAGE, |bytes| {
                smd_portable::sniff_image(bytes).is_some().then(|| bytes.to_vec())
            })
        })?
    });
    // Print Screen and many apps put only a bitmap on the clipboard.
    // (Office copies text with a bitmap beside it: text wins there.)
    let image = image.or_else(|| text.is_none().then(|| read_bytes(8 /* CF_DIB */, BITMAP_LIMIT, crate::dib::to_png)).flatten());
    let files = {
        let memory = GetClipboardData(CF_HDROP as u32);
        if memory.is_null() { Vec::new() } else { drop_paths(memory as HDROP) }
    };
    CloseClipboard();
    Some(Clipboard { text, html, image, files })
}

pub unsafe fn write_text(hwnd: HWND, text: &str) -> bool {
    if OpenClipboard(hwnd) == 0 {
        return false;
    }
    let units: Vec<_> = text.encode_utf16().chain([0]).collect();
    let handle = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2);
    let mut copied = false;
    if !handle.is_null() {
        let locked = GlobalLock(handle).cast::<u16>();
        if !locked.is_null() {
            std::ptr::copy_nonoverlapping(units.as_ptr(), locked, units.len());
            GlobalUnlock(handle);
            copied =
                EmptyClipboard() != 0 && !SetClipboardData(CF_UNICODETEXT as u32, handle).is_null();
        }
        if !copied {
            GlobalFree(handle);
        }
    }
    CloseClipboard();
    copied
}

unsafe fn read_bytes<T>(format: u32, limit: usize, decode: impl FnOnce(&[u8]) -> Option<T>) -> Option<T> {
    let memory = GetClipboardData(format);
    if memory.is_null() {
        return None;
    }
    let size = GlobalSize(memory);
    if size == 0 || size > limit {
        return None;
    }
    let data = GlobalLock(memory);
    if data.is_null() {
        return None;
    }
    let decoded = decode(std::slice::from_raw_parts(data.cast(), size));
    GlobalUnlock(memory);
    decoded
}

/// Put a picture on the clipboard: its PNG (kept transparent, for apps that
/// read "PNG"), a DIB composed on white for every other app, and, for an
/// SVG diagram, the SVG markup as "image/svg+xml" and as text.
pub unsafe fn write_image(hwnd: HWND, png: &[u8], svg: Option<&str>) -> bool {
    let Ok(image) = image::load_from_memory_with_format(png, image::ImageFormat::Png) else {
        return false;
    };
    let image = image.to_rgba8();
    let (width, height) = image.dimensions();
    // BITMAPINFOHEADER, then bottom-up 32-bit BGR rows.
    let mut dib = Vec::with_capacity(40 + (width * height * 4) as usize);
    for value in [40u32, width, height] {
        dib.extend(value.to_le_bytes());
    }
    dib.extend(1u16.to_le_bytes());
    dib.extend(32u16.to_le_bytes());
    for value in [0u32, width * height * 4, 2835, 2835, 0, 0] {
        dib.extend(value.to_le_bytes());
    }
    for row in (0..height).rev() {
        for column in 0..width {
            let [r, g, b, a] = image.get_pixel(column, row).0;
            let over = |c: u8| ((c as u32 * a as u32 + 255 * (255 - a as u32)) / 255) as u8;
            dib.extend([over(b), over(g), over(r), 255]);
        }
    }
    if OpenClipboard(hwnd) == 0 {
        return false;
    }
    EmptyClipboard();
    let png_format = RegisterClipboardFormatW(windows_sys::w!("PNG"));
    let mut copied = put(png_format, png);
    copied |= put(8 /* CF_DIB */, &dib);
    if let Some(svg) = svg {
        put(
            RegisterClipboardFormatW(windows_sys::w!("image/svg+xml")),
            svg.as_bytes(),
        );
        let units: Vec<u8> = svg
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect();
        put(CF_UNICODETEXT as u32, &units);
    }
    CloseClipboard();
    copied
}

/// SVG markup only, as "image/svg+xml" and as text.
pub unsafe fn write_svg(hwnd: HWND, svg: &str) -> bool {
    if OpenClipboard(hwnd) == 0 {
        return false;
    }
    EmptyClipboard();
    put(
        RegisterClipboardFormatW(windows_sys::w!("image/svg+xml")),
        svg.as_bytes(),
    );
    let units: Vec<u8> = svg
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    let copied = put(CF_UNICODETEXT as u32, &units);
    CloseClipboard();
    copied
}

/// Copy `bytes` into a movable global block and hand it to the open clipboard.
unsafe fn put(format: u32, bytes: &[u8]) -> bool {
    let handle = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1));
    if handle.is_null() {
        return false;
    }
    let locked = GlobalLock(handle).cast::<u8>();
    if locked.is_null() {
        GlobalFree(handle);
        return false;
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), locked, bytes.len());
    GlobalUnlock(handle);
    if SetClipboardData(format, handle).is_null() {
        GlobalFree(handle);
        return false;
    }
    true
}
