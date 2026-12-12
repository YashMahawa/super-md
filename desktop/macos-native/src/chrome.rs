//! The window's chrome, drawn as the GTK app's M3 header (see
//! `chrome_layout`): Manrope labels, the shared icon set tinted to the
//! palette, round and pill buttons, tab pills and the zoom slider. One view
//! draws and answers for all of it.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::OnceLock;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::{
    NSAccessibility, NSAccessibilityElement, NSAttributedStringNSExtendedStringDrawing, NSAttributedStringNSStringDrawing, NSBezierPath, NSColor, NSColorSpace,
    NSEvent, NSFont, NSFontAttributeName, NSFontVariationAttribute, NSForegroundColorAttributeName, NSImage,
    NSLineBreakMode, NSMutableParagraphStyle, NSParagraphStyleAttributeName, NSResponder, NSStringDrawingOptions,
    NSTrackingArea, NSTrackingAreaOptions, NSView,
};
use objc2_foundation::{NSArray, NSAttributedString, NSDictionary, NSNumber, NSObject, NSPoint, NSRect, NSSize, NSString};

use crate::chrome_layout::{self as layout, Command, Item, Part, Strip};
use crate::style::Ink;

// ---- Manrope --------------------------------------------------------------

static MANROPE: &[u8] = include_bytes!("../../../smd-core/fonts/Manrope.ttf");
static JETBRAINS: &[u8] = include_bytes!("../../../smd-core/fonts/JetBrainsMono.ttf");

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFDataCreate(allocator: *const c_void, bytes: *const u8, length: isize) -> *const c_void;
    fn CFRelease(object: *const c_void);
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGDataProviderCreateWithCFData(data: *const c_void) -> *const c_void;
    fn CGDataProviderRelease(provider: *const c_void);
    fn CGFontCreateWithDataProvider(provider: *const c_void) -> *const c_void;
    fn CGFontCopyPostScriptName(font: *const c_void) -> *const c_void;
    fn CGFontRelease(font: *const c_void);
}

#[link(name = "CoreText", kind = "framework")]
extern "C" {
    fn CTFontManagerRegisterGraphicsFont(font: *const c_void, error: *mut *const c_void) -> bool;
}

/// Register the bundled Manrope (GTK's interface face) once; its
/// PostScript name, or `None` if it would not load.
fn manrope_name() -> Option<&'static str> {
    static NAME: OnceLock<Option<String>> = OnceLock::new();
    NAME.get_or_init(|| register(MANROPE)).as_deref()
}

/// The bundled JetBrains Mono (GTK's code face), registered once.
fn mono_name() -> Option<&'static str> {
    static NAME: OnceLock<Option<String>> = OnceLock::new();
    NAME.get_or_init(|| register(JETBRAINS)).as_deref()
}

/// Register a bundled font with the process; its PostScript name.
fn register(bytes: &'static [u8]) -> Option<String> {
    unsafe {
        let data = CFDataCreate(std::ptr::null(), bytes.as_ptr(), bytes.len() as isize);
        if data.is_null() {
            return None;
        }
        let provider = CGDataProviderCreateWithCFData(data);
        CFRelease(data);
        if provider.is_null() {
            return None;
        }
        let font = CGFontCreateWithDataProvider(provider);
        CGDataProviderRelease(provider);
        if font.is_null() {
            return None;
        }
        let mut error = std::ptr::null();
        let registered = CTFontManagerRegisterGraphicsFont(font, &mut error);
        if !error.is_null() {
            CFRelease(error);
        }
        let name = CGFontCopyPostScriptName(font);
        CGFontRelease(font);
        if name.is_null() {
            return None;
        }
        // A CFString is an NSString.
        let text = (*(name as *const NSString)).to_string();
        CFRelease(name);
        if !registered {
            eprintln!("{text} was already registered or could not be");
        }
        Some(text)
    }
}

/// Manrope at `size` points and `weight` (100–900: GTK's 500 for chrome
/// labels), else the system face.
pub fn manrope(size: f64, weight: f64) -> Retained<NSFont> {
    let fallback = || NSFont::systemFontOfSize_weight(size, ((weight - 400.0) / 500.0).clamp(-0.8, 0.8));
    weighted(manrope_name(), size, weight).unwrap_or_else(fallback)
}

