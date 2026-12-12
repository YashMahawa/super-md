//! The theme colour swatches in Settings, drawn as GTK's (`appearance.rs`
//! `draw_swatch`): the System accent split on the diagonal, Reze red as four
//! tones in quarters, the Material seeds solid, the multicolour palettes as
//! a half and two quarters, and Lazy Sunday as the cat. Round buttons; the
//! chosen one is a rounded square. Choosing Lazy Sunday meows.

use std::cell::{Cell, OnceCell, RefCell};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::{NSAccessibility, NSAccessibilityElement, NSBezierPath, NSColor, NSEvent, NSGraphicsContext, NSPopUpButton, NSSound, NSTextField, NSView};
use objc2_foundation::{NSAffineTransform, NSArray, NSData, NSNumber, NSObject, NSPoint, NSRect, NSSize, NSString};
use serde_json::json;

pub const SIZE: f64 = 44.0;
pub const GAP: f64 = 8.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    System,
    Reze,
    Mono,
    Multi,
    Cat,
}

fn kind(id: &str) -> Kind {
    match id {
        "system" => Kind::System,
        "red" => Kind::Reze,
        "blueprint" | "lagoon" | "fuchsia" | "marigold" => Kind::Multi,
        "lazy-sunday" => Kind::Cat,
        _ => Kind::Mono,
    }
}

/// GTK's caption under the swatches.
pub fn caption(id: &str, label: &str) -> String {
    let what = match kind(id) {
        Kind::System => "Follows your desktop",
        Kind::Reze => "Reze palette",
        Kind::Mono => "Material palette from one color",
        Kind::Multi => "Multicolor palette",
        Kind::Cat => "Cozy cats behind your notes",
    };
    format!("{label} · {what}")
}

/// The colours a swatch shows, as GTK's `swatch_colors`.
fn colors(id: &str, scheme: &str) -> Vec<Retained<NSColor>> {
    let value = json!({ "accent": id });
    let roles: &[&str] = match kind(id) {
        Kind::Reze => &["primary", "secondary-container", "tertiary", "surface-high"],
        Kind::Mono => &["primary"],
        Kind::Multi => &["primary", "heading", "surface-high"],
        Kind::Cat => &["primary-container", "on-primary-container"],
        Kind::System => {
            let accent = NSColor::controlAccentColor();
            let paper = if scheme == "light" { NSColor::whiteColor() } else { NSColor::blackColor() };
            let container = accent.blendedColorWithFraction_ofColor(0.6, &paper).unwrap_or_else(|| accent.clone());
            return vec![accent, container];
        }
    };
    roles
        .iter()
        .filter_map(|role| crate::theme::role(&value, scheme, role))
        .map(|rgb| {
            let [r, g, b] = crate::theme::rgb(rgb).map(|c| f64::from(c) / 255.0);
            NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, 1.0)
        })
        .collect()
}

fn fill(r: NSRect) {
    NSBezierPath::fillRect(r);
}

fn draw(id: &str, scheme: &str, r: NSRect) {
    let colors = colors(id, scheme);
    let (x, y, w, h) = (r.origin.x, r.origin.y, r.size.width, r.size.height);
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    match (kind(id), colors.as_slice()) {
        (Kind::System, [primary, container, ..]) => {
            container.setFill();
            fill(r);
            primary.setFill();
            let path = NSBezierPath::bezierPath();
            path.moveToPoint(NSPoint::new(x, y));
            path.lineToPoint(NSPoint::new(x + w, y));
            path.lineToPoint(NSPoint::new(x, y + h));
            path.closePath();
            path.fill();
        }
        (Kind::Multi, [top, left, right, ..]) => {
            right.setFill();
            fill(r);
            top.setFill();
            fill(NSRect::new(r.origin, NSSize::new(w, h / 2.0)));
            left.setFill();
            fill(NSRect::new(NSPoint::new(x, cy), NSSize::new(w / 2.0, h / 2.0)));
        }
        (Kind::Reze, [primary, secondary, tertiary, surface, ..]) => {
            for (color, qx, qy) in [(primary, x, y), (tertiary, cx, y), (secondary, x, cy), (surface, cx, cy)] {
                color.setFill();
                fill(NSRect::new(NSPoint::new(qx, qy), NSSize::new(w / 2.0, h / 2.0)));
            }
        }
        (Kind::Cat, [fur, face, ..]) => {
            fur.setFill();
            fill(r);
            cat(cx, cy, w / 28.0, fur, face);
        }
        (_, [solid, ..]) => {
            solid.setFill();
            fill(r);
        }
        _ => {}
    }
}

