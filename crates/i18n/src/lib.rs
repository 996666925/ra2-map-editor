//! Editor localization with rust-i18n. All lookups use an explicit locale so
//! separate windows and concurrent jobs remain independent.
use serde::{Deserialize, Serialize};
use std::{borrow::Cow, cell::Cell, fmt};

rust_i18n::i18n!("locales", fallback = "zh-CN");

mod localized_string;
pub use localized_string::LocalizedString;

#[doc(hidden)]
#[allow(non_camel_case_types)]
pub mod catalog {
    include!(concat!(env!("OUT_DIR"), "/ids.rs"));
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    #[serde(rename = "en")]
    English,
    #[default]
    #[serde(rename = "zh-CN", other)]
    Chinese,
}

pub struct LanguageInfo {
    pub language: Language,
    pub native_name: &'static str,
    pub code: &'static str,
}

pub const LANGUAGES: [LanguageInfo; 2] = [
    LanguageInfo {
        language: Language::Chinese,
        native_name: "简体中文",
        code: "zh-CN",
    },
    LanguageInfo {
        language: Language::English,
        native_name: "English",
        code: "en",
    },
];

impl Language {
    const fn index(self) -> usize {
        match self {
            Self::Chinese => 0,
            Self::English => 1,
        }
    }

    pub const fn code(self) -> &'static str {
        LANGUAGES[self.index()].code
    }
}

thread_local! {
    static CURRENT: Cell<Language> = const { Cell::new(Language::Chinese) };
}

/// The guard cannot move across threads. Nested scopes restore their caller's
/// language even when an edit, import or preview job unwinds.
#[must_use = "keep the guard alive for the duration of the localized work"]
pub struct LanguageScope(Language, std::marker::PhantomData<*mut ()>);

impl Drop for LanguageScope {
    fn drop(&mut self) {
        CURRENT.set(self.0);
    }
}

pub fn enter(language: Language) -> LanguageScope {
    LanguageScope(CURRENT.replace(language), std::marker::PhantomData)
}

pub fn selected_language() -> Language {
    CURRENT.get()
}

#[doc(hidden)]
pub fn lookup(id: &'static str) -> &'static str {
    // No runtime backend or mutable translations. Embedded strings are borrowed.
    let translated: Cow<'static, str> = rust_i18n::t!(id, locale = selected_language().code());
    match translated {
        Cow::Borrowed(value) => value,
        Cow::Owned(_) => unreachable!("rust-i18n bundled translations are static"),
    }
}

fn label_id(source: &str) -> Option<&'static str> {
    catalog::LABELS
        .binary_search_by_key(&source, |&(label, _)| label)
        .ok()
        .map(|i| catalog::LABELS[i].1)
}

pub fn has_source(source: &str) -> bool {
    label_id(source).is_some()
}

/// Compatibility boundary for static schema, tool and history labels only.
/// Never pass identifiers, filenames or user-authored text through this API.
pub fn text(source: &str) -> &str {
    if selected_language() == Language::Chinese {
        return source;
    }
    match label_id(source) {
        Some(id) => lookup(id),
        None => source,
    }
}

#[doc(hidden)]
pub fn interpolate(id: &'static str, names: &[&str], values: &[String]) -> String {
    rust_i18n::replace_patterns(lookup(id), names, values)
}

/// A message rendered in the active language when displayed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    Template(&'static str, &'static [&'static str], Box<[String]>),
    Verbatim(String),
    Localized(LocalizedString),
}

// Strings from external tools or libraries are diagnostics, never catalog keys.
impl From<String> for Message {
    fn from(value: String) -> Self {
        Self::Verbatim(value)
    }
}

impl From<&str> for Message {
    fn from(value: &str) -> Self {
        Self::Verbatim(value.to_owned())
    }
}

fn string_storage(values: &[String]) -> usize {
    values
        .iter()
        .fold(std::mem::size_of_val(values), |size, value| {
            size.saturating_add(value.capacity())
        })
}

impl Message {
    /// Heap storage retained by this message, excluding the inline enum.
    pub fn heap_bytes(&self) -> usize {
        match self {
            Self::Template(_, _, values) => string_storage(values),
            Self::Verbatim(value) => value.capacity(),
            Self::Localized(value) => value.heap_bytes(),
        }
    }
}

impl fmt::Display for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Template(id, _, values) if values.is_empty() => f.write_str(lookup(id)),
            Self::Template(id, names, values) => f.write_str(&interpolate(id, names, values)),
            Self::Verbatim(value) => f.write_str(value),
            Self::Localized(value) => f.write_str(value.as_str()),
        }
    }
}