/// JetBrains Mono at `size` points and `weight`, else the system's mono.
pub fn mono(size: f64, weight: f64) -> Retained<NSFont> {
    let fallback = || NSFont::monospacedSystemFontOfSize_weight(size, ((weight - 400.0) / 500.0).clamp(-0.8, 0.8));
    weighted(mono_name(), size, weight).unwrap_or_else(fallback)
}

/// `mono` with its ligatures and contextual alternates off, for Source:
/// JetBrains Mono's `calt` draws `-->`, `!=` or `<=` as one arrow or
/// sign, which hides what was typed (GTK's source sets `liga 0`).
pub fn mono_plain(size: f64, weight: f64) -> Retained<NSFont> {
    let font = mono(size, weight);
    let setting = |kind: u32, selector: u32| -> Retained<NSDictionary<NSString, AnyObject>> {
        let keys: [&NSString; 2] = unsafe { [objc2_app_kit::NSFontFeatureTypeIdentifierKey, objc2_app_kit::NSFontFeatureSelectorIdentifierKey] };
        let (kind, selector) = (NSNumber::new_u32(kind), NSNumber::new_u32(selector));
        NSDictionary::from_slices(&keys, &[&*kind as &AnyObject, &*selector as &AnyObject])
    };
    // kLigaturesType: common and rare ligatures off; kContextualAlternatesType: off.
    let settings = [setting(1, 3), setting(1, 7), setting(36, 1)];
    let list: Retained<objc2_foundation::NSArray<NSDictionary<NSString, AnyObject>>> = objc2_foundation::NSArray::from_retained_slice(&settings);
    let key: &NSString = unsafe { objc2_app_kit::NSFontFeatureSettingsAttribute };
    let attributes: Retained<NSDictionary<NSString, AnyObject>> = NSDictionary::from_slices(&[key], &[&*list as &AnyObject]);
    let descriptor = unsafe { font.fontDescriptor().fontDescriptorByAddingAttributes(&attributes) };
    NSFont::fontWithDescriptor_size(&descriptor, size).unwrap_or(font)
}

fn weighted(name: Option<&str>, size: f64, weight: f64) -> Option<Retained<NSFont>> {
    // Made once per name, size and weight: a new variable-font instance per
    // call made Read's every run slow (and its layout too, with fonts that
    // never compare equal).
    thread_local! {
        static FONTS: std::cell::RefCell<std::collections::HashMap<(&'static str, u64, u64), Option<Retained<NSFont>>>> = Default::default();
    }
    let name: &'static str = match name? {
        name if Some(name) == manrope_name() => manrope_name()?,
        name if Some(name) == mono_name() => mono_name()?,
        name => return made(name, size, weight),
    };
    let key = (name, size.to_bits(), weight.to_bits());
    if let Some(found) = FONTS.with(|fonts| fonts.borrow().get(&key).cloned()) {
        return found;
    }
    let font = made(name, size, weight);
    FONTS.with(|fonts| fonts.borrow_mut().insert(key, font.clone()));
    font
}

fn made(name: &str, size: f64, weight: f64) -> Option<Retained<NSFont>> {
    let base = NSFont::fontWithName_size(&NSString::from_str(name), size)?;
    // The variable font's weight axis ('wght').
    let axis = NSNumber::new_u32(0x7767_6874);
    let value = NSNumber::new_f64(weight);
    let axes: Retained<NSDictionary<NSNumber, AnyObject>> = NSDictionary::from_slices(&[&*axis], &[&*value as &AnyObject]);
    let key: &NSString = unsafe { NSFontVariationAttribute };
    let attributes: Retained<NSDictionary<NSString, AnyObject>> = NSDictionary::from_slices(&[key], &[&*axes as &AnyObject]);
    let descriptor = unsafe { base.fontDescriptor().fontDescriptorByAddingAttributes(&attributes) };
    Some(NSFont::fontWithDescriptor_size(&descriptor, size).unwrap_or(base))
}

