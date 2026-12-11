//! Reading choices, as GTK's Settings › Reading: the reading font (Manrope
//! unless another family is chosen), the reading width (the page's share
//! of the pane, 50–150 %) and the centre lock. Saved with the appearance
//! (`readingFont`, `readingWidth`, `centerLock`).

use serde_json::Value;

pub const DEFAULT_WIDTH: f64 = 90.0;
pub const WIDTH_RANGE: (f64, f64) = (50.0, 150.0);

/// The chosen reading family; `None` is Manrope.
pub fn family(value: &Value) -> Option<String> {
    value["readingFont"].as_str().map(str::trim).filter(|name| !name.is_empty() && name.len() <= 200).map(str::to_owned)
}

/// The reading width in percent of the pane.
pub fn width(value: &Value) -> f64 {
    value["readingWidth"].as_f64().filter(|w| (WIDTH_RANGE.0..=WIDTH_RANGE.1).contains(w)).unwrap_or(DEFAULT_WIDTH)
}

/// Whether the zoomed page stays centred (on unless turned off).
pub fn center_lock(value: &Value) -> bool {
    value["centerLock"].as_bool().unwrap_or(true)
}

thread_local! {
    static FAMILY: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Take the saved choices for the reading text drawn from now on.
pub fn apply(value: &Value) {
    FAMILY.with(|slot| *slot.borrow_mut() = family(value));
}

/// The reading face at `size` and `weight` (400 regular, 700 bold): the
/// chosen family, else (or when it is missing) Manrope.
#[cfg(target_os = "macos")]
pub fn face(size: f64, weight: f64) -> objc2::rc::Retained<objc2_app_kit::NSFont> {
    let chosen = FAMILY.with(|slot| slot.borrow().clone());
    if let Some(name) = chosen {
        let mtm = objc2::MainThreadMarker::new().expect("main thread");
        let manager = objc2_app_kit::NSFontManager::sharedFontManager(mtm);
        // NSFontManager's weights: 5 regular, 9 bold, 10 heavier.
        let step = if weight >= 800.0 { 10 } else if weight >= 600.0 { 9 } else { 5 };
        let traits = if weight >= 600.0 { objc2_app_kit::NSFontTraitMask::BoldFontMask } else { objc2_app_kit::NSFontTraitMask::empty() };
        if let Some(font) = manager.fontWithFamily_traits_weight_size(&objc2_foundation::NSString::from_str(&name), traits, step, size) {
            return font;
        }
    }
    crate::chrome::manrope(size, weight)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn choices_fall_back_to_gtk_defaults() {
        assert_eq!(family(&json!({})), None);
        assert_eq!(family(&json!({"readingFont": "  Georgia "})), Some("Georgia".into()));
        assert_eq!(family(&json!({"readingFont": ""})), None);
        assert_eq!(width(&json!({})), 90.0);
        assert_eq!(width(&json!({"readingWidth": 120})), 120.0);
        assert_eq!(width(&json!({"readingWidth": 400})), 90.0);
        assert!(center_lock(&json!({})));
        assert!(!center_lock(&json!({"centerLock": false})));
    }
}
