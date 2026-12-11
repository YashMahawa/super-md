//! The pictures Live's inline formulas and images show (`live_inline`):
//! made off the UI thread — formulas by the engine, as Read's — kept by
//! what they show, and painted with GDI over Rich Edit's own paint.

use crate::formulas::{self, Picture};
use crate::live_inline::Art;
use crate::media;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use windows_sys::Win32::{
    Foundation::HWND,
    Graphics::Gdi::{
        AlphaBlend, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, AC_SRC_ALPHA,
        AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC,
    },
    UI::WindowsAndMessaging::PostMessageW,
};

/// Posted to the main window when pictures arrive.
pub const READY: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 27;
const BITMAPS: usize = 96;

/// What a set of pictures was made for: the text colour formulas take, the
/// palette pictures adapt to and the note relative paths start from.
#[derive(Clone, PartialEq, Eq, Default)]
struct Look {
    ink: u32,
    palette: String,
    note: Option<std::path::PathBuf>,
}

#[derive(Default)]
pub struct LiveArt {
    look: Look,
    generation: u64,
    /// None: it could not be made (left as Markdown).
    pictures: HashMap<Art, Option<Arc<Picture>>>,
    pending: HashSet<Art>,
    inbox: Arc<Mutex<Vec<(u64, Art, Option<Picture>)>>>,
    /// Pictures decoded at the size they are painted.
    bitmaps: HashMap<(Art, i32, i32), Bitmap>,
}

struct Bitmap(HBITMAP);

impl Drop for Bitmap {
    fn drop(&mut self) {
        unsafe { DeleteObject(self.0 as _) };
    }
}

impl LiveArt {
    /// Forget pictures made for another look.
    pub fn prepare(&mut self, ink: u32, palette: &smd_document::mermaid::Palette, note: Option<std::path::PathBuf>) {
        let look = Look {
            ink,
            palette: format!("{}{}{}", palette.background, palette.foreground, palette.accent),
            note,
        };
        if look != self.look {
            self.look = look;
            self.generation += 1;
            self.pictures.clear();
            self.pending.clear();
            self.bitmaps.clear();
        }
    }

    /// The picture for `art`: None while it is being made, Some(None) when
    /// it can't be.
    pub fn picture(&self, art: &Art) -> Option<Option<[f32; 3]>> {
        self.pictures
            .get(art)
            .map(|picture| picture.as_ref().map(|picture| picture.dimensions()))
    }

    /// Make the pictures not made yet, posting `READY` to `window` when done.
    pub fn request(
        &mut self,
        wanted: Vec<Art>,
        window: HWND,
        origin: Option<media::Source>,
        palette: smd_document::mermaid::Palette,
    ) {
        let fresh: Vec<Art> = wanted
            .into_iter()
            .filter(|art| !self.pictures.contains_key(art) && self.pending.insert(art.clone()))
            .collect();
        if fresh.is_empty() {
            return;
        }
        let (generation, ink, inbox) = (self.generation, self.look.ink, self.inbox.clone());
        let window = window as usize;
        std::thread::spawn(move || {
            let mut made = Vec::with_capacity(fresh.len());
            let snippets: Vec<_> = fresh
                .iter()
                .filter_map(|art| match art {
                    Art::Formula(snippet) if snippet.tex.len() <= 8_192 => Some(snippet.clone()),
                    _ => None,
                })
                .collect();
            let mut formulas = match crate::engine_path() {
                Some(engine) if !snippets.is_empty() => formulas::render(&engine, &snippets, ink, || false),
                _ => HashMap::new(),
            };
            let mut svg = None;
            for art in fresh {
                let picture = match &art {
                    Art::Formula(snippet) => match formulas.remove(snippet) {
                        Some(formulas::Rendered::Picture(picture)) => {
                            Arc::try_unwrap(picture).ok()
                        }
                        _ => None,
                    },
                    Art::Image(target) => media::image(origin.as_ref(), target, &palette, &mut svg),
                };
                made.push((generation, art, picture));
            }
            if let Ok(mut inbox) = inbox.lock() {
                inbox.extend(made);
            }
            unsafe { PostMessageW(window as HWND, READY, 0, 0) };
        });
    }

    /// Take in what arrived; true when anything new did.
    pub fn receive(&mut self) -> bool {
        let arrived = match self.inbox.lock() {
            Ok(mut inbox) => std::mem::take(&mut *inbox),
            Err(_) => return false,
        };
        let mut news = false;
        for (generation, art, picture) in arrived {
            if generation != self.generation {
                continue;
            }
            self.pending.remove(&art);
            self.pictures.insert(art, picture.map(Arc::new));
            news = true;
        }
        news
    }

    /// Paint `art` at `x`, `y` (its top left), `width` × `height` pixels.
    pub unsafe fn paint(&mut self, dc: HDC, art: &Art, x: i32, y: i32, width: i32, height: i32) {
        if width <= 0 || height <= 0 || width > 8_192 || height > 8_192 {
            return;
        }
        let key = (art.clone(), width, height);
        if !self.bitmaps.contains_key(&key) {
            let Some(Some(picture)) = self.pictures.get(art) else { return };
            let Some(bitmap) = bitmap(&picture.png, width, height) else { return };
            if self.bitmaps.len() >= BITMAPS {
                self.bitmaps.clear();
            }
            self.bitmaps.insert(key.clone(), bitmap);
        }
        let Some(bitmap) = self.bitmaps.get(&key) else { return };
        let memory = CreateCompatibleDC(dc);
        let old = SelectObject(memory, bitmap.0 as _);
        AlphaBlend(
            dc,
            x,
            y,
            width,
            height,
            memory,
            0,
            0,
            width,
            height,
            BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            },
        );
        SelectObject(memory, old);
        DeleteDC(memory);
    }
}

/// A PNG scaled to `width` × `height` as a premultiplied top-down DIB.
unsafe fn bitmap(png: &[u8], width: i32, height: i32) -> Option<Bitmap> {
    use resvg::tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};
    let source = Pixmap::decode_png(png).ok()?;
    let mut scaled = Pixmap::new(width as u32, height as u32)?;
    scaled.draw_pixmap(
        0,
        0,
        source.as_ref(),
        &PixmapPaint {
            quality: FilterQuality::Bicubic,
            ..PixmapPaint::default()
        },
        Transform::from_scale(width as f32 / source.width() as f32, height as f32 / source.height() as f32),
        None,
    );
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
    let handle = CreateDIBSection(std::ptr::null_mut(), &info, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
    if handle.is_null() || bits.is_null() {
        if !handle.is_null() {
            DeleteObject(handle as _);
        }
        return None;
    }
    let out = std::slice::from_raw_parts_mut(bits as *mut u8, (width * height * 4) as usize);
    // tiny-skia keeps premultiplied RGBA; GDI wants premultiplied BGRA.
    for (pixel, rgba) in out.chunks_exact_mut(4).zip(scaled.data().chunks_exact(4)) {
        pixel[0] = rgba[2];
        pixel[1] = rgba[1];
        pixel[2] = rgba[0];
        pixel[3] = rgba[3];
    }
    Some(Bitmap(handle))
}
