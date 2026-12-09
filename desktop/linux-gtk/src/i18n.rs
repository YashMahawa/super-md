//! Interface translation. Strings are looked up by their English source
//! text in a per-language JSON catalog compiled into the binary, so a
//! missing entry simply shows English. The language is chosen once at
//! startup (Settings › Language, else the desktop's language) and RTL
//! languages flip the default widget direction.
//!
//! Mark text with `tr("…")`, text with `{name}` placeholders with
//! `trf!("…", name = value)`, and text kept in tables for later display
//! with `n_("…")` (translated where it is shown).
use gtk::glib;
use std::collections::HashMap;
use std::sync::OnceLock;

/// One interface language: its tag, its own name, and its catalog.
pub(crate) struct Language {
    pub code: &'static str,
    pub native: &'static str,
    pub rtl: bool,
    catalog: &'static str,
}

macro_rules! language {
    ($code:literal, $native:literal, $rtl:literal, $file:literal) => {
        Language { code: $code, native: $native, rtl: $rtl, catalog: include_str!(concat!("i18n/", $file, ".json")) }
    };
}

/// Every language the interface ships in, English first.
pub(crate) const LANGUAGES: &[Language] = &[
    Language { code: "en", native: "English", rtl: false, catalog: "{}" },
    language!("ar", "العربية", true, "ar"),
    language!("bn", "বাংলা", false, "bn"),
    language!("de", "Deutsch", false, "de"),
    language!("es", "Español", false, "es"),
    language!("fr", "Français", false, "fr"),
    language!("hi", "हिन्दी", false, "hi"),
    language!("id", "Bahasa Indonesia", false, "id"),
    language!("it", "Italiano", false, "it"),
    language!("ja", "日本語", false, "ja"),
    language!("ko", "한국어", false, "ko"),
    language!("nl", "Nederlands", false, "nl"),
    language!("pl", "Polski", false, "pl"),
    language!("pt-BR", "Português (Brasil)", false, "pt-BR"),
    language!("ru", "Русский", false, "ru"),
    language!("tr", "Türkçe", false, "tr"),
    language!("uk", "Українська", false, "uk"),
    language!("vi", "Tiếng Việt", false, "vi"),
    language!("zh-CN", "简体中文", false, "zh-CN"),
    language!("zh-TW", "繁體中文", false, "zh-TW"),
];

struct Active {
    language: &'static Language,
    strings: HashMap<String, String>,
}

static ACTIVE: OnceLock<Active> = OnceLock::new();

/// The saved choice: "system" or a language code.
pub(crate) fn saved_choice() -> String {
    let file = glib::KeyFile::new();
    let _ = file.load_from_file(crate::fonts::settings_path(), glib::KeyFileFlags::NONE);
    file.string("Interface", "Language")
        .ok()
        .map(|value| value.to_string())
        .filter(|value| value == "system" || find(value).is_some())
        .unwrap_or_else(|| "system".to_owned())
}

pub(crate) fn save_choice(choice: &str) {
    crate::fonts::update_settings(|file| file.set_string("Interface", "Language", choice));
}

fn find(code: &str) -> Option<&'static Language> {
    LANGUAGES.iter().find(|language| language.code.eq_ignore_ascii_case(code))
}

/// The best interface language for locale names such as `pt_BR.UTF-8`,
/// `zh_TW`, `de` (glib's `LANGUAGE`/`LC_ALL`/`LC_MESSAGES`/`LANG` order).
pub(crate) fn match_locales<S: AsRef<str>>(names: &[S]) -> &'static Language {
    for name in names {
        let name = name.as_ref();
        let base = name.split(['.', '@']).next().unwrap_or("").replace('_', "-");
        if base.is_empty() || base == "C" || base == "POSIX" {
            continue;
        }
        let lower = base.to_ascii_lowercase();
        let primary = lower.split('-').next().unwrap_or("");
        let code = match primary {
            "zh" if ["zh-tw", "zh-hk", "zh-mo", "zh-hant"].iter().any(|tag| lower.starts_with(tag)) => "zh-TW",
            "zh" => "zh-CN",
            "pt" => "pt-BR",
            other => other,
        };
        if let Some(language) = find(code) {
            return language;
        }
    }
    &LANGUAGES[0]
}

fn system_language() -> &'static Language {
    let names: Vec<String> = glib::language_names().iter().map(|name| name.to_string()).collect();
    match_locales(&names)
}

/// Load the chosen language. Call once at startup, before building any UI.
pub(crate) fn init() {
    let choice = std::env::var("SUPERMD_UI_LANGUAGE").ok().filter(|value| find(value).is_some()).unwrap_or_else(saved_choice);
    let language = find(&choice).unwrap_or_else(system_language);
    let strings = serde_json::from_str::<HashMap<String, String>>(language.catalog).unwrap_or_default();
    let _ = ACTIVE.set(Active { language, strings });
    if language.rtl {
        gtk::Widget::set_default_direction(gtk::TextDirection::Rtl);
    }
}

/// The interface language in use.
pub(crate) fn current() -> &'static Language {
    ACTIVE.get().map_or(&LANGUAGES[0], |active| active.language)
}

