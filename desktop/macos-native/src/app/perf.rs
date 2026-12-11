//! The performance probe (`--perf`, with `REZE_PERF` set): on the open
//! note, re-render Read, resize, switch to Live, move the caret, type, resize
//! Live, open Split and type there, back to Read. Each phase prints
//! `reze-perf phase=<name> action-ms=<the action's own time>
//! stall-ms=<the longest the main thread did not answer> <spans>`, the spans
//! being the handlers that ran (`crate::perf`), so the numbers before and
//! after a change compare like for like.

use std::cell::{Cell, RefCell};
use std::time::Instant;

use objc2::rc::Retained;
use objc2::{msg_send, DefinedClass, Message};
use objc2_foundation::{NSRange, NSString};

use super::{Delegate, Mode};

thread_local! {
    /// The run loop's heartbeat: when it last ticked and the longest gap.
    static BEAT: Cell<Option<Instant>> = const { Cell::new(None) };
    static WORST: Cell<f64> = const { Cell::new(0.0) };
    static STEPS: RefCell<Vec<(&'static str, Box<dyn Fn(&Delegate)>)>> = RefCell::new(Vec::new());
}

/// The heartbeat timer's period.
const BEAT_MS: f64 = 5.0;

fn heartbeat() {
    let block = block2::RcBlock::new(move |_timer: std::ptr::NonNull<objc2_foundation::NSTimer>| {
        let now = Instant::now();
        if let Some(last) = BEAT.with(|beat| beat.replace(Some(now))) {
            let gap = now.duration_since(last).as_secs_f64() * 1000.0 - BEAT_MS;
            WORST.with(|worst| worst.set(worst.get().max(gap)));
        }
    });
    unsafe { objc2_foundation::NSTimer::scheduledTimerWithTimeInterval_repeats_block(BEAT_MS / 1000.0, true, &block) };
}

fn take_worst() -> f64 {
    BEAT.with(|beat| beat.set(Some(Instant::now())));
    WORST.with(|worst| worst.replace(0.0))
}

/// A character offset (UTF-16) at `fraction` of the note, at a line start
/// in a plain paragraph (not inside a formula or table).
fn paragraph_at(source: &str, fraction: f64) -> usize {
    let from = (source.len() as f64 * fraction) as usize;
    let mut at = from.min(source.len());
    while !source.is_char_boundary(at) {
        at -= 1;
    }
    let found = source[at..].find("\nA mass ").map(|offset| at + offset + 1).unwrap_or(at);
    source[..found].encode_utf16().count()
}

impl Delegate {
    pub(super) fn probe_perf(&self) {
        heartbeat();
        let steps: Vec<(&'static str, Box<dyn Fn(&Delegate)>)> = vec![
            ("read-rerender", Box::new(|this: &Delegate| this.render(true))),
            ("read-resize", Box::new(|this: &Delegate| this.perf_resize(&[-160.0, 160.0]))),
            ("to-live", Box::new(|this: &Delegate| this.set_mode(Mode::Live as u8))),
            ("live-caret", Box::new(|this: &Delegate| this.perf_caret())),
            ("live-type", Box::new(|this: &Delegate| this.perf_type(0.5, 30))),
            ("live-resize", Box::new(|this: &Delegate| this.perf_resize(&[-20.0; 8]))),
            ("to-split", Box::new(|this: &Delegate| this.set_mode(Mode::Split as u8))),
            ("split-type", Box::new(|this: &Delegate| this.perf_type(0.3, 10))),
            ("to-read", Box::new(|this: &Delegate| this.set_mode(Mode::Read as u8))),
        ];
        STEPS.with(|all| *all.borrow_mut() = steps.into_iter().rev().collect());
        let _ = crate::perf::take_summary();
        self.perf_next("open");
    }

    /// Report the phase that just ended and start the next one, a few
    /// seconds later (pictures drawn off the main thread land meanwhile).
    fn perf_next(&self, ended: &'static str) {
        let this = self.retain();
        let block = block2::RcBlock::new(move |_timer: std::ptr::NonNull<objc2_foundation::NSTimer>| {
            eprintln!("reze-perf phase={ended} stall-ms={:.0} {}", take_worst(), crate::perf::take_summary());
            let Some((name, step)) = STEPS.with(|all| all.borrow_mut().pop()) else {
                eprintln!("reze-perf done");
                return;
            };
            let _ = take_worst();
            let start = Instant::now();
            step(&this);
            eprintln!("reze-perf phase={name} action-ms={:.1}", start.elapsed().as_secs_f64() * 1000.0);
            this.perf_next(name);
        });
        unsafe { objc2_foundation::NSTimer::scheduledTimerWithTimeInterval_repeats_block(3.0, false, &block) };
    }

    /// Change the window's width by each step in turn, as a resize does.
    fn perf_resize(&self, steps: &[f64]) {
        let Some(window) = self.ivars().window.get() else { return };
        for step in steps {
            let mut frame = window.frame();
            frame.size.width += step;
            let _span = crate::perf::span("resize");
            window.setFrame_display(frame, true);
        }
    }

    /// The caret onto twenty lines in turn, down from the visible top.
    fn perf_caret(&self) {
        let Some(text) = self.ivars().text.get() else { return };
        let source = self.ivars().source.borrow().clone();
        let start = paragraph_at(&source, 0.02);
        let tail: Vec<usize> = source
            .match_indices('\n')
            .map(|(at, _)| source[..at + 1].encode_utf16().count())
            .filter(|&at| at >= start)
            .take(20)
            .collect();
        for at in tail {
            let _span = crate::perf::span("caret");
            text.setSelectedRange(NSRange::new(at, 0));
        }
    }

    /// Type `count` characters at a paragraph `fraction` into the note.
    fn perf_type(&self, fraction: f64, count: usize) {
        let Some(text) = self.ivars().text.get() else { return };
        let at = paragraph_at(&self.ivars().source.borrow(), fraction);
        text.setSelectedRange(NSRange::new(at, 0));
        text.scrollRangeToVisible(NSRange::new(at, 0));
        let letter = NSString::from_str("x");
        let text: Retained<objc2_app_kit::NSTextView> = text.retain();
        for _ in 0..count {
            let _span = crate::perf::span("keystroke");
            let _: () = unsafe { msg_send![&*text, insertText: &*letter] };
        }
    }
}
