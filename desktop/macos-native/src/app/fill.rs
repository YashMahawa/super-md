//! Pictures arriving from the drawing thread (`crate::pictures`): Read and
//! Split show their text at once with placeholders, and a light timer puts
//! each formula, figure and picture in place as it lands, keeping what is
//! at the top of the window where it is. Live's widgets are made again from
//! the warm cache. When nothing is left, a view whose placeholder could not
//! be filled in place (a table cell, a failed picture) renders once more.

use objc2::{DefinedClass, Message};
use objc2_app_kit::{NSScrollView, NSTextView};
use objc2_foundation::NSPoint;

use super::{Delegate, Mode};
use crate::pictures::Slots;
use crate::render_cache::Job;

/// What stays put while the view above it changes: a character and how far
/// below the window's top it sits.
pub(super) struct Anchor {
    character: usize,
    below: f64,
}

/// The character at the top of `scroll`'s window (nothing at the very top:
/// the view then stays at the top).
pub(super) fn anchor(scroll: &NSScrollView, text: &NSTextView) -> Option<Anchor> {
    let top = scroll.contentView().bounds().origin.y;
    if top <= 0.5 {
        return None;
    }
    let character = crate::split::top_character(text, top)?;
    let y = crate::split::y_of(text, character)?;
    Some(Anchor { character, below: y - top })
}

/// Scroll so `anchor`'s character is where it was.
pub(super) fn restore(scroll: &NSScrollView, text: &NSTextView, anchor: Option<Anchor>) {
    let Some(anchor) = anchor else { return };
    let Some(y) = crate::split::y_of(text, anchor.character) else { return };
    let clip = scroll.contentView();
    let origin = clip.bounds().origin;
    let top = (y - anchor.below).max(0.0);
    if (top - origin.y).abs() >= 0.5 {
        clip.scrollToPoint(NSPoint::new(origin.x, top));
        scroll.reflectScrolledClipView(&clip);
    }
}

/// Read's anchor across a new render: the source offset of the block at the
/// top (the text may differ), and how far below the top it sits.
pub(super) fn source_anchor(scroll: &NSScrollView, text: &NSTextView) -> Option<(usize, f64)> {
    let top = scroll.contentView().bounds().origin.y;
    if top <= 0.5 {
        return None;
    }
    let character = crate::split::top_character(text, top)?;
    let anchors = crate::split::anchors(text);
    let before = anchors.partition_point(|(reader, _)| *reader <= character).checked_sub(1)?;
    let (reader, source) = anchors[before];
    let y = crate::split::y_of(text, reader)?;
    Some((source, y - top))
}

pub(super) fn restore_source(scroll: &NSScrollView, text: &NSTextView, anchor: (usize, f64)) {
    let anchors = crate::split::anchors(text);
    let at = anchors.partition_point(|(_, source)| *source <= anchor.0);
    let Some(&(reader, _)) = at.checked_sub(1).and_then(|at| anchors.get(at)) else { return };
    restore(scroll, text, Some(Anchor { character: reader, below: anchor.1 }));
}

/// Jobs in document order, those from `fraction` of the way down first
/// (what the window shows), then the rest below, then above.
pub(super) fn from_view(mut jobs: Vec<Job>, fraction: f64) -> Vec<Job> {
    if jobs.is_empty() || fraction <= 0.0 {
        return jobs;
    }
    let start = ((jobs.len() as f64 * fraction.min(1.0)) as usize).saturating_sub(8).min(jobs.len());
    jobs.rotate_left(start);
    jobs
}

/// Fill `text`'s placeholders whose pictures landed, keeping its top.
/// Returns (placeholders left, render again).
fn fill_view(scroll: &NSScrollView, text: &NSTextView, slots: &Slots) -> (usize, bool) {
    let Some(storage) = (unsafe { text.textStorage() }) else { return (0, false) };
    if slots.slots.is_empty() {
        return (0, false);
    }
    let anchor = anchor(scroll, text);
    let found = crate::pictures::fill_storage(&storage, slots);
    restore(scroll, text, anchor);
    found
}