/// Stable ID for a message. The compiler checks argument names and completeness.
#[macro_export]
macro_rules! key {
    ($domain:ident.$id:ident $(, $name:ident)* $(,)?) => {{
        let _ = $crate::catalog::$domain::$id { $($name: ()),* };
        $crate::catalog::$domain::$id::ID
    }};
}

/// Unambiguous static Chinese representation for existing schema and history data.
#[macro_export]
macro_rules! source {
    ($domain:ident.$id:ident $(,)?) => {
        $crate::catalog::$domain::$id::SOURCE
    };
}

/// Translate a message for the active window or worker.
///
/// ~~~compile_fail
/// ra2_map_i18n::tr!(common.waypoint_number, wrong = 12);
/// ~~~
///
/// ~~~compile_fail
/// ra2_map_i18n::tr!(common.waypoint_number);
/// ~~~
///
/// ~~~compile_fail
/// ra2_map_i18n::tr!(common.waypoint_number, start = 1, start = 2);
/// ~~~
///
/// ~~~compile_fail
/// ra2_map_i18n::tr!(common.unknown_message_id);
/// ~~~
#[macro_export]
macro_rules! tr {
    ($domain:ident.$id:ident $(,)?) => { $crate::lookup($crate::key!($domain.$id)) };
    ($domain:ident.$id:ident, $($name:ident = $value:expr),+ $(,)?) => {{
        let values = [$(($value).to_string()),+];
        $crate::interpolate(
            $crate::key!($domain.$id, $($name),+),
            &[$(stringify!($name)),+],
            &values,
        )
    }};
}

#[macro_export]
macro_rules! deferred {
    ($domain:ident.$id:ident $(, $name:ident = $value:expr)* $(,)?) => {
        $crate::Message::Template(
            $crate::key!($domain.$id $(, $name)*),
            &[$(stringify!($name)),*],
            Box::new([$(($value).to_string()),*]),
        )
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_locale_and_verbatim_arguments() {
        let value = "地图 %{arg0} {start} 50%";
        let hint = deferred!(common.log_entry, arg0 = value);
        let diagnostic = Message::from(value.to_owned());
        let raw_label = Message::from("设置");
        assert_eq!(tr!(common.settings), "设置");
        let _language = enter(Language::English);
        assert_eq!(tr!(common.settings), "Settings");
        assert_eq!(diagnostic.to_string(), value);
        assert_eq!(raw_label.to_string(), "设置");
        assert_eq!(hint.to_string(), format!("Log: {value}"));
        assert_eq!(text(source!(common.settings)), "Settings");
        assert_eq!(text("common.settings"), "common.settings");
        assert_eq!(source!(common.settings), "设置");
    }

    #[test]
    fn same_source_can_have_distinct_translations_without_ambiguous_reverse_lookup() {
        let _chinese = enter(Language::Chinese);
        let close = tr!(common.close);
        assert_eq!(close, tr!(common.off));
        let _english = enter(Language::English);
        assert_eq!(tr!(common.close), "Close");
        assert_eq!(tr!(common.off), "Disabled");
        assert!(!has_source(close));
        assert_eq!(text(close), close);
    }

    #[test]
    fn registered_languages_match_the_bundled_catalogs() {
        let locales = rust_i18n::available_locales!();
        assert_eq!(locales.len(), LANGUAGES.len());
        for info in &LANGUAGES {
            assert!(locales.iter().any(|code| code == info.code));
            assert_eq!(info.language.code(), info.code);
        }
    }

    #[test]
    fn bundled_messages_match_every_domain_and_are_borrowed() {
        // A missing domain can silently fall back to Chinese. Exercise the
        // actual runtime backend, independently of build-time ID generation.
        for entry in std::fs::read_dir("locales").unwrap() {
            let path = entry.unwrap().path();
            if !path.is_dir() {
                continue;
            }
            let domain = path.file_name().unwrap().to_str().unwrap();
            for info in &LANGUAGES {
                let bytes = std::fs::read(path.join(format!("{}.json", info.code))).unwrap();
                let catalog: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
                for (key, expected) in catalog[domain].as_object().unwrap() {
                    let id = format!("{domain}.{key}");
                    let actual = rust_i18n::t!(id.as_str(), locale = info.code);
                    assert!(matches!(actual, Cow::Borrowed(_)), "{id} {}", info.code);
                    assert_eq!(actual, expected.as_str().unwrap(), "{id} {}", info.code);
                }
            }
        }
    }
}
