use windows_sys::Win32::Foundation::GlobalFree;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW,
    SetClipboardData,
};
use windows_sys::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows_sys::Win32::System::Ole::CF_UNICODETEXT;

pub struct Clipboard {
    pub text: Option<String>,
    pub html: Option<String>,
    pub png: Option<Vec<u8>>,
}

pub unsafe fn read(hwnd: HWND) -> Option<Clipboard> {
    if OpenClipboard(hwnd) == 0 {
        return None;
    }
    let text = read_bytes(CF_UNICODETEXT as u32, |bytes| {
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
        read_bytes(html, |bytes| {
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
    let png_format = RegisterClipboardFormatW(windows_sys::w!("PNG"));
    let png = if png_format == 0 {
        None
    } else {
        read_bytes(png_format, |bytes| {
            (smd_portable::sniff_image(bytes) == Some("image/png")).then(|| bytes.to_vec())
        })
    };
    CloseClipboard();
    Some(Clipboard { text, html, png })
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

unsafe fn read_bytes<T>(format: u32, decode: impl FnOnce(&[u8]) -> Option<T>) -> Option<T> {
    let memory = GetClipboardData(format);
    if memory.is_null() {
        return None;
    }
    let size = GlobalSize(memory);
    if size == 0 || size > 8 * 1024 * 1024 {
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
