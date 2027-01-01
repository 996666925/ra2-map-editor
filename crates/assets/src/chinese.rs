//! Character conversion for editor display names, never resource or map bytes.
use std::{collections::HashMap, sync::OnceLock};

/// Resolve recognized stock names to the preferred Chinese terminology.
pub(crate) fn stock_object_name(id: &str, name: &str) -> Option<&'static str> {
    // Numbered scenery often has no UIName. Keep custom rule names intact.
    let stem = id.trim_end_matches(|c: char| c.is_ascii_digit());
    if stem.len() < id.len() {
        let base = name
            .trim()
            .trim_end_matches(|c: char| c.is_ascii_digit())
            .trim_end_matches([' ', '#']);
        if let Some(label) = include_str!("stock_scenery_zh.tsv")
            .lines()
            .find_map(|line| {
                let mut fields = line.splitn(3, '\t');
                let key = fields.next()?;
                let label = fields.next()?;
                let aliases = fields.next()?;
                (key.eq_ignore_ascii_case(stem)
                    && (id.eq_ignore_ascii_case(name.trim())
                        || aliases
                            .split('|')
                            .any(|alias| alias.eq_ignore_ascii_case(base))))
                .then_some(label)
            })
        {
            return Some(label);
        }
    }
    include_str!("stock_names_zh.tsv").lines().find_map(|line| {
        let mut fields = line.splitn(3, '\t');
        let key = fields.next()?;
        let chinese = fields.next()?;
        let aliases = fields.next()?;
        (key.eq_ignore_ascii_case(id)
            && (id.eq_ignore_ascii_case(name.trim())
                || aliases
                    .split('|')
                    .any(|alias| alias.eq_ignore_ascii_case(name.trim()))))
        .then_some(chinese)
    })
}

pub(crate) fn simplified(text: &str) -> String {
    // Generated with Windows LCMapStringEx("zh-CN", LCMAP_SIMPLIFIED_CHINESE)
    // over U+3400..U+9FFF and U+F900..U+FAFF. Store changed character pairs
    // so every editor platform uses the same mapping without an OS dependency.
    static MAPPING: OnceLock<HashMap<char, char>> = OnceLock::new();
    let mapping = MAPPING.get_or_init(|| {
        include_str!("simplified_chinese.txt")
            .lines()
            .map(|line| {
                let mut chars = line.chars();
                (chars.next().unwrap(), chars.next().unwrap())
            })
            .collect()
    });
    text.chars()
        .map(|ch| mapping.get(&ch).copied().unwrap_or(ch))
        .collect()
}