/// The language a saved choice resolves to now ("system" follows the desktop).
pub(crate) fn resolve(choice: &str) -> &'static Language {
    find(choice).unwrap_or_else(system_language)
}

/// Translate interface text; English when no translation exists.
pub(crate) fn tr(source: &str) -> &str {
    ACTIVE
        .get()
        .and_then(|active| active.strings.get(source))
        .map(String::as_str)
        .filter(|text| !text.is_empty())
        .unwrap_or(source)
}

/// Mark text for translation where it is stored; `tr` it where shown.
pub(crate) const fn n_(source: &'static str) -> &'static str {
    source
}

/// Fill `{name}` placeholders.
pub(crate) fn format(template: &str, args: &[(&str, &dyn std::fmt::Display)]) -> String {
    let mut out = template.to_owned();
    for (name, value) in args {
        out = out.replace(&format!("{{{name}}}"), &value.to_string());
    }
    out
}

/// Translate text with `{name}` placeholders, then fill them:
/// `trf!("Exported {name}", name = file)`.
macro_rules! trf {
    ($source:literal $(, $name:ident = $value:expr)* $(,)?) => {
        $crate::i18n::format($crate::i18n::tr($source), &[$((stringify!($name), &$value as &dyn std::fmt::Display)),*])
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn unescape(text: &str) -> String {
        let mut out = String::new();
        let mut chars = text.chars();
        while let Some(c) = chars.next() {
            if c != '\\' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('u') => {
                    let code: String = chars.by_ref().skip(1).take_while(|c| *c != '}').collect();
                    out.extend(u32::from_str_radix(&code, 16).ok().and_then(char::from_u32));
                }
                Some(other) => out.push(other),
                None => {}
            }
        }
        out
    }

    /// Every string the source marks with `tr`, `trf!` or `n_`.
    fn source_strings() -> BTreeSet<String> {
        let pattern = regex::Regex::new(r#"\b(?:tr|trf!|n_)\(\s*"((?:[^"\\]|\\.)*)""#).unwrap();
        let mut strings = BTreeSet::new();
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|ext| ext == "rs") && !path.ends_with("i18n.rs") {
                let text = std::fs::read_to_string(&path).unwrap();
                for found in pattern.captures_iter(&text) {
                    strings.insert(unescape(&found[1]));
                }
            }
        }
        strings
    }

    /// The Windows app reads these same catalogs, and many of its strings
    /// reach `tr` through tables and helpers rather than as `tr("…")`
    /// literals. A key is still in use when its Windows sources hold it as
    /// a string literal. Read only; the missing-key check stays GTK's.
    fn windows_sources() -> String {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../windows-native/src");
        let mut text = String::new();
        let Ok(entries) = std::fs::read_dir(dir) else {
            return text;
        };
        for entry in entries {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|ext| ext == "rs") {
                text.push_str(&std::fs::read_to_string(&path).unwrap());
            }
        }
        text
    }

    fn literal(key: &str) -> String {
        format!("\"{}\"", key.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n"))
    }

    fn placeholders(text: &str) -> BTreeSet<String> {
        regex::Regex::new(r"\{[a-z_]+\}").unwrap().find_iter(text).map(|found| found.as_str().to_owned()).collect()
    }

    #[test]
    fn catalogs_match_the_source() {
        let source = source_strings();
        assert!(source.len() > 300, "only {} marked strings found", source.len());
        let windows = windows_sources();
        let mut problems = Vec::new();
        for language in &LANGUAGES[1..] {
            let catalog: HashMap<String, String> = serde_json::from_str(language.catalog)
                .unwrap_or_else(|error| panic!("{}: invalid JSON: {error}", language.code));
            for (key, value) in &catalog {
                if !source.contains(key) && !windows.contains(&literal(key)) {
                    problems.push(format!("{}: stale key {key:?}", language.code));
                }
                if placeholders(key) != placeholders(value) {
                    problems.push(format!("{}: placeholders differ in {key:?} → {value:?}", language.code));
                }
                if value.trim().is_empty() {
                    problems.push(format!("{}: empty translation for {key:?}", language.code));
                }
            }
            for key in &source {
                if !catalog.contains_key(key) {
                    problems.push(format!("{}: missing {key:?}", language.code));
                }
            }
        }
        assert!(problems.is_empty(), "{} catalog problems:\n{}", problems.len(), problems.join("\n"));
    }

    #[test]
    fn locale_names_pick_a_language() {
        assert_eq!(match_locales(&["pt_BR.UTF-8", "pt_BR", "pt", "C"]).code, "pt-BR");
        assert_eq!(match_locales(&["zh_TW.UTF-8"]).code, "zh-TW");
        assert_eq!(match_locales(&["zh_CN"]).code, "zh-CN");
        assert_eq!(match_locales(&["ar_EG.UTF-8"]).code, "ar");
        assert_eq!(match_locales(&["C"]).code, "en");
        assert_eq!(match_locales(&["xx_YY", "de_DE@euro"]).code, "de");
        assert!(match_locales(&["ar"]).rtl);
    }

    #[test]
    fn placeholders_are_filled() {
        assert_eq!(format("Exported {name} ({count})", &[("name", &"a.md"), ("count", &3)]), "Exported a.md (3)");
    }
}
