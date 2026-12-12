//! Controls a view draws itself (the sidebar's pills and buttons, the
//! search card's toggles) as VoiceOver's buttons, toggles and radio
//! buttons: named, with their state and frame, pressed as a click.

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool};
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSAccessibility, NSAccessibilityElement};
use objc2_foundation::{NSArray, NSNumber, NSObject, NSRect, NSString};

pub struct Ivars {
    press: Box<dyn Fn() -> bool>,
}

define_class!(
    #[unsafe(super(NSAccessibilityElement, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RezeDrawnControl"]
    #[ivars = Ivars]
    struct Drawn;

    impl Drawn {
        #[unsafe(method(accessibilityPerformPress))]
        fn perform_press(&self) -> Bool {
            Bool::new((self.ivars().press)())
        }
    }
);

#[derive(Clone, Copy)]
pub enum Role {
    Button,
    /// On or off (a checkbox).
    Toggle(bool),
    /// One of a group (a radio button), chosen or not.
    Choice(bool),
}

/// One drawn control of `parent` at `frame` (in the parent's coordinates).
pub fn element(mtm: MainThreadMarker, parent: &AnyObject, role: Role, label: &str, frame: NSRect, press: impl Fn() -> bool + 'static) -> Retained<AnyObject> {
    let element = Drawn::alloc(mtm).set_ivars(Ivars { press: Box::new(press) });
    let element: Retained<Drawn> = unsafe { msg_send![super(element), init] };
    let ax_role = unsafe {
        match role {
            Role::Button => objc2_app_kit::NSAccessibilityButtonRole,
            Role::Toggle(_) => objc2_app_kit::NSAccessibilityCheckBoxRole,
            Role::Choice(_) => objc2_app_kit::NSAccessibilityRadioButtonRole,
        }
    };
    element.setAccessibilityRole(Some(ax_role));
    element.setAccessibilityLabel(Some(&NSString::from_str(label)));
    if let Role::Toggle(on) | Role::Choice(on) = role {
        let value = NSNumber::new_bool(on);
        unsafe { element.setAccessibilityValue(Some(&*value as &AnyObject)) };
        element.setAccessibilitySelected(on);
    }
    unsafe { element.setAccessibilityParent(Some(parent)) };
    element.setAccessibilityFrameInParentSpace(frame);
    Retained::into_super(Retained::into_super(Retained::into_super(element)))
}

thread_local! {
    /// Each view's drawn elements and what they were made for: VoiceOver
    /// keeps talking to the same objects (fresh ones each time it asks
    /// would be gone before it reads them).
    static KEPT: std::cell::RefCell<std::collections::HashMap<usize, (String, Vec<Retained<AnyObject>>)>> = Default::default();
}

/// `view`'s drawn elements for state `key`, made by `make` when the state
/// changed since last asked.
pub fn kept(view: &AnyObject, key: String, make: impl FnOnce() -> Vec<Retained<AnyObject>>) -> Vec<Retained<AnyObject>> {
    let id = view as *const AnyObject as usize;
    if let Some(found) = KEPT.with(|kept| kept.borrow().get(&id).filter(|(made_for, _)| *made_for == key).map(|(_, elements)| elements.clone())) {
        return found;
    }
    let made = make();
    KEPT.with(|kept| kept.borrow_mut().insert(id, (key, made.clone())));
    made
}

/// A view's own accessibility children (its real subviews) and `drawn`.
pub fn with_children(base: Option<Retained<NSArray<AnyObject>>>, drawn: Vec<Retained<AnyObject>>) -> Retained<NSArray<AnyObject>> {
    let mut all: Vec<Retained<AnyObject>> = base.iter().flat_map(|list| list.iter()).collect();
    all.extend(drawn);
    NSArray::from_retained_slice(&all)
}