/// GTK's `draw_cat`: ears, head and whiskers in `face`, closed eyes and a
/// nose in `fur`, on a 24-unit grid.
fn cat(cx: f64, cy: f64, scale: f64, fur: &NSColor, face: &NSColor) {
    NSGraphicsContext::saveGraphicsState_class();
    let transform = NSAffineTransform::transform();
    transform.translateXBy_yBy(cx - 12.0 * scale, cy - 12.0 * scale);
    transform.scaleBy(scale);
    let _: () = unsafe { msg_send![&transform, concat] };
    face.setFill();
    face.setStroke();
    for (base, tip, inner) in [((4.4, 11.0), (5.0, 3.4), (10.4, 7.4)), ((19.6, 11.0), (19.0, 3.4), (13.6, 7.4))] {
        let ear = NSBezierPath::bezierPath();
        ear.moveToPoint(NSPoint::new(base.0, base.1));
        ear.lineToPoint(NSPoint::new(tip.0, tip.1));
        ear.lineToPoint(NSPoint::new(inner.0, inner.1));
        ear.closePath();
        ear.fill();
    }
    NSBezierPath::bezierPathWithOvalInRect(NSRect::new(NSPoint::new(12.0 - 8.2, 13.6 - 6.6), NSSize::new(16.4, 13.2))).fill();
    let whiskers = NSBezierPath::bezierPath();
    whiskers.setLineWidth(0.7);
    whiskers.setLineCapStyle(objc2_app_kit::NSLineCapStyle::Round);
    for (from, to) in [((5.0, 15.2), (1.4, 14.4)), ((5.2, 16.6), (1.8, 17.6)), ((19.0, 15.2), (22.6, 14.4)), ((18.8, 16.6), (22.2, 17.6))] {
        whiskers.moveToPoint(NSPoint::new(from.0, from.1));
        whiskers.lineToPoint(NSPoint::new(to.0, to.1));
    }
    whiskers.stroke();
    fur.setFill();
    fur.setStroke();
    for x in [8.6, 15.4] {
        // A lower arc: a closed eye (y grows downward here, as in Cairo).
        let eye = NSBezierPath::bezierPath();
        eye.appendBezierPathWithArcWithCenter_radius_startAngle_endAngle_clockwise(NSPoint::new(x, 12.4), 1.7, 45.0, 135.0, false);
        eye.setLineWidth(1.2);
        eye.stroke();
    }
    let nose = NSBezierPath::bezierPath();
    nose.moveToPoint(NSPoint::new(11.0, 15.4));
    nose.lineToPoint(NSPoint::new(13.0, 15.4));
    nose.lineToPoint(NSPoint::new(12.0, 16.6));
    nose.closePath();
    nose.fill();
    NSGraphicsContext::restoreGraphicsState_class();
}

thread_local! {
    static MEOW: RefCell<Option<Retained<NSSound>>> = const { RefCell::new(None) };
}

/// The meow GTK, Windows and Android play for Lazy Sunday.
pub fn meow() {
    let data = NSData::with_bytes(include_bytes!("../../windows-native/src/meow.wav"));
    let Some(sound) = NSSound::initWithData(NSSound::alloc(), &data) else { return };
    sound.setVolume(0.7);
    sound.play();
    MEOW.with(|slot| slot.replace(Some(sound)));
}

pub struct Ivars {
    chosen: Cell<Option<usize>>,
    scheme: RefCell<String>,
    popup: OnceCell<Retained<NSPopUpButton>>,
    target: OnceCell<Retained<AnyObject>>,
    caption: OnceCell<Retained<NSTextField>>,
    /// The swatches as VoiceOver's radio buttons, made again when the
    /// choice changes.
    access: RefCell<Option<Retained<NSArray<AnyObject>>>>,
}

