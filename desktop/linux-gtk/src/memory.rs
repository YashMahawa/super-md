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
use std::cell::{Cell, RefCell};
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

/// Load one GPU driver stack, not two. GTK draws with Vulkan, but on a
/// compositor that shares buffers (dmabuf) GDK also opens EGL to probe
/// formats, which maps Mesa's GL driver and LLVM: about 70 MB resident that
/// is never drawn with. EGL is left closed only when nothing can make that
/// cost a person their GPU drawing: no renderer chosen by them
/// (`GSK_RENDERER`, `GDK_DISABLE`, `GDK_DEBUG`), not opted out
/// (`REZE_GPU=gl`), no earlier launch that ended up without Vulkan
/// (`confirm_gpu_stack`), and a hardware Vulkan 1.3 device answering a
/// probe here. Otherwise GTK may fall back to GL as usual. Must run before
/// any thread starts.
pub(super) fn single_gpu_stack() {
    const CHOSEN: [&str; 3] = ["GSK_RENDERER", "GDK_DISABLE", "GDK_DEBUG"];
    if CHOSEN.iter().any(|name| std::env::var_os(name).is_some())
        || std::env::var("REZE_GPU").is_ok_and(|value| value.eq_ignore_ascii_case("gl"))
        || no_vulkan_marker().exists()
        // GTK draws with Vulkan by default from 4.16; older GTK (Ubuntu
        // 24.04's 4.14, the AppImage's) draws with GL and needs EGL open.
        || gtk::check_version(4, 16, 0).is_some()
    {
        return;
    }
    if hardware_vulkan() {
        std::env::set_var("GDK_DISABLE", "egl");
        EGL_CLOSED.with(|closed| closed.set(true));
    }
}