fn label(text: &str, font: &NSFont, color: &NSColor) -> Retained<NSAttributedString> {
    let keys: [&NSString; 2] = unsafe { [NSFontAttributeName, NSForegroundColorAttributeName] };
    let values: [&AnyObject; 2] = [font, color];
    let attributes = NSDictionary::from_slices(&keys, &values);
    unsafe { NSAttributedString::new_with_attributes(&NSString::from_str(text), &attributes) }
}

/// Draw `text` in `font` from `x`, centred on `middle`, cut short with an
/// ellipsis past `max` points; its width.
pub(crate) fn draw_text(text: &str, font: &NSFont, color: &NSColor, x: f64, middle: f64, max: f64) -> f64 {
    let para = NSMutableParagraphStyle::new();
    para.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    let keys: [&NSString; 3] = unsafe { [NSFontAttributeName, NSForegroundColorAttributeName, NSParagraphStyleAttributeName] };
    let values: [&AnyObject; 3] = [font, color, &para];
    let attributes = NSDictionary::from_slices(&keys, &values);
    let piece = unsafe { NSAttributedString::new_with_attributes(&NSString::from_str(text), &attributes) };
    let size = piece.size();
    let width = max.max(0.0).min(size.width.ceil() + 1.0);
    piece.drawWithRect_options_context(
        NSRect::new(NSPoint::new(x, middle - size.height / 2.0), NSSize::new(width, size.height)),
        NSStringDrawingOptions::UsesLineFragmentOrigin | NSStringDrawingOptions::TruncatesLastVisibleLine,
        None,
    );
    width
}

/// `text`'s width in `font`.
pub(crate) fn width(text: &str, font: &NSFont) -> f64 {
    label(text, font, &NSColor::textColor()).size().width
}

/// A chrome label's width at 14 points.
fn measure(text: &str) -> f64 {
    label(text, &manrope(14.0, 500.0), &NSColor::textColor()).size().width
}

// ---- Icons ----------------------------------------------------------------

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        &[$(($name, include_str!(concat!("../../icons/", $name, ".svg")))),*]
    };
}

const ICONS: &[(&str, &str)] = icons![
    "SidebarSimple", "FolderOpen", "File", "FloppyDisk", "Undo", "Redo", "MagnifyingGlass", "ShareNetwork", "More",
    "Export", "GearSix", "Fullscreen", "Lock", "LockOpen", "X", "Plus", "FolderSearch", "CaretDown", "MatchCase",
    "Code", "FindNext", "FindPrevious", "FindReplace", "WholeWord", "Regex",
];

/// A colour as sRGB bytes, as it resolves now (dynamic system colours
/// follow the drawing appearance).
fn rgb(color: &NSColor) -> [u8; 3] {
    let Some(color) = color.colorUsingColorSpace(&NSColorSpace::sRGBColorSpace()) else { return [0, 0, 0] };
    [color.redComponent(), color.greenComponent(), color.blueComponent()].map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// The icon `name` in `color`, `size` points square.
pub(crate) fn icon(name: &str, color: &NSColor, size: f64, scale: f64) -> Option<Retained<NSImage>> {
    thread_local! {
        static CACHE: RefCell<HashMap<(String, [u8; 3], u32, u32), Retained<NSImage>>> = RefCell::new(HashMap::new());
    }
    let ink = rgb(color);
    let key = (name.to_owned(), ink, (size * 10.0) as u32, (scale * 10.0) as u32);
    if let Some(image) = CACHE.with(|cache| cache.borrow().get(&key).cloned()) {
        return Some(image);
    }
    let source = ICONS.iter().find(|(icon, _)| *icon == name)?.1;
    let hex = format!("#{:02x}{:02x}{:02x}", ink[0], ink[1], ink[2]);
    let mut svg = source.replace("#000", &hex);
    // Filled icons leave the fill to the default (black): set it.
    let root = svg.find('>').unwrap_or(0);
    if !svg[..root].contains("fill=") {
        svg.insert_str(4, &format!(" fill=\"{hex}\""));
    }
    let (image, _) = crate::figures::svg_image(&svg, scale.max(1.0), |_| (size, size))?;
    image.setSize(NSSize::new(size, size));
    CACHE.with(|cache| cache.borrow_mut().insert(key, image.clone()));
    Some(image)
}

// ---- Drawing --------------------------------------------------------------

fn rect(r: layout::Rect) -> NSRect {
    NSRect::new(NSPoint::new(r.x, r.y), NSSize::new(r.width, r.height))
}

pub(crate) fn round(r: NSRect, radius: f64, fill: &NSColor) {
    let radius = radius.min(r.size.height / 2.0).min(r.size.width / 2.0);
    fill.setFill();
    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(r, radius, radius).fill();
}

pub(crate) fn outline(r: NSRect, radius: f64, color: &NSColor) {
    let inset = NSRect::new(NSPoint::new(r.origin.x + 0.5, r.origin.y + 0.5), NSSize::new(r.size.width - 1.0, r.size.height - 1.0));
    let radius = (radius.min(inset.size.height / 2.0)).max(0.0);
    let path = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(inset, radius, radius);
    path.setLineWidth(1.0);
    color.setStroke();
    path.stroke();
}

pub(crate) fn mix(a: &NSColor, b: &NSColor, amount: f64) -> Retained<NSColor> {
    a.blendedColorWithFraction_ofColor(amount, b).unwrap_or_else(|| a.retain())
}

struct Painter<'a> {
    ink: &'a Ink,
    scale: f64,
}