/// One swatch for VoiceOver: pressing it chooses its colour.
pub struct SwatchIvars {
    owner: objc2::rc::Weak<Swatches>,
    index: usize,
}

define_class!(
    #[unsafe(super(NSAccessibilityElement, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RezeSwatch"]
    #[ivars = SwatchIvars]
    struct Swatch;

    impl Swatch {
        #[unsafe(method(accessibilityPerformPress))]
        fn perform_press(&self) -> objc2::runtime::Bool {
            let Some(owner) = self.ivars().owner.load() else { return false.into() };
            owner.pick(self.ivars().index);
            true.into()
        }
    }
);

define_class!(
    /// The row of swatches; a click chooses through the (hidden) pop-up the
    /// app already answers.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    pub struct Swatches;

    impl Swatches {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let scheme = self.ivars().scheme.borrow().clone();
            let hairline = NSColor::colorWithSRGBRed_green_blue_alpha(0.5, 0.5, 0.5, 0.22);
            for (index, (id, _)) in crate::theme::ACCENTS.iter().enumerate() {
                let r = Self::cell(index);
                let chosen = self.ivars().chosen.get() == Some(index);
                let radius = if chosen { 12.0 } else { SIZE / 2.0 };
                let shape = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(r, radius, radius);
                NSGraphicsContext::saveGraphicsState_class();
                shape.addClip();
                draw(id, &scheme, r);
                NSGraphicsContext::restoreGraphicsState_class();
                hairline.setStroke();
                let edge = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(
                    NSRect::new(NSPoint::new(r.origin.x + 0.5, r.origin.y + 0.5), NSSize::new(SIZE - 1.0, SIZE - 1.0)),
                    radius - 0.5,
                    radius - 0.5,
                );
                edge.setLineWidth(1.0);
                edge.stroke();
            }
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let at = self.convertPoint_fromView(event.locationInWindow(), None);
            let Some(index) = (0..crate::theme::ACCENTS.len()).find(|index| {
                let r = Self::cell(*index);
                at.x >= r.origin.x && at.x <= r.origin.x + SIZE && at.y >= r.origin.y && at.y <= r.origin.y + SIZE
            }) else {
                return;
            };
            self.pick(index);
        }

        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }

        #[unsafe(method(canBecomeKeyView))]
        fn can_become_key_view(&self) -> bool {
            true
        }

        /// The keyboard: arrows move the choice (a radio group's keys),
        /// Space or Return chooses the focused swatch; Tab moves on.
        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            let count = crate::theme::ACCENTS.len();
            let at = self.ivars().chosen.get();
            match crate::page_focus::swatch_key(event.keyCode(), at, count) {
                Some(index) => self.pick(index),
                None => {
                    let _: () = unsafe { msg_send![super(self), keyDown: event] };
                }
            }
        }

        #[unsafe(method(focusRingMaskBounds))]
        fn focus_ring_mask_bounds(&self) -> NSRect {
            Self::cell(self.ivars().chosen.get().unwrap_or(0))
        }

        #[unsafe(method(drawFocusRingMask))]
        fn draw_focus_ring_mask(&self) {
            let index = self.ivars().chosen.get();
            let radius = if index.is_some() { 12.0 } else { SIZE / 2.0 };
            NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(Self::cell(index.unwrap_or(0)), radius, radius).fill();
        }

        #[unsafe(method(isAccessibilityElement))]
        fn is_accessibility_element(&self) -> bool {
            true
        }

        #[unsafe(method_id(accessibilityRole))]
        fn accessibility_role(&self) -> Option<Retained<NSString>> {
            Some(unsafe { objc2_app_kit::NSAccessibilityRadioGroupRole }.retain())
        }

        #[unsafe(method_id(accessibilityLabel))]
        fn accessibility_label(&self) -> Option<Retained<NSString>> {
            Some(NSString::from_str("Theme colour"))
        }

        #[unsafe(method_id(accessibilityChildren))]
        fn accessibility_children(&self) -> Option<Retained<NSArray<AnyObject>>> {
            let cached = self.ivars().access.borrow().clone();
            Some(cached.unwrap_or_else(|| {
                let made = self.elements();
                self.ivars().access.replace(Some(made.clone()));
                made
            }))
        }
    }
);

