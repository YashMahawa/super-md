//! Animated GIFs in the reader and Live, cheap on memory and CPU: a GIF
//! animates only while it is being drawn. Each frame asks for a redraw; a
//! GIF scrolled out of view (or in a hidden tab) is not drawn, so its timer
//! stops at the next frame. Its decoded frames are freed after a while
//! off screen, keeping the last frame, and decoded again (off the main
//! thread) when it comes back. GIFs whose frames would need more than
//! `MAX_FRAMES_BYTES` stay still on their first frame.
use crate::assets::Image;
use gtk::{gdk, gdk_pixbuf, gio, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, SystemTime},
};

/// Decoded frames of one GIF (width × height × 4 bytes each) at most.
const MAX_FRAMES_BYTES: usize = 48 << 20;
/// How long a GIF may stay off screen before its frames are freed.
const KEEP_OFFSCREEN: Duration = Duration::from_secs(20);

pub(super) struct Gif {
    source: Image,
    /// The paintable to redraw (a `FormulaTexture`).
    target: glib::WeakRef<gdk::Paintable>,
    frames: RefCell<Option<gdk_pixbuf::PixbufAnimationIter>>,
    frame: RefCell<Option<gdk::Texture>>,
    drawn: Cell<bool>,
    loading: Cell<bool>,
    /// Not animatable (one frame, too large or undecodable).
    still: Cell<bool>,
    timer: RefCell<Option<glib::SourceId>>,
    release: RefCell<Option<glib::SourceId>>,
}

impl Gif {
    pub(super) fn new(source: Image, target: &impl IsA<gdk::Paintable>) -> Rc<Self> {
        Rc::new(Self {
            source,
            target: target.upcast_ref::<gdk::Paintable>().downgrade(),
            frames: RefCell::new(None),
            frame: RefCell::new(None),
            drawn: Cell::new(false),
            loading: Cell::new(false),
            still: Cell::new(false),
            timer: RefCell::new(None),
            release: RefCell::new(None),
        })
    }

    /// The frame to draw now, `None` until the first is decoded (draw the
    /// still picture meanwhile). Drawing keeps the animation running.
    pub(super) fn frame(self: &Rc<Self>) -> Option<gdk::Texture> {
        if self.still.get() {
            return None;
        }
        // Reduced motion (animations off in the desktop settings): the GIF
        // stays on its first frame.
        if !motion_allowed() {
            return self.frame.borrow().clone();
        }
        self.drawn.set(true);
        if let Some(release) = self.release.take() {
            release.remove();
        }
        if self.timer.borrow().is_none() {
            if self.frames.borrow().is_some() {
                self.schedule(Duration::ZERO);
            } else if !self.loading.replace(true) {
                self.load();
            }
        }
        self.frame.borrow().clone()
    }

    fn load(self: &Rc<Self>) {
        let source = self.source.clone();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let bytes = gio::spawn_blocking(move || {
                let bytes = source.gif_bytes()?;
                let (width, height, frames) = smd_portable::gif_frames(&bytes)?;
                let size = usize::from(width) * usize::from(height) * 4 * frames;
                (frames > 1 && size <= MAX_FRAMES_BYTES).then_some(bytes)
            })
            .await
            .ok()
            .flatten();
            let Some(gif) = weak.upgrade() else { return };
            let Some(bytes) = bytes else {
                gif.loading.set(false);
                gif.still.set(true);
                return;
            };
            let stream = gio::MemoryInputStream::from_bytes(&glib::Bytes::from_owned(bytes));
            let animation = gdk_pixbuf::PixbufAnimation::from_stream_future(&stream).await;
            let Some(gif) = weak.upgrade() else { return };
            gif.loading.set(false);
            match animation {
                Ok(animation) if !animation.is_static_image() => {
                    let frames = animation.iter(Some(SystemTime::now()));
                    gif.frame.replace(Some(gdk::Texture::for_pixbuf(&frames.pixbuf())));
                    let delay = frames.delay_time();
                    gif.frames.replace(Some(frames));
                    gif.redraw();
                    if let Some(delay) = delay {
                        gif.schedule(delay);
                    }
                }
                _ => gif.still.set(true),
            }
        });
    }

    fn schedule(self: &Rc<Self>, delay: Duration) {
        let weak = Rc::downgrade(self);
        // Browsers clamp very short GIF delays the same way.
        let delay = if delay < Duration::from_millis(20) { Duration::from_millis(100) } else { delay };
        let id = glib::timeout_add_local_once(delay, move || {
            if let Some(gif) = weak.upgrade() {
                gif.timer.take();
                gif.tick();
            }
        });
        if let Some(old) = self.timer.replace(Some(id)) {
            old.remove();
        }
    }

    fn tick(self: &Rc<Self>) {
        // Reduced motion stops it on the current frame.
        if !motion_allowed() || self.target.upgrade().is_none() {
            return;
        }
        // Held (not advanced) while no Super MD window has the focus.
        if !focused() {
            self.schedule(Duration::from_millis(400));
            return;
        }
        if !self.drawn.replace(false) || self.target.upgrade().is_none() {
            // Not drawn since the last frame: off screen. Pause, and free
            // the frames if it stays away.
            let weak = Rc::downgrade(self);
            let id = glib::timeout_add_local_once(KEEP_OFFSCREEN, move || {
                if let Some(gif) = weak.upgrade() {
                    gif.release.take();
                    if gif.timer.borrow().is_none() {
                        gif.frames.take();
                    }
                }
            });
            if let Some(old) = self.release.replace(Some(id)) {
                old.remove();
            }
            return;
        }
        let delay = {
            let frames = self.frames.borrow();
            let Some(frames) = frames.as_ref() else { return };
            if frames.advance(SystemTime::now()) {
                self.frame.replace(Some(gdk::Texture::for_pixbuf(&frames.pixbuf())));
            }
            frames.delay_time()
        };
        self.redraw();
        if let Some(delay) = delay {
            self.schedule(delay);
        }
    }

    fn redraw(&self) {
        if let Some(target) = self.target.upgrade() {
            target.invalidate_contents();
        }
    }
}

fn motion_allowed() -> bool {
    gtk::Settings::default().is_none_or(|settings| settings.is_gtk_enable_animations())
}

fn focused() -> bool {
    gtk::Window::list_toplevels()
        .into_iter()
        .filter_map(|widget| widget.downcast::<gtk::Window>().ok())
        .any(|window| window.is_active())
}

impl Drop for Gif {
    fn drop(&mut self) {
        for timer in [self.timer.take(), self.release.take()].into_iter().flatten() {
            timer.remove();
        }
    }
}