impl Painter<'_> {
    fn icon(&self, name: &str, color: &NSColor, size: f64, centre: NSPoint) {
        if let Some(image) = icon(name, color, size, self.scale) {
            image.drawInRect(NSRect::new(NSPoint::new(centre.x - size / 2.0, centre.y - size / 2.0), NSSize::new(size, size)));
        }
    }

    fn text(&self, text: &str, color: &NSColor, x: f64, r: NSRect, max: f64) {
        let font = manrope(14.0, 500.0);
        let piece = label(text, &font, color);
        let size = piece.size();
        let para = NSMutableParagraphStyle::new();
        para.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        let keys: [&NSString; 3] = unsafe { [NSFontAttributeName, NSForegroundColorAttributeName, NSParagraphStyleAttributeName] };
        let values: [&AnyObject; 3] = [&font, color, &para];
        let attributes = NSDictionary::from_slices(&keys, &values);
        let piece = unsafe { NSAttributedString::new_with_attributes(&NSString::from_str(text), &attributes) };
        let y = r.origin.y + (r.size.height - size.height) / 2.0;
        piece.drawWithRect_options_context(
            NSRect::new(NSPoint::new(x, y), NSSize::new(max.min(size.width.ceil() + 1.0), size.height)),
            NSStringDrawingOptions::UsesLineFragmentOrigin | NSStringDrawingOptions::TruncatesLastVisibleLine,
            None,
        );
    }

    fn centre(r: NSRect) -> NSPoint {
        NSPoint::new(r.origin.x + r.size.width / 2.0, r.origin.y + r.size.height / 2.0)
    }

    fn item(&self, item: &Item, hover: bool) {
        let ink = self.ink;
        let r = rect(item.rect);
        let hovered = mix(&ink.raised, &ink.text, 0.09);
        match &item.part {
            Part::Icon { icon, on } => {
                let color = if *on {
                    round(r, 18.0, &ink.accent);
                    &ink.on_accent
                } else {
                    if hover {
                        round(r, 18.0, &ink.raised);
                    }
                    &ink.text
                };
                self.icon(icon, color, 22.0, Self::centre(r));
            }
            Part::Labeled { icon, label } => {
                if hover {
                    round(r, 18.0, &ink.raised);
                }
                self.icon(icon, &ink.text, 22.0, NSPoint::new(r.origin.x + 16.0 + 11.0, Self::centre(r).y));
                self.text(label, &ink.text, r.origin.x + 16.0 + 22.0 + 8.0, r, r.size.width);
            }
            Part::Primary { icon, label } => {
                let fill = if hover { mix(&ink.accent, &ink.text, 0.12) } else { ink.accent.clone() };
                round(r, 20.0, &fill);
                match label {
                    Some(label) => {
                        self.icon(icon, &ink.on_accent, 22.0, NSPoint::new(r.origin.x + 16.0 + 11.0, Self::centre(r).y));
                        self.text(label, &ink.on_accent, r.origin.x + 16.0 + 22.0 + 8.0, r, r.size.width);
                    }
                    None => self.icon(icon, &ink.on_accent, 22.0, Self::centre(r)),
                }
            }
            Part::Tab { title, selected } => {
                let color = if *selected {
                    round(r, 18.0, &ink.tonal);
                    &ink.on_tonal
                } else {
                    if hover {
                        round(r, 18.0, &mix(&ink.paper, &ink.raised, 0.5));
                    }
                    &ink.text
                };
                let close = rect(layout::tab_close(item.rect));
                self.text(title, color, r.origin.x + 30.0, r, close.origin.x - r.origin.x - 30.0 - 4.0);
                self.icon("X", color, 16.0, Self::centre(close));
            }
            Part::Add => {
                if hover {
                    round(r, 20.0, &ink.text.colorWithAlphaComponent(0.09));
                }
                self.icon("Plus", &ink.text, 18.0, Self::centre(r));
            }
            Part::Mode { label, selected, enabled } => {
                let color = if *selected {
                    round(r, 18.0, &ink.accent);
                    ink.on_accent.clone()
                } else {
                    if hover && *enabled {
                        round(r, 18.0, &ink.raised);
                    }
                    if *enabled { ink.text.clone() } else { ink.text.colorWithAlphaComponent(0.5) }
                };
                let width = measure(label);
                self.text(label, &color, r.origin.x + (r.size.width - width) / 2.0, r, r.size.width);
            }
            Part::Slider { fraction } => {
                let middle = r.origin.y + r.size.height / 2.0;
                let handle = r.origin.x + 6.0 + fraction * (r.size.width - 12.0);
                if handle - 6.0 > r.origin.x + 2.0 {
                    round(NSRect::new(NSPoint::new(r.origin.x, middle - 8.0), NSSize::new(handle - 6.0 - r.origin.x, 16.0)), 8.0, &ink.accent);
                }
                if r.origin.x + r.size.width > handle + 8.0 {
                    round(NSRect::new(NSPoint::new(handle + 6.0, middle - 8.0), NSSize::new(r.origin.x + r.size.width - handle - 6.0, 16.0)), 8.0, &ink.tonal);
                }
                round(NSRect::new(NSPoint::new(handle - 2.0, middle - 14.0), NSSize::new(4.0, 28.0)), 2.0, &ink.accent);
            }
            Part::Percent(text) => {
                let fill = if hover { mix(&ink.tonal, &ink.on_tonal, 0.08) } else { ink.tonal.clone() };
                round(r, 12.0, &fill);
                let width = measure(text);
                self.text(text, &ink.on_tonal, r.origin.x + (r.size.width - width) / 2.0, r, r.size.width);
            }
            Part::Tonal { icon } => {
                round(r, 18.0, if hover { &hovered } else { &ink.raised });
                outline(r, 18.0, &ink.line);
                self.icon(icon, &ink.text, 24.0, Self::centre(r));
            }
            Part::Lock { locked } => {
                if *locked {
                    round(r, 18.0, if hover { &hovered } else { &ink.raised });
                    outline(r, 18.0, &ink.line);
                } else if hover {
                    round(r, 18.0, &ink.raised);
                }
                self.icon(if *locked { "Lock" } else { "LockOpen" }, &ink.text, 22.0, Self::centre(r));
            }
        }
    }
}

