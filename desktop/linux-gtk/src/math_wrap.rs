//! Wide display formulas break onto lines like the PDF does: at top-level
//! relations and operators (never inside a fraction, root or matrix), as
//! centred display-style lines. A formula that cannot break narrowly enough
//! (a wide matrix, a long fraction) keeps its one line and scrolls sideways
//! in its block; nothing is ever shrunk.
//!
//! The engine lays a formula out to a width in points (`formula-wrap-json`).
//! Widths are rounded down to [`STEP`] points and requests wait for the
//! column to settle ([`SETTLE`]), so resizing or zooming typesets each
//! formula once per step reached, not once per frame; results are cached
//! for the session. Until a layout arrives the formula scrolls as before.
use gtk::{gdk, glib, prelude::*};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet, VecDeque},
    path::PathBuf,
    rc::Rc,
    time::Duration,
};

/// Widths are requested in steps of this many points.
const STEP: f64 = 12.0;
/// Quiet time after the last resize before typesetting.
const SETTLE: Duration = Duration::from_millis(160);
/// Layouts kept for the session (each is one formula's SVG).
const KEPT: usize = 192;
/// Formulas per engine run.
const BATCH: usize = 16;

/// What a display formula needs to be laid out again at another width.
pub(super) struct Source {
    pub tex: String,
    pub color: gdk::RGBA,
    /// The reading scale `formula_paintables` was given.
    pub scale: f64,
    pub original: gdk::Paintable,
    /// The layout shown now: its width in points and its drawing.
    shown: RefCell<Option<(u32, gdk::Paintable)>>,
}

impl Source {
    pub(super) fn new(tex: String, color: gdk::RGBA, scale: f64, original: gdk::Paintable) -> Self {
        Self { tex, color, scale, original, shown: RefCell::new(None) }
    }
}

type Key = (String, u32);

#[derive(Default)]
struct State {
    /// Laid-out formulas; `None` when the formula cannot break that narrow.
    done: HashMap<Key, Option<Rc<(String, f64, f64)>>>,
    order: VecDeque<Key>,
    waiting: HashSet<Key>,
    running: HashSet<Key>,
    timer: Option<glib::SourceId>,
    /// Scrollers to fit again when layouts arrive.
    listeners: Vec<glib::WeakRef<gtk::ScrolledWindow>>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

const DATA: &str = "smd-math-wrap";

/// Let `scroller` (holding `picture` showing `source.original`) show the
/// formula broken onto lines when it is wider than its column.
pub(super) fn attach(scroller: &gtk::ScrolledWindow, source: Source) {
    // SAFETY: only this module reads this key, always as `Rc<Source>`.
    unsafe { scroller.set_data(DATA, Rc::new(source)) };
}

fn source(scroller: &gtk::ScrolledWindow) -> Option<Rc<Source>> {
    // SAFETY: see `attach`.
    unsafe { scroller.data::<Rc<Source>>(DATA).map(|data| data.as_ref().clone()) }
}

/// Points of formula width that fit `column` pixels at `scale`.
fn points(column: i32, scale: f64) -> u32 {
    let points = f64::from(column) / (scale * crate::graphics::MATH_SCALE) - 2.0;
    ((points / STEP).floor() * STEP).max(0.0) as u32
}

/// The drawing to show in `scroller` for a `column` pixels wide: the
/// broken layout when one fits, else the one-line formula (which scrolls).
pub(super) fn choose(scroller: &gtk::ScrolledWindow, column: i32) -> Option<gdk::Paintable> {
    let source = source(scroller)?;
    if !crate::zoom::breaks_equations() || column <= 0 || source.original.intrinsic_width() <= column {
        source.shown.replace(None);
        return Some(source.original.clone());
    }
    let width = points(column, source.scale);
    if width < 48 {
        return Some(source.original.clone());
    }
    let key = (source.tex.clone(), width);
    let cached = STATE.with(|state| state.borrow().done.get(&key).cloned());
    match cached {
        Some(Some(image)) => {
            let current = source.shown.borrow().as_ref().filter(|(at, _)| *at == width).map(|(_, paintable)| paintable.clone());
            let paintable = current.or_else(|| {
                let made = crate::graphics::display_paintable(&image.0, image.1, image.2, &source.color, source.scale)?.upcast::<gdk::Paintable>();
                source.shown.replace(Some((width, made.clone())));
                Some(made)
            });
            Some(paintable.filter(|paintable| paintable.intrinsic_width() <= column).unwrap_or_else(|| source.original.clone()))
        }
        Some(None) => Some(source.original.clone()),
        None => {
            request(scroller, key);
            // Meanwhile keep a layout already shown if it still fits.
            let shown = source.shown.borrow().as_ref().map(|(_, paintable)| paintable.clone());
            Some(shown.filter(|paintable| paintable.intrinsic_width() <= column).unwrap_or_else(|| source.original.clone()))
        }
    }
}

fn request(scroller: &gtk::ScrolledWindow, key: Key) {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        if state.running.contains(&key) {
            return;
        }
        // Only the newest width per formula is wanted.
        state.waiting.retain(|(tex, _)| *tex != key.0);
        state.waiting.insert(key);
        state.listeners.retain(|listener| listener.upgrade().is_some());
        if !state.listeners.iter().any(|listener| listener.upgrade().as_ref() == Some(scroller)) {
            state.listeners.push(scroller.downgrade());
        }
        if let Some(timer) = state.timer.take() {
            timer.remove();
        }
        let owner = scroller.downgrade();
        state.timer = Some(glib::timeout_add_local_once(SETTLE, move || {
            STATE.with(|state| state.borrow_mut().timer = None);
            if let Some(owner) = owner.upgrade() {
                run(&owner);
            }
        }));
    });
}