impl Swatches {
    pub fn width() -> f64 {
        crate::theme::ACCENTS.len() as f64 * (SIZE + GAP) - GAP + 2.0
    }

    fn cell(index: usize) -> NSRect {
        NSRect::new(NSPoint::new(1.0 + index as f64 * (SIZE + GAP), 1.0), NSSize::new(SIZE, SIZE))
    }

    pub fn new(mtm: MainThreadMarker, origin: NSPoint, popup: &NSPopUpButton, target: &AnyObject, caption: &NSTextField) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars {
            chosen: Cell::new(None),
            scheme: RefCell::new("light".to_owned()),
            popup: OnceCell::new(),
            target: OnceCell::new(),
            caption: OnceCell::new(),
            access: RefCell::new(None),
        });
        let frame = NSRect::new(origin, NSSize::new(Self::width(), SIZE + 2.0));
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };
        let _ = this.ivars().popup.set(popup.retain());
        let _ = this.ivars().target.set(target.retain());
        let _ = this.ivars().caption.set(caption.retain());
        this
    }

    /// Choose swatch `index`, as a click on it does.
    fn pick(&self, index: usize) {
        let Some((id, _)) = crate::theme::ACCENTS.get(index) else { return };
        self.set_chosen(Some(index));
        if let (Some(popup), Some(target)) = (self.ivars().popup.get(), self.ivars().target.get()) {
            popup.selectItemAtIndex(index as isize);
            let _: () = unsafe { msg_send![&**target, accentChosen: &**popup] };
        }
        if *id == "lazy-sunday" {
            meow();
        }
    }

    fn elements(&self) -> Retained<NSArray<AnyObject>> {
        let mtm = self.mtm();
        let chosen = self.ivars().chosen.get();
        let mut out: Vec<Retained<AnyObject>> = Vec::new();
        for (index, (id, label)) in crate::theme::ACCENTS.iter().enumerate() {
            let element = Swatch::alloc(mtm).set_ivars(SwatchIvars { owner: objc2::rc::Weak::from(self), index });
            let element: Retained<Swatch> = unsafe { msg_send![super(element), init] };
            element.setAccessibilityRole(Some(unsafe { objc2_app_kit::NSAccessibilityRadioButtonRole }));
            element.setAccessibilityLabel(Some(&NSString::from_str(label)));
            element.setAccessibilityHelp(Some(&NSString::from_str(&caption(id, label))));
            let on = NSNumber::new_bool(chosen == Some(index));
            unsafe {
                element.setAccessibilityValue(Some(&*on as &AnyObject));
                element.setAccessibilityParent(Some(self));
            }
            element.setAccessibilitySelected(chosen == Some(index));
            element.setAccessibilityFrameInParentSpace(Self::cell(index));
            out.push(Retained::into_super(Retained::into_super(Retained::into_super(element))));
        }
        NSArray::from_retained_slice(&out)
    }

    pub fn set_scheme(&self, scheme: &str) {
        *self.ivars().scheme.borrow_mut() = scheme.to_owned();
        self.setNeedsDisplay(true);
    }

    pub fn set_chosen(&self, index: Option<usize>) {
        self.ivars().chosen.set(index);
        if let Some(caption) = self.ivars().caption.get() {
            let text = index.and_then(|index| crate::theme::ACCENTS.get(index)).map(|(id, label)| caption_text(id, label));
            caption.setStringValue(&NSString::from_str(text.as_deref().unwrap_or("")));
        }
        self.ivars().access.replace(None);
        self.noteFocusRingMaskChanged();
        unsafe { objc2_app_kit::NSAccessibilityPostNotification(self, objc2_app_kit::NSAccessibilityValueChangedNotification) };
        self.setNeedsDisplay(true);
    }
}

fn caption_text(id: &str, label: &str) -> String {
    caption(id, label)
}

#[cfg(test)]
mod tests {
    #[test]
    fn captions_follow_gtk() {
        assert_eq!(super::caption("red", "Reze red"), "Reze red · Reze palette");
        assert_eq!(super::caption("lazy-sunday", "Lazy Sunday"), "Lazy Sunday · Cozy cats behind your notes");
        assert_eq!(super::caption("marigold", "Marigold"), "Marigold · Multicolor palette");
    }
}