// ---- The view -------------------------------------------------------------

type Handler = Box<dyn Fn(Command, NSRect)>;

#[derive(Default)]
pub struct State {
    strip: RefCell<Strip>,
    items: RefCell<Vec<Item>>,
    hover: Cell<Option<usize>>,
    inset: Cell<f64>,
    ink: RefCell<Option<Ink>>,
    handler: OnceCell<Handler>,
    /// The slider follows the pointer while it is held.
    sliding: Cell<Option<usize>>,
    /// Clicks on the header row, which the title bar would take.
    monitor: OnceCell<Retained<AnyObject>>,
    /// The controls VoiceOver sees, made again when the chrome changes.
    access: RefCell<Option<Retained<NSArray<AnyObject>>>>,
    /// A tab pressed, and where: dragging it far enough pulls it out.
    pulling: Cell<Option<(usize, NSPoint)>>,
}

/// One chrome control for VoiceOver: pressing it runs its command.
pub struct Control {
    owner: objc2::rc::Weak<ChromeView>,
    command: Cell<Option<Command>>,
}

define_class!(
    #[unsafe(super(NSAccessibilityElement, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RezeChromeControl"]
    #[ivars = Control]
    struct ControlElement;

    impl ControlElement {
        #[unsafe(method(accessibilityPerformPress))]
        fn perform_press(&self) -> bool {
            self.act(|command| Some(command))
        }

        #[unsafe(method(accessibilityPerformIncrement))]
        fn perform_increment(&self) -> bool {
            self.step(10.0)
        }

        #[unsafe(method(accessibilityPerformDecrement))]
        fn perform_decrement(&self) -> bool {
            self.step(-10.0)
        }
    }
);