thread_local! {
    static EGL_CLOSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn no_vulkan_marker() -> std::path::PathBuf {
    crate::app_dirs::cache().join("gpu-without-vulkan")
}

/// Once a window has drawn: if EGL was closed and GTK did not end up on
/// Vulkan, remember it, so the next launch keeps GL open (one launch at
/// most draws without the GPU, and only if the probe was wrong).
pub(super) fn confirm_gpu_stack(window: &gtk::Window) {
    if !EGL_CLOSED.with(|closed| closed.get()) {
        return;
    }
    let Some(renderer) = window.native().and_then(|native| native.renderer()) else { return };
    if !renderer.type_().name().contains("Vulkan") {
        eprintln!("Reze: GTK is not drawing with Vulkan ({}); GL stays open from the next launch", renderer.type_().name());
        let marker = no_vulkan_marker();
        if let Some(folder) = marker.parent() {
            let _ = std::fs::create_dir_all(folder);
        }
        let _ = std::fs::write(marker, renderer.type_().name());
    }
}

/// Whether the Vulkan loader finds a hardware (not CPU) device with
/// Vulkan 1.3, the version GTK's renderer needs. The instance is destroyed
/// and the loader closed again.
fn hardware_vulkan() -> bool {
    let gpu = std::fs::read_dir("/dev/dri").is_ok_and(|entries| {
        entries.flatten().any(|entry| entry.file_name().to_string_lossy().starts_with("renderD"))
    });
    if !gpu {
        return false;
    }
    #[cfg(target_os = "linux")]
    unsafe {
        type Proc = unsafe extern "C" fn();
        type GetInstanceProc = unsafe extern "C" fn(*mut libc::c_void, *const libc::c_char) -> Option<Proc>;
        #[repr(C)]
        struct InstanceInfo {
            kind: u32,
            next: *const libc::c_void,
            flags: u32,
            application: *const libc::c_void,
            layers: u32,
            layer_names: *const *const libc::c_char,
            extensions: u32,
            extension_names: *const *const libc::c_char,
        }
        let library = libc::dlopen(c"libvulkan.so.1".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
        if library.is_null() {
            return false;
        }
        let found = (|| {
            let lookup = libc::dlsym(library, c"vkGetInstanceProcAddr".as_ptr());
            if lookup.is_null() {
                return false;
            }
            let lookup: GetInstanceProc = std::mem::transmute(lookup);
            let Some(create) = lookup(std::ptr::null_mut(), c"vkCreateInstance".as_ptr()) else { return false };
            let create: unsafe extern "C" fn(*const InstanceInfo, *const libc::c_void, *mut *mut libc::c_void) -> i32 = std::mem::transmute(create);
            let info = InstanceInfo {
                kind: 1, // VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO
                next: std::ptr::null(),
                flags: 0,
                application: std::ptr::null(),
                layers: 0,
                layer_names: std::ptr::null(),
                extensions: 0,
                extension_names: std::ptr::null(),
            };
            let mut instance = std::ptr::null_mut();
            if create(&info, std::ptr::null(), &mut instance) != 0 || instance.is_null() {
                return false;
            }
            let mut found = false;
            if let (Some(enumerate), Some(properties), Some(destroy)) = (
                lookup(instance, c"vkEnumeratePhysicalDevices".as_ptr()),
                lookup(instance, c"vkGetPhysicalDeviceProperties".as_ptr()),
                lookup(instance, c"vkDestroyInstance".as_ptr()),
            ) {
                let enumerate: unsafe extern "C" fn(*mut libc::c_void, *mut u32, *mut *mut libc::c_void) -> i32 = std::mem::transmute(enumerate);
                let properties: unsafe extern "C" fn(*mut libc::c_void, *mut u32) = std::mem::transmute(properties);
                let destroy: unsafe extern "C" fn(*mut libc::c_void, *const libc::c_void) = std::mem::transmute(destroy);
                let mut count = 0u32;
                if enumerate(instance, &mut count, std::ptr::null_mut()) == 0 && count > 0 {
                    let mut devices = vec![std::ptr::null_mut(); count as usize];
                    if enumerate(instance, &mut count, devices.as_mut_ptr()) >= 0 {
                        for device in devices.into_iter().take(count as usize) {
                            // VkPhysicalDeviceProperties: apiVersion first,
                            // deviceType at byte 16 (4 = CPU).
                            let mut buffer = [0u32; 512];
                            properties(device, buffer.as_mut_ptr());
                            let (version, kind) = (buffer[0], buffer[4]);
                            let (major, minor) = (version >> 22 & 0x7f, version >> 12 & 0x3ff);
                            if kind != 4 && (major, minor) >= (1, 3) {
                                found = true;
                            }
                        }
                    }
                }
                destroy(instance, std::ptr::null());
            }
            found
        })();
        libc::dlclose(library);
        found
    }
    #[cfg(not(target_os = "linux"))]
    false
}

/// Show as "reze" in system monitors (the thread name is the process
/// name they list), whatever the binary is called.
pub(super) fn name_process() {
    #[cfg(target_os = "linux")]
    unsafe {
        libc::prctl(libc::PR_SET_NAME, c"reze".as_ptr() as libc::c_ulong, 0, 0, 0);
    }
    glib::set_prgname(Some("reze"));
    glib::set_application_name("Reze");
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

/// `SUPERMD_DEBUG_MEMORY`: report frame times of `widget`'s window every
/// few seconds while it draws: the work per frame (layout to paint end) and
/// the gap between frames, median and 95th percentile.
pub(super) fn report_frames(widget: &impl IsA<gtk::Widget>) {
    if !debugging() {
        return;
    }
    widget.connect_realize(|widget| {
        let Some(clock) = widget.frame_clock() else { return };
        #[derive(Default)]
        struct Frames {
            started: Option<std::time::Instant>,
            last_end: Option<std::time::Instant>,
            work: Vec<f64>,
            gaps: Vec<f64>,
            since: Option<std::time::Instant>,
        }
        let frames = std::rc::Rc::new(RefCell::new(Frames::default()));
        let state = frames.clone();
        clock.connect_layout(move |_| {
            state.borrow_mut().started = Some(std::time::Instant::now());
        });
        clock.connect_after_paint(move |_| {
            let mut frames = frames.borrow_mut();
            let now = std::time::Instant::now();
            if let Some(started) = frames.started.take() {
                frames.work.push((now - started).as_secs_f64() * 1000.0);
            }
            if let Some(last) = frames.last_end.replace(now) {
                let gap = (now - last).as_secs_f64() * 1000.0;
                // A pause between bursts is idle time, not a slow frame.
                if gap < 250.0 {
                    frames.gaps.push(gap);
                }
            }
            let since = *frames.since.get_or_insert(now);
            if now - since >= Duration::from_secs(3) && frames.work.len() >= 20 {
                let percentile = |values: &mut Vec<f64>, at: f64| {
                    values.sort_by(f64::total_cmp);
                    values.get(((values.len() as f64 - 1.0) * at).round() as usize).copied().unwrap_or(0.0)
                };
                let mut work = std::mem::take(&mut frames.work);
                let mut gaps = std::mem::take(&mut frames.gaps);
                eprintln!(
                    "frames: {} work p50 {:.1} p95 {:.1} max {:.1} ms | gap p50 {:.1} p95 {:.1} ms | rss {}",
                    work.len(),
                    percentile(&mut work, 0.5),
                    percentile(&mut work, 0.95),
                    percentile(&mut work, 1.0),
                    percentile(&mut gaps, 0.5),
                    percentile(&mut gaps, 0.95),
                    rollup(),
                );
                frames.since = Some(now);
            }
        });
    });
}

/// `SUPERMD_DEBUG_EDIT=1`: editing latency. Logs each key press's time to
/// the next painted frame, each mode switch's time to its first paint and
/// to the last paint of the burst it causes (settled), and paints per
/// 5 s so redraw storms show.
pub(super) fn watch_editing(view: &gtk::TextView) {
    if std::env::var_os("SUPERMD_DEBUG_EDIT").is_none() {
        return;
    }
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed(|keys, _, _, _| {
        // From the compositor's timestamp of the key (milliseconds on the
        // monotonic clock), so the wait for the frame that handles it counts.
        let sent = keys.current_event_time() as i64;
        let waited = (glib::monotonic_time() / 1000 - sent).clamp(0, 1000) as u64;
        let at = std::time::Instant::now() - Duration::from_millis(waited);
        EDIT.with(|edit| {
            let mut edit = edit.borrow_mut();
            if edit.key.is_none() {
                edit.key = Some(at);
            }
        });
        glib::Propagation::Proceed
    });
    view.add_controller(keys);
    view.connect_realize(|view| {
        let Some(clock) = view.frame_clock() else { return };
        clock.connect_after_paint(|_| {
            let now = std::time::Instant::now();
            EDIT.with(|edit| {
                let mut edit = edit.borrow_mut();
                edit.paints += 1;
                if let Some(key) = edit.key.take() {
                    eprintln!("edit: key -> paint {:.1} ms", (now - key).as_secs_f64() * 1000.0);
                }
                if let Some((label, start, first)) = edit.mode.as_mut() {
                    if first.is_none() {
                        *first = Some(now);
                        eprintln!("edit: mode {label} first paint {:.1} ms", (now - *start).as_secs_f64() * 1000.0);
                    }
                    edit.mode_last = Some(now);
                    edit.mode_paints += 1;
                }
                if edit.window.elapsed() >= std::time::Duration::from_secs(5) {
                    eprintln!("edit: {} paints in {:.1} s", edit.paints, edit.window.elapsed().as_secs_f64());
                    edit.paints = 0;
                    edit.window = now;
                }
            });
        });
    });
}

/// Start timing a mode switch (`watch_editing`).
pub(super) fn mode_switch(label: &str) {
    if std::env::var_os("SUPERMD_DEBUG_EDIT").is_none() {
        return;
    }
    EDIT.with(|edit| {
        let mut edit = edit.borrow_mut();
        edit.mode = Some((label.to_owned(), std::time::Instant::now(), None));
        edit.mode_last = None;
        edit.mode_paints = 0;
        edit.shown = false;
    });
    // Settled: no paint for 400 ms.
    glib::timeout_add_local(Duration::from_millis(100), || {
        EDIT.with(|edit| {
            let mut edit = edit.borrow_mut();
            let Some((label, start, _)) = edit.mode.clone() else { return glib::ControlFlow::Break };
            let quiet = edit.mode_last.map_or(start.elapsed(), |last| last.elapsed());
            if quiet < Duration::from_millis(400) && start.elapsed() < Duration::from_secs(10) {
                return glib::ControlFlow::Continue;
            }
            let settled = edit.mode_last.map_or(0.0, |last| (last - start).as_secs_f64() * 1000.0);
            eprintln!("edit: mode {label} settled {settled:.1} ms ({} paints)", edit.mode_paints);
            edit.mode = None;
            glib::ControlFlow::Break
        })
    });
}

struct EditTimes {
    key: Option<std::time::Instant>,
    mode: Option<(String, std::time::Instant, Option<std::time::Instant>)>,
    mode_last: Option<std::time::Instant>,
    mode_paints: u32,
    shown: bool,
    paints: u32,
    window: std::time::Instant,
}

thread_local! {
    static EDIT: RefCell<EditTimes> = RefCell::new(EditTimes {
        key: None,
        mode: None,
        mode_last: None,
        mode_paints: 0,
        shown: false,
        paints: 0,
        window: std::time::Instant::now(),
    });
}

/// `SUPERMD_DEBUG_EDIT`: the switched-to mode's page is showing (Live's
/// projection landed, or its blank wait ended).
pub(super) fn mode_shown(how: &str) {
    if std::env::var_os("SUPERMD_DEBUG_EDIT").is_none() {
        return;
    }
    EDIT.with(|edit| {
        let mut edit = edit.borrow_mut();
        if let Some((label, start, _)) = edit.mode.as_ref() {
            if !edit.shown {
                eprintln!("edit: mode {label} shown ({how}) {:.1} ms", start.elapsed().as_secs_f64() * 1000.0);
                edit.shown = true;
            }
        }
    });
}

/// `SUPERMD_DEBUG_EDIT`: time the steps of a mode switch.
pub(super) struct Laps {
    started: Option<std::time::Instant>,
    last: Cell<Option<std::time::Instant>>,
    laps: RefCell<Vec<(&'static str, f64)>>,
}

impl Laps {
    pub(super) fn start() -> Self {
        let started = std::env::var_os("SUPERMD_DEBUG_EDIT").map(|_| std::time::Instant::now());
        Self { started, last: Cell::new(started), laps: RefCell::default() }
    }

    pub(super) fn mark(&self, name: &'static str) {
        if let Some(last) = self.last.get() {
            let now = std::time::Instant::now();
            self.laps.borrow_mut().push((name, (now - last).as_secs_f64() * 1000.0));
            self.last.set(Some(now));
        }
    }

    pub(super) fn report(&self) {
        if let Some(started) = self.started {
            let laps: Vec<String> = self.laps.borrow().iter().filter(|(_, ms)| *ms >= 0.5).map(|(name, ms)| format!("{name} {ms:.1}")).collect();
            eprintln!("edit: switch work {:.1} ms: {}", started.elapsed().as_secs_f64() * 1000.0, laps.join(", "));
        }
    }
}
