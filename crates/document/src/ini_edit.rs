//! Physical INI fields participate in the same history as spatial edits.
use crate::document::{MapDocument, Target, Value};
use anyhow::{Result, ensure};
use std::collections::BTreeMap;

pub fn validate_target(section: &str, key: &str) -> Result<()> {
    ensure!(
        !section.is_empty()
            && section.len() <= 64
            && section.is_ascii()
            && !section
                .bytes()
                .any(|b| b.is_ascii_control() || matches!(b, b'[' | b']' | b';' | b'=')),
        "INI section 名称无效"
    );
    ensure!(
        !key.is_empty()
            && key.len() <= 64
            && key.is_ascii()
            && !key
                .bytes()
                .any(|b| b.is_ascii_control() || matches!(b, b'[' | b']' | b';' | b'=')),
        "INI key 无效"
    );
    ensure!(
        !matches!(
            section,
            "Units"
                | "Infantry"
                | "Structures"
                | "Aircraft"
                | "Waypoints"
                | "Terrain"
                | "Smudge"
                | "IsoMapPack5"
                | "OverlayPack"
                | "OverlayDataPack"
                | "Preview"
                | "PreviewPack"
                | "Digest"
        ) && !(section == "Basic" && key == "NewINIFormat")
            && (section != "Map" || key == "VeraIce"),
        "此字段须通过专用地图工具修改"
    );
    Ok(())
}
impl MapDocument {
    /// Exact section spellings, including empty source sections and pending additions.
    /// Callers that use case-insensitive schemas can resolve names without rewriting
    /// unrelated INI sections or cloning a complete map snapshot.
    pub fn ini_section_names(&self) -> Vec<String> {
        let mut seen = std::collections::HashSet::new();
        let mut names = Vec::new();
        for name in self.base.raw.lines.iter().map(|line| &line.section).chain(
            self.changes
                .iter()
                .filter_map(|(target, value)| match target {
                    Target::IniNew(section, _) if value.is_some() => Some(section),
                    _ => None,
                }),
        ) {
            if !name.is_empty() && seen.insert(name.clone()) {
                names.push(name.clone());
            }
        }
        names
    }

    /// Authoring fields in physical order; Ares exposes the last same-name row.
    pub fn ini_entries(&self, section: &str) -> Vec<(Target, String, Vec<u8>)> {
        let mut entries = self.physical_ini_entries(section);
        if self.base.reads_ares {
            let mut seen = std::collections::HashSet::new();
            entries.reverse();
            // Empty rows carry explicit authoring clears (e.g. reward type
            // templates), even though the native value reader skips them.
            entries.retain(|(_, key, _)| seen.insert(key.clone()));
            entries.reverse();
        }
        entries
    }
    /// All live physical fields, without dialect-dependent duplicate folding.
    /// Pending additions follow the original physical lines.
    pub fn physical_ini_entries(&self, section: &str) -> Vec<(Target, String, Vec<u8>)> {
        let mut out = Vec::new();
        for (line, row) in self.base.raw.entries(section) {
            let target = Target::IniLine(line);
            if let Some(Value::Ini(bytes)) = self.value(&target) {
                out.push((target, row.key.clone().unwrap(), bytes));
            }
        }
        for target in self.changes.keys() {
            if let Target::IniNew(s, key) = target
                && s == section
                && let Some(Value::Ini(bytes)) = self.value(target)
            {
                out.push((target.clone(), key.clone(), bytes));
            }
        }
        out
    }
    /// Resolve a live physical field without decoding its value bytes.
    pub fn ini_entry(&self, target: &Target) -> Option<(String, String, Vec<u8>)> {
        let (section, key) = match target {
            Target::IniLine(index) => {
                let row = self.base.raw.lines.get(*index)?;
                (row.section.as_str(), row.key.as_deref()?)
            }
            Target::IniNew(section, key) => (section.as_str(), key.as_str()),
            _ => return None,
        };
        let Some(Value::Ini(bytes)) = self.value(target) else {
            return None;
        };
        Some((section.into(), key.into(), bytes))
    }
    /// Explicit physical editing never removes or rewrites duplicate neighbours.
    /// The normal field protection and value limits still apply through `set`.
    pub fn set_ini_entry(
        &mut self,
        target: Target,
        expected: &[u8],
        value: Option<Vec<u8>>,
    ) -> Result<()> {
        let (_, _, bytes) = self.ini_entry(&target).ok_or_else(|| {
            anyhow::anyhow!("INI physical entry does not exist in this document/candidate")
        })?;
        ensure!(bytes == expected, "INI expected raw bytes do not match");
        self.set(target, value.map(Value::Ini))
    }
    pub fn ini_value(&self, section: &str, key: &str) -> Option<Vec<u8>> {
        let mut values = self
            .physical_ini_entries(section)
            .into_iter()
            .filter(|(_, k, v)| k == key && !v.is_empty());
        let selected = if self.base.reads_ares {
            values.next_back()
        } else {
            values.next()
        };
        selected.map(|(_, _, value)| value)
    }
    pub fn ini_text(&self, section: &str, key: &str) -> String {
        self.ini_value(section, key)
            .map(|v| String::from_utf8_lossy(&v).into_owned())
            .unwrap_or_default()
    }
    pub fn ini_fields(&self, section: &str) -> BTreeMap<String, Vec<u8>> {
        let mut fields = BTreeMap::new();
        for (_, key, bytes) in self.ini_entries(section) {
            fields.entry(key).or_insert(bytes);
        }
        fields
    }
    /// Exact names; updating targets a physical line, deleting removes shadows
    /// too so that reload cannot resurrect an intentionally deleted entry.
    pub fn set_ini(&mut self, section: &str, key: &str, value: Option<Vec<u8>>) -> Result<()> {
        validate_target(section, key)?;
        let entries: Vec<_> = self
            .physical_ini_entries(section)
            .into_iter()
            .filter(|(_, k, _)| k == key)
            .collect();
        if value.is_some() {
            let bodies = self
                .base
                .raw
                .lines
                .iter()
                .filter(|r| {
                    r.section == section
                        && self.base.raw.bytes[r.bytes.clone()]
                            .trim_ascii_start()
                            .starts_with(b"[")
                })
                .count();
            ensure!(
                bodies <= 1 && (entries.len() <= 1 || self.base.reads_ares),
                "存在重复 section/key，表单无法确定原生 CRC 查找命中的物理行；请先用文本工具消歧（其他原文保持不变）"
            );
        }
        let effective = if self.base.reads_ares {
            entries.last()
        } else {
            entries.first()
        };
        if let Some((target, _, _)) = effective {
            if let Some(value) = value {
                if self.base.reads_ares && value.is_empty() {
                    for (shadow, _, _) in &entries {
                        if shadow != target {
                            self.set(shadow.clone(), None)?;
                        }
                    }
                }
                self.set(target.clone(), Some(Value::Ini(value)))?;
            } else {
                for (target, _, _) in entries {
                    self.set(target, None)?;
                }
            }
        } else if let Some(value) = value {
            self.set(
                Target::IniNew(section.into(), key.into()),
                Some(Value::Ini(value)),
            )?;
        }
        Ok(())
    }
}
