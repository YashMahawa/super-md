use crate::{formulas, media, rtf};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub const READY: u32 = WM_APP + 1;

pub struct Preview {
    pub initial: bool,
    pub source: String,
    pub text: u32,
    pub accent: u32,
    pub origin: Option<media::Source>,
    pub palette: smd_document::mermaid::Palette,
}

struct Request {
    revision: u64,
    preview: Preview,
}

#[derive(Default)]
struct State {
    closed: bool,
    revision: u64,
    request: Option<Request>,
    result: Option<String>,
}

pub struct Reader {
    shared: Arc<(Mutex<State>, Condvar)>,
    thread: Option<JoinHandle<()>>,
}

impl Reader {
    pub fn new(hwnd: usize) -> Self {
        let shared: Arc<(Mutex<State>, Condvar)> = Default::default();
        let worker = shared.clone();
        let engine = crate::engine_path();
        let thread = thread::spawn(move || {
            let (lock, signal) = &*worker;
            let mut svg = None;
            // Wine's built-in Rich Edit discards PNG-backed RTF pictures.
            // Keep the source fallback visible there while the engine stays
            // available for exports.
            let supports_rtf_pictures = unsafe {
                use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
                let library = GetModuleHandleW(windows_sys::w!("ntdll.dll"));
                library.is_null()
                    || GetProcAddress(library, b"wine_get_version\0".as_ptr()).is_none()
            };
            let mut formulas = formulas::Cache::default();
            loop {
                let state = lock.lock().unwrap();
                let mut state = signal
                    .wait_while(state, |state| state.request.is_none() && !state.closed)
                    .unwrap();
                if state.closed {
                    return;
                }
                let request = state.request.take().unwrap();
                drop(state);
                draw(
                    &worker,
                    hwnd,
                    engine.as_ref().filter(|_| supports_rtf_pictures),
                    request,
                    &mut svg,
                    &mut formulas,
                    supports_rtf_pictures,
                );
            }
        });
        Self {
            shared,
            thread: Some(thread),
        }
    }

    pub fn request(&self, preview: Preview) {
        let (lock, signal) = &*self.shared;
        let mut state = lock.lock().unwrap();
        state.revision += 1;
        state.result = None;
        state.request = Some(Request {
            revision: state.revision,
            preview,
        });
        signal.notify_one();
    }

    pub fn cancel(&self) {
        let mut state = self.shared.0.lock().unwrap();
        state.revision += 1;
        state.request = None;
        state.result = None;
    }

    pub fn take(&self) -> Option<String> {
        self.shared.0.lock().unwrap().result.take()
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.shared.0.lock().unwrap().closed = true;
        self.shared.1.notify_one();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn draw(
    shared: &(Mutex<State>, Condvar),
    hwnd: usize,
    engine: Option<&PathBuf>,
    request: Request,
    svg: &mut Option<resvg::usvg::Options<'static>>,
    formulas: &mut formulas::Cache,
    supports_rtf_pictures: bool,
) {
    let Preview {
        initial,
        source,
        text,
        accent,
        origin,
        palette,
    } = request.preview;
    let blocks = crate::projection::blocks(&source);
    let send = |output| {
        let mut state = shared.0.lock().unwrap();
        if !state.closed && state.revision == request.revision {
            state.result = Some(output);
            unsafe {
                PostMessageW(hwnd as _, READY, 0, 0);
            }
        }
    };
    let obsolete = || {
        let state = shared.0.lock().unwrap();
        state.closed || state.revision != request.revision
    };
    let mut media = if supports_rtf_pictures {
        media::render(origin.as_ref(), &blocks, &palette, svg, obsolete)
    } else {
        media::Media::default()
    };
    if obsolete() {
        return;
    }
    let engine = engine.filter(|path| path.is_file());
    if initial || engine.is_none() {
        send(rtf::presentation(
            &blocks,
            text,
            accent,
            &formulas::Pictures::new(),
            &media.images,
            &media.diagrams,
        ));
    }
    let Some(engine) = engine else {
        return;
    };
    let mut seen = HashSet::new();
    let snippets: Vec<_> = blocks
        .iter()
        .flat_map(|block| &block.runs)
        .filter_map(formulas::snippet)
        .filter(|part| part.tex.len() <= 8_192 && seen.insert(part.clone()))
        .take(400)
        .collect();
    let pictures = formulas.resolve(engine, &snippets, text, obsolete);
    let visuals = media::render_engine_visuals(engine, &blocks, svg, obsolete);
    let updated = !pictures.is_empty() || !visuals.is_empty();
    media.diagrams.extend(visuals);
    if !obsolete() && (!initial || updated) {
        send(rtf::presentation(
            &blocks,
            text,
            accent,
            &pictures,
            &media.images,
            &media.diagrams,
        ));
    }
}
