use super::{LANGUAGES, enter, selected_language};
use serde::{Serialize, Serializer};
use std::{fmt, ops::Deref};

/// Display text retained after its source data (such as a decoder) is released.
/// File names and other verbatim values need only one copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalizedString(Content);

#[derive(Clone, Debug, PartialEq, Eq)]
enum Content {
    Verbatim(String),
    Translated(Box<[String]>),
}

impl LocalizedString {
    /// Render once per registered language while the inputs are still available.
    /// Keep resource loading and other expensive work outside this closure.
    pub fn new(render: impl Fn() -> String) -> Self {
        let translations = LANGUAGES
            .iter()
            .map(|info| {
                let _scope = enter(info.language);
                render()
            })
            .collect();
        Self(Content::Translated(translations))
    }

    pub fn as_str(&self) -> &str {
        match &self.0 {
            Content::Verbatim(value) => value,
            Content::Translated(values) => &values[selected_language().index()],
        }
    }

    pub(super) fn heap_bytes(&self) -> usize {
        match &self.0 {
            Content::Verbatim(value) => value.capacity(),
            Content::Translated(values) => super::string_storage(values),
        }
    }
}

impl From<String> for LocalizedString {
    fn from(value: String) -> Self {
        Self(Content::Verbatim(value))
    }
}

impl From<&str> for LocalizedString {
    fn from(value: &str) -> Self {
        value.to_owned().into()
    }
}

impl Deref for LocalizedString {
    type Target = str;

    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for LocalizedString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl PartialEq<&str> for LocalizedString {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl Serialize for LocalizedString {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Language, tr};

    #[test]
    fn cached_text_switches_language_without_changing_verbatim_values() {
        let _chinese = enter(Language::Chinese);
        let name = LocalizedString::from("common.settings {name}.pal");
        let label = LocalizedString::new(|| format!("{} {name}", tr!(common.settings)));
        assert_eq!(label, "设置 common.settings {name}.pal");
        {
            let _english = enter(Language::English);
            assert_eq!(name, "common.settings {name}.pal");
            assert_eq!(label.to_string(), "Settings common.settings {name}.pal");
            assert_eq!(serde_json::to_value(&label).unwrap(), label.as_str());
        }
        assert!(label.starts_with("设置"));
    }
}
