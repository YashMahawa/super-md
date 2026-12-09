//! Interface language: Settings › Accessibility › Language, with GTK's
//! catalogs (English source text to translation). Applies on restart.
use std::collections::HashMap;
use std::sync::OnceLock;

/// Code, native name and catalog, in GTK's order; English is the source.
pub const LANGUAGES: &[(&str, &str, &str)] = &[
    ("en", "English", "{}"),
    ("ar", "العربية", include_str!("../../linux-gtk/src/i18n/ar.json")),
    ("bn", "বাংলা", include_str!("../../linux-gtk/src/i18n/bn.json")),
    ("de", "Deutsch", include_str!("../../linux-gtk/src/i18n/de.json")),
    ("es", "Español", include_str!("../../linux-gtk/src/i18n/es.json")),
    ("fr", "Français", include_str!("../../linux-gtk/src/i18n/fr.json")),
    ("hi", "हिन्दी", include_str!("../../linux-gtk/src/i18n/hi.json")),
    ("id", "Bahasa Indonesia", include_str!("../../linux-gtk/src/i18n/id.json")),
    ("it", "Italiano", include_str!("../../linux-gtk/src/i18n/it.json")),
    ("ja", "日本語", include_str!("../../linux-gtk/src/i18n/ja.json")),
    ("ko", "한국어", include_str!("../../linux-gtk/src/i18n/ko.json")),
    ("nl", "Nederlands", include_str!("../../linux-gtk/src/i18n/nl.json")),
    ("pl", "Polski", include_str!("../../linux-gtk/src/i18n/pl.json")),
    ("pt-BR", "Português (Brasil)", include_str!("../../linux-gtk/src/i18n/pt-BR.json")),
    ("ru", "Русский", include_str!("../../linux-gtk/src/i18n/ru.json")),
    ("tr", "Türkçe", include_str!("../../linux-gtk/src/i18n/tr.json")),
    ("uk", "Українська", include_str!("../../linux-gtk/src/i18n/uk.json")),
    ("vi", "Tiếng Việt", include_str!("../../linux-gtk/src/i18n/vi.json")),
    ("zh-CN", "简体中文", include_str!("../../linux-gtk/src/i18n/zh-CN.json")),
    ("zh-TW", "繁體中文", include_str!("../../linux-gtk/src/i18n/zh-TW.json")),
];

static ACTIVE: OnceLock<HashMap<String, String>> = OnceLock::new();

/// `choice`: 0 follows Windows, n is `LANGUAGES[n - 1]`.
pub fn init(choice: u8) {
    let code = match usize::from(choice).checked_sub(1).and_then(|index| LANGUAGES.get(index)) {
        Some((code, _, _)) => (*code).to_owned(),
        None => system_language(),
    };
    let catalog = LANGUAGES
        .iter()
        .find(|(known, _, _)| *known == code)
        .or_else(|| {
            let base = code.split('-').next().unwrap_or("");
            LANGUAGES.iter().find(|(known, _, _)| known.split('-').next() == Some(base))
        })
        .map_or("{}", |(_, _, catalog)| *catalog);
    let _ = ACTIVE.set(serde_json::from_str(catalog).unwrap_or_default());
}

#[cfg(windows)]
fn system_language() -> String {
    let mut name = [0u16; 85];
    let length = unsafe {
        windows_sys::Win32::Globalization::GetUserDefaultLocaleName(name.as_mut_ptr(), name.len() as i32)
    };
    let locale = String::from_utf16_lossy(&name[..(length.max(1) - 1) as usize]);
    // "zh-TW", "zh-HK" keep their script; others use the language alone.
    match locale.as_str() {
        tag if tag.starts_with("zh-TW") || tag.starts_with("zh-HK") || tag.starts_with("zh-Hant") => "zh-TW".into(),
        tag if tag.starts_with("zh") => "zh-CN".into(),
        tag if tag.starts_with("pt") => "pt-BR".into(),
        tag => tag.split('-').next().unwrap_or("en").to_owned(),
    }
}

#[cfg(not(windows))]
fn system_language() -> String {
    "en".into()
}

/// The translation of `source`, or `source` itself.
pub fn tr(source: &str) -> &str {
    ACTIVE
        .get()
        .and_then(|strings| strings.get(source))
        .map(String::as_str)
        .filter(|text| !text.is_empty())
        .unwrap_or(source)
}