impl ControlElement {
    fn act(&self, pick: impl FnOnce(Command) -> Option<Command>) -> bool {
        let (Some(owner), Some(command)) = (self.ivars().owner.load(), self.ivars().command.get()) else { return false };
        let Some(command) = pick(command) else { return false };
        let at = self.accessibilityFrameInParentSpace();
        owner.run(command, at);
        true
    }

    /// The zoom slider moves 10 points a step.
    fn step(&self, by: f64) -> bool {
        let Some(owner) = self.ivars().owner.load() else { return false };
        let zoom = owner.ivars().strip.borrow().zoom;
        self.act(|command| matches!(command, Command::Zoom(_)).then(|| Command::Zoom((zoom + by).clamp(layout::ZOOM_MIN, layout::ZOOM_MAX))))
    }
}

define_class!(
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RezeChrome"]
    #[ivars = State]
    pub struct ChromeView;

    impl ChromeView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(mouseDownCanMoveWindow))]
        fn mouse_down_can_move_window(&self) -> bool {
            false
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            self.paint();
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            self.press(event);
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            self.slide(event);
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, _event: &NSEvent) {
            self.ivars().sliding.set(None);
            self.ivars().pulling.set(None);
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, event: &NSEvent) {
            let point = self.convertPoint_fromView(event.locationInWindow(), None);
            let hover = layout::hit(&self.ivars().items.borrow(), point.x, point.y);
            if self.ivars().hover.replace(hover) != hover {
                self.setNeedsDisplay(true);
            }
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) {
            if self.ivars().hover.replace(None).is_some() {
                self.setNeedsDisplay(true);
            }
        }

        #[unsafe(method(updateTrackingAreas))]
        fn update_tracking_areas(&self) {
            for area in self.trackingAreas().iter() {
                self.removeTrackingArea(&area);
            }
            let options = NSTrackingAreaOptions::MouseMoved
                | NSTrackingAreaOptions::MouseEnteredAndExited
                | NSTrackingAreaOptions::ActiveInKeyWindow
                | NSTrackingAreaOptions::InVisibleRect;
            let owner: &AnyObject = self;
            let area = unsafe {
                NSTrackingArea::initWithRect_options_owner_userInfo(NSTrackingArea::alloc(), self.bounds(), options, Some(owner), None)
            };
            self.addTrackingArea(&area);
            let _: () = unsafe { msg_send![super(self), updateTrackingAreas] };
        }

        #[unsafe(method(isAccessibilityElement))]
        fn is_accessibility_element(&self) -> bool {
            false
        }

        #[unsafe(method_id(accessibilityChildren))]
        fn accessibility_children(&self) -> Option<Retained<NSArray<AnyObject>>> {
            let cached = self.ivars().access.borrow().clone();
            Some(cached.unwrap_or_else(|| {
                let controls = self.controls();
                self.ivars().access.replace(Some(controls.clone()));
                controls
            }))
        }

        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, size: NSSize) {
            let _: () = unsafe { msg_send![super(self), setFrameSize: size] };
            self.relayout();
        }
    }
);