impl Delegate {
    /// Hand the last render's jobs to the drawing thread and watch for
    /// them, `fraction` of the way down the note first.
    pub(super) fn draw_later(&self, fraction: f64) {
        let jobs = crate::pictures::take_jobs();
        if jobs.is_empty() {
            return;
        }
        crate::pictures::submit(from_view(jobs, fraction));
        if self.ivars().pictures_asked.get().is_none() {
            self.ivars().pictures_asked.set(Some(std::time::Instant::now()));
        }
        // One look even if they all landed before the timer's first tick.
        self.ivars().landed_seen.set(u64::MAX);
        self.watch_pictures();
    }

    /// A timer, while pictures are being drawn, that fills them in.
    pub(super) fn watch_pictures(&self) {
        if self.ivars().watching.replace(true) {
            return;
        }
        let this = self.retain();
        let block = block2::RcBlock::new(move |timer: std::ptr::NonNull<objc2_foundation::NSTimer>| {
            if !this.pictures_landed() {
                unsafe { timer.as_ref() }.invalidate();
                this.ivars().watching.set(false);
            }
        });
        let timer = unsafe { objc2_foundation::NSTimer::timerWithTimeInterval_repeats_block(0.04, true, &block) };
        // In the common modes, so pictures still arrive while a menu is open
        // or the view is being scrolled.
        unsafe { objc2_foundation::NSRunLoop::currentRunLoop().addTimer_forMode(&timer, objc2_foundation::NSRunLoopCommonModes) };
    }

    /// Put what landed in place; `false` once nothing is left to wait for.
    fn pictures_landed(&self) -> bool {
        let landed = crate::render_cache::landed();
        let busy = crate::pictures::busy();
        let mode = self.mode();
        // Live may have widgets left over its drawing budget.
        let live_left = mode == Mode::Live && self.ivars().widgets.get().is_some_and(|widgets| widgets.pending() > 0);
        if landed == self.ivars().landed_seen.get() && !live_left {
            return busy;
        }
        let _span = crate::perf::span("fill");
        self.ivars().landed_seen.set(landed);
        let mut left = 0;
        if mode == Mode::Read {
            if let (Some(scroll), Some(text)) = (self.ivars().scroll.get(), self.ivars().text.get()) {
                let (waiting, again) = fill_view(scroll, text, &self.ivars().read_slots.borrow());
                left += waiting;
                self.ivars().read_again.set(self.ivars().read_again.get() || again);
            }
        }
        if mode == Mode::Split {
            if let Some(pane) = self.ivars().split.get() {
                let (waiting, again) = fill_view(&pane.scroll, &pane.text, &self.ivars().split_slots.borrow());
                left += waiting;
                self.ivars().split_again.set(self.ivars().split_again.get() || again);
            }
        }
        if mode == Mode::Live {
            left += self.update_widgets();
        }
        // A figure's SVG landed: its raster is the next job.
        let next = crate::pictures::take_jobs();
        if !next.is_empty() {
            crate::pictures::submit(next);
        }
        let busy = crate::pictures::busy();
        if !busy && left == 0 {
            self.pictures_done();
        }
        busy || left > 0
    }

    /// Everything landed: a view a late picture could not fill in place
    /// renders once more (all of it drawn now).
    fn pictures_done(&self) {
        if crate::perf::on() {
            if let Some(start) = self.ivars().pictures_asked.take() {
                eprintln!("reze-perf pictures-ready ms={:.0}", start.elapsed().as_secs_f64() * 1000.0);
            }
        }
        if self.ivars().read_again.replace(false) && self.mode() == Mode::Read {
            self.render(true);
        }
        if self.ivars().split_again.replace(false) && self.mode() == Mode::Split {
            self.render_split();
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::render_cache::{FileKey, Job};

    fn job(n: usize) -> Job {
        Job::File(FileKey { path: format!("/{n}").into(), stamp: Default::default() })
    }

    #[test]
    fn jobs_start_a_little_above_the_window() {
        let jobs: Vec<Job> = (0..100).map(job).collect();
        let order = super::from_view(jobs.clone(), 0.5);
        assert_eq!(order[0], job(42));
        assert_eq!(order[57], job(99));
        assert_eq!(order[58], job(0));
        assert_eq!(super::from_view(jobs.clone(), 0.0), jobs);
    }
}