fn run(owner: &gtk::ScrolledWindow) {
    let Some(engine) = engine() else { return };
    let batch: Vec<Key> = STATE.with(|state| {
        let mut state = state.borrow_mut();
        let batch: Vec<Key> = state.waiting.iter().take(BATCH).cloned().collect();
        for key in &batch {
            state.waiting.remove(key);
            state.running.insert(key.clone());
        }
        batch
    });
    if batch.is_empty() {
        return;
    }
    let input: Vec<(&str, f64)> = batch.iter().map(|(tex, width)| (tex.as_str(), f64::from(*width))).collect();
    let Ok(input) = serde_json::to_string(&input) else { return };
    let more = owner.downgrade();
    let _job = crate::formula_job::start_command(&engine, "formula-wrap-json", input, owner, move |images| {
        STATE.with(|state| {
            let mut state = state.borrow_mut();
            let mut images = images.unwrap_or_default().into_iter();
            for key in batch {
                state.running.remove(&key);
                // Wider than asked: it cannot break that narrow.
                let image = images.next().flatten().filter(|image| image.width <= f64::from(key.1) + 2.0).map(|image| Rc::new((image.svg, image.width, image.height)));
                if !state.done.contains_key(&key) {
                    state.order.push_back(key.clone());
                }
                state.done.insert(key, image);
            }
            while state.order.len() > KEPT {
                if let Some(old) = state.order.pop_front() {
                    state.done.remove(&old);
                }
            }
        });
        let listeners: Vec<_> = STATE.with(|state| state.borrow().listeners.iter().filter_map(|listener| listener.upgrade()).collect());
        for scroller in listeners {
            if let Some(column) = column(&scroller) {
                crate::decorations::fit_display_formula(&scroller, column);
            }
        }
        if let Some(owner) = more.upgrade() {
            if STATE.with(|state| !state.borrow().waiting.is_empty()) {
                run(&owner);
            }
        }
    });
}

/// The column a scroller was last fitted to.
fn column(scroller: &gtk::ScrolledWindow) -> Option<i32> {
    if !scroller.is_mapped() && scroller.parent().is_none() {
        return None;
    }
    let column = scroller.max_content_width();
    (column > 0).then_some(column)
}

fn engine() -> Option<PathBuf> {
    crate::engine_path()
}

#[cfg(test)]
mod tests {
    #[test]
    fn widths_round_down_to_steps_that_fit_the_column() {
        let scale = 1.0;
        let points = super::points(600, scale);
        assert_eq!(points % super::STEP as u32, 0);
        assert!(f64::from(points) * crate::graphics::MATH_SCALE <= 600.0);
        assert!(f64::from(points + super::STEP as u32) * crate::graphics::MATH_SCALE > 590.0);
        assert_eq!(super::points(0, scale), 0);
    }
}