impl ChromeView {
    pub fn new(mtm: MainThreadMarker, frame: NSRect, handler: impl Fn(Command, NSRect) + 'static) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(State::default());
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };
        this.ivars().inset.set(84.0);
        let _ = this.ivars().handler.set(Box::new(handler));
        this.relayout();
        // The header row lies under the (transparent) title bar, which
        // takes its clicks for itself: a click on one of its controls is
        // answered here first; elsewhere the title bar still moves the window.
        let target = this.clone();
        let block = block2::RcBlock::new(move |event: std::ptr::NonNull<NSEvent>| -> *mut NSEvent {
            // SAFETY: AppKit hands the monitor a live event.
            let shown = unsafe { event.as_ref() };
            if target.header_click(shown) {
                std::ptr::null_mut()
            } else {
                event.as_ptr()
            }
        });
        let monitor = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(objc2_app_kit::NSEventMask::LeftMouseDown, &block) };
        if let Some(monitor) = monitor {
            let _ = this.ivars().monitor.set(monitor);
        }
        this
    }

    fn header_click(&self, event: &NSEvent) -> bool {
        let Some(window) = self.window() else { return false };
        if event.windowNumber() != window.windowNumber() {
            return false;
        }
        let point = self.convertPoint_fromView(event.locationInWindow(), None);
        if point.y < 0.0 || point.y >= layout::HEADER || point.x < 0.0 || point.x > self.bounds().size.width {
            return false;
        }
        if layout::hit(&self.ivars().items.borrow(), point.x, point.y).is_none() {
            return false;
        }
        self.press(event);
        true
    }

    pub fn set_strip(&self, strip: Strip) {
        if *self.ivars().strip.borrow() == strip {
            return;
        }
        self.ivars().strip.replace(strip);
        self.relayout();
    }

    pub fn set_ink(&self, ink: Ink) {
        self.ivars().ink.replace(Some(ink));
        self.setNeedsDisplay(true);
    }

    /// Room on the left of the header for the window's traffic lights
    /// (none in full screen).
    pub fn set_inset(&self, inset: f64) {
        self.ivars().inset.set(inset);
        self.relayout();
    }

    fn relayout(&self) {
        let width = self.bounds().size.width;
        let items = layout::layout(width, self.ivars().inset.get(), &self.ivars().strip.borrow(), &measure);
        let changed = *self.ivars().items.borrow() != items;
        self.ivars().items.replace(items);
        if changed {
            self.ivars().access.replace(None);
            unsafe { objc2_app_kit::NSAccessibilityPostNotification(self, objc2_app_kit::NSAccessibilityLayoutChangedNotification) };
        }
        self.setNeedsDisplay(true);
    }

    fn paint(&self) {
        let ink = self.ivars().ink.borrow();
        let Some(ink) = ink.as_ref() else { return };
        let width = self.bounds().size.width;
        let band = |y: f64, height: f64, color: &NSColor| {
            color.setFill();
            NSBezierPath::fillRect(NSRect::new(NSPoint::new(0.0, y), NSSize::new(width, height)));
        };
        band(0.0, layout::HEADER, &ink.frame);
        band(layout::HEADER, layout::TABS, &ink.paper);
        band(layout::HEADER + layout::TABS, layout::MODES, &ink.frame);
        band(layout::HEIGHT - 1.0, 1.0, &ink.line.colorWithAlphaComponent(0.4));
        let scale = self.window().map_or(2.0, |window| window.backingScaleFactor());
        let painter = Painter { ink, scale };
        let hover = self.ivars().hover.get();
        for (index, item) in self.ivars().items.borrow().iter().enumerate() {
            painter.item(item, hover == Some(index));
        }
    }

    fn press(&self, event: &NSEvent) {
        let point = self.convertPoint_fromView(event.locationInWindow(), None);
        let items = self.ivars().items.borrow().clone();
        let Some(index) = layout::hit(&items, point.x, point.y) else {
            // The header's bare surface moves the window, as a title bar.
            if point.y < layout::HEADER {
                if let Some(window) = self.window() {
                    if event.clickCount() == 2 {
                        window.performZoom(None);
                    } else {
                        window.performWindowDragWithEvent(event);
                    }
                }
            }
            return;
        };
        let item = &items[index];
        if matches!(item.part, Part::Slider { .. }) {
            self.ivars().sliding.set(Some(index));
        }
        if let Some(command) = layout::command_at(item, point.x) {
            if let Command::Tab(tab) = command {
                self.ivars().pulling.set(Some((tab, point)));
            }
            self.run(command, rect(item.rect));
        }
    }

    fn slide(&self, event: &NSEvent) {
        if let Some((tab, from)) = self.ivars().pulling.get() {
            let point = self.convertPoint_fromView(event.locationInWindow(), None);
            if (point.x - from.x).hypot(point.y - from.y) >= 6.0 {
                self.ivars().pulling.set(None);
                let pill = self.ivars().items.borrow().iter().find(|item| item.command == Some(Command::Tab(tab))).map(|item| rect(item.rect));
                if let Some(pill) = pill {
                    self.run(Command::DragTab(tab), pill);
                }
            }
            return;
        }
        let Some(index) = self.ivars().sliding.get() else { return };
        let point = self.convertPoint_fromView(event.locationInWindow(), None);
        let item = self.ivars().items.borrow().get(index).cloned();
        if let Some(item) = item {
            if let Some(command) = layout::command_at(&item, point.x) {
                self.run(command, rect(item.rect));
            }
        }
    }

    fn run(&self, command: Command, at: NSRect) {
        if let Some(handler) = self.ivars().handler.get() {
            handler(command, at);
        }
    }

    /// The drawn controls as accessibility elements, so VoiceOver reads
    /// and presses them as GTK's real buttons.
    fn controls(&self) -> Retained<NSArray<AnyObject>> {
        use objc2_app_kit::{NSAccessibilityButtonRole, NSAccessibilityCheckBoxRole, NSAccessibilityRadioButtonRole, NSAccessibilitySliderRole, NSAccessibilityStaticTextRole};
        let mtm = self.mtm();
        let items = self.ivars().items.borrow().clone();
        let mut elements: Vec<Retained<AnyObject>> = Vec::new();
        for access in layout::accessible(&items) {
            let element = ControlElement::alloc(mtm).set_ivars(Control { owner: objc2::rc::Weak::from(self), command: Cell::new(access.command) });
            let element: Retained<ControlElement> = unsafe { msg_send![super(element), init] };
            let role = unsafe {
                match access.role {
                    layout::Role::Button => NSAccessibilityButtonRole,
                    layout::Role::Toggle => NSAccessibilityCheckBoxRole,
                    layout::Role::Choice => NSAccessibilityRadioButtonRole,
                    layout::Role::Slider => NSAccessibilitySliderRole,
                    layout::Role::Text => NSAccessibilityStaticTextRole,
                }
            };
            element.setAccessibilityRole(Some(role));
            element.setAccessibilityLabel(Some(&NSString::from_str(&access.label)));
            element.setAccessibilityEnabled(access.enabled);
            element.setAccessibilitySelected(access.selected);
            let value: Option<Retained<NSObject>> = match access.role {
                layout::Role::Toggle | layout::Role::Choice => Some(Retained::into_super(Retained::into_super(NSNumber::new_bool(access.selected)))),
                _ => access.value.as_deref().map(|value| Retained::into_super(NSString::from_str(value))),
            };
            unsafe {
                element.setAccessibilityValue(value.as_deref().map(|value| value as &AnyObject));
                element.setAccessibilityParent(Some(self));
            }
            element.setAccessibilityFrameInParentSpace(rect(access.rect));
            elements.push(Retained::into_super(Retained::into_super(Retained::into_super(element))));
        }
        NSArray::from_retained_slice(&elements)
    }

    /// Where a tab dropped at `point` (window coordinates) would go, when
    /// the point is on the tab strip.
    pub fn drop_index(&self, point: NSPoint) -> Option<usize> {
        let point = self.convertPoint_fromView(point, None);
        (layout::on_strip(point.y) && point.x >= 0.0 && point.x <= self.bounds().size.width).then(|| layout::drop_index(&self.ivars().items.borrow(), point.x))
    }

    /// For the probe: where a control is, in window coordinates.
    pub fn locate(&self, command: Command) -> Option<NSPoint> {
        let items = self.ivars().items.borrow();
        let item = items.iter().find(|item| item.command == Some(command))?;
        let centre = NSPoint::new(item.rect.x + item.rect.width / 2.0, item.rect.y + item.rect.height / 2.0);
        Some(self.convertPoint_toView(centre, None))
    }
}
