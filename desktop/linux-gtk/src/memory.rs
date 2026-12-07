//! Returning memory to the system after notes close.
//!
//! A closed tab frees its layouts, typeset formulas, textures and undo
//! history, but glibc keeps freed heap in its arenas, so the process stays
//! as large as its peak. `trim_soon` asks glibc to hand that back once the
//! app has been quiet for a moment (never on the hot path), and
//! `tune_allocator` limits arenas so freed blocks are not scattered across
//! per-thread heaps that are never trimmed.
//!
//! `SUPERMD_DEBUG_MEMORY=1` logs which parts of a closed note are still
//! alive a few seconds after it closes, and the process memory around each
//! trim.
use gtk::{glib, prelude::*};
use std::cell::RefCell;
use std::time::Duration;

thread_local! {
    static PENDING: RefCell<Option<glib::SourceId>> = const { RefCell::new(None) };
}

/// How long the app must be quiet after the last request before trimming.
const SETTLE: Duration = Duration::from_millis(1500);

pub(super) fn debugging() -> bool {
    std::env::var_os("SUPERMD_DEBUG_MEMORY").is_some_and(|value| value != "0")
}

/// Cap glibc's malloc arenas. Worker threads (formula typesetting, image
/// decoding, file walks) each get an arena by default, up to eight per
/// core; memory freed in them is rarely returned. Two keeps contention low
/// for our few workers while letting `malloc_trim` reach almost everything.
/// Must run before any thread starts.
pub(super) fn tune_allocator() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    unsafe {
        // M_ARENA_MAX
        libc::mallopt(-8, 2);
    }
}

/// Keep the Vulkan loader from loading lavapipe, Mesa's CPU Vulkan driver,
/// when the machine has a GPU. GTK draws with the GPU's own driver, but the
/// loader initialises every installed driver, and lavapipe pulls in LLVM:
/// about 80 MB of resident memory that is never used. Without a GPU, or when
/// the person chose drivers themselves, nothing changes. Must run before any
/// thread starts.
pub(super) fn skip_software_vulkan() {
    const CHOSEN: [&str; 5] = [
        "VK_LOADER_DRIVERS_DISABLE",
        "VK_LOADER_DRIVERS_SELECT",
        "VK_DRIVER_FILES",
        "VK_ICD_FILENAMES",
        "VK_ADD_DRIVER_FILES",
    ];
    if CHOSEN.iter().any(|name| std::env::var_os(name).is_some()) {
        return;
    }
    let gpu = std::fs::read_dir("/dev/dri").is_ok_and(|entries| {
        entries.flatten().any(|entry| entry.file_name().to_string_lossy().starts_with("renderD"))
    });
    if gpu {
        std::env::set_var("VK_LOADER_DRIVERS_DISABLE", "*lvp_icd*");
    }
}

/// Return freed heap pages to the system now.
pub(super) fn trim() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        let before = debugging().then(rollup);
        unsafe {
            libc::malloc_trim(0);
        }
        if let Some(before) = before {
            eprintln!("memory: trim {} -> {}", before, rollup());
        }
    }
}

/// Trim once the app has been quiet for `SETTLE`; repeated calls (closing
/// several tabs) collapse into one trim, at low priority after drawing.
pub(super) fn trim_soon() {
    PENDING.with(|pending| {
        if let Some(old) = pending.borrow_mut().take() {
            old.remove();
        }
        let id = glib::timeout_add_local_full(SETTLE, glib::Priority::LOW, || {
            PENDING.with(|pending| pending.borrow_mut().take());
            trim();
            glib::ControlFlow::Break
        });
        pending.borrow_mut().replace(id);
    });
}

/// malloc's view: bytes in use, free but kept, and in large mappings.
fn heap() -> String {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        let info = unsafe { libc::mallinfo2() };
        format!(
            "malloc in use {} MB, free kept {} MB, mmapped {} MB",
            info.uordblks / (1024 * 1024),
            info.fordblks / (1024 * 1024),
            info.hblkhd / (1024 * 1024)
        )
    }
    #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
    String::new()
}

/// PSS, heap-ish anonymous memory and RSS from `/proc/self/smaps_rollup`.
pub(super) fn rollup() -> String {
    let text = std::fs::read_to_string("/proc/self/smaps_rollup").unwrap_or_default();
    let field = |name: &str| {
        text.lines()
            .find(|line| line.starts_with(name))
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|kb| kb.parse::<u64>().ok())
            .unwrap_or(0)
    };
    format!(
        "Rss {} MB, Pss {} MB, Anon {} MB",
        field("Rss:") / 1024,
        field("Pss:") / 1024,
        field("Anonymous:") / 1024
    )
}

/// With `SUPERMD_DEBUG_MEMORY`, log process memory and the vector raster
/// cache every ten seconds.
pub(super) fn start_reports() {
    if !debugging() {
        return;
    }
    glib::timeout_add_seconds_local(10, || {
        let (bytes, rasters, vectors) = crate::formula_texture::cache_stats();
        let (made, total, longest) = crate::formula_texture::take_raster_times();
        eprintln!(
            "memory: {}; {}; vector rasters {} MB in {rasters} of {vectors} vectors; \
             {made} rasterised while drawing in {total:.0} ms (longest {longest:.1} ms)",
            rollup(),
            heap(),
            bytes / (1024 * 1024)
        );
        glib::ControlFlow::Continue
    });
}

/// With `SUPERMD_DEBUG_MEMORY`, report a few seconds after a note closes
/// which of its parts are still alive (each should be gone).
pub(super) fn watch_closed(name: String, parts: Vec<(&'static str, Box<dyn Fn() -> bool>)>) {
    if !debugging() {
        return;
    }
    glib::timeout_add_local_once(Duration::from_secs(3), move || {
        let alive: Vec<_> = parts.iter().filter(|(_, alive)| alive()).map(|(name, _)| *name).collect();
        if alive.is_empty() {
            eprintln!("memory: closed {name}: everything dropped");
        } else {
            eprintln!("memory: closed {name}: still alive: {}", alive.join(", "));
        }
    });
}

/// A weak handle to a widget, as a liveness probe for `watch_closed`.
pub(super) fn probe(widget: &impl IsA<glib::Object>) -> Box<dyn Fn() -> bool> {
    let weak = widget.downgrade();
    Box::new(move || weak.upgrade().is_some())
}

/// `SUPERMD_DEBUG_FRAMES=1`: log each frame of `widget`'s window slower
/// than 16 ms (it keeps the frame clock running, so debugging only).
pub(super) fn watch_frames(widget: &gtk::Widget) {
    if std::env::var_os("SUPERMD_DEBUG_FRAMES").is_none() {
        return;
    }
    let last = std::cell::Cell::new(0i64);
    let frames = std::cell::Cell::new(0u64);
    widget.add_tick_callback(move |_, clock| {
        let now = clock.frame_time();
        let gap = now - last.replace(now);
        frames.set(frames.get() + 1);
        if frames.get() > 1 && gap > 16_700 && gap < 1_000_000 {
            eprintln!("frame: slow frame {:.1} ms", gap as f64 / 1000.0);
        }
        if frames.get() % 600 == 0 {
            eprintln!("frame: {} frames", frames.get());
        }
        glib::ControlFlow::Continue
    });
}
