//! Prepare the map UI text and artwork needed by the game.
//! Editable snapshots remain UTF-8; only isolated sessions and ZIPs use this output.
use anyhow::{Context, Result, ensure};
use ra2_map_assets::ui_art::{DEFAULT_ART, DEFAULT_PCX};
use ra2_map_document::raw_ini::RawIni;
use std::collections::BTreeMap;
use vera20k_core::{
    assets::{asset_manager::AssetManager, csf_file::CsfFile},
    util::sha256::sha256_hex,
};

pub(crate) struct CompiledUi {
    pub bytes: Vec<u8>,
    pub(crate) strings: BTreeMap<String, String>,
}

fn package_csf_name(source_name: &str) -> &str {
    if source_name.eq_ignore_ascii_case("ra2.csf") {
        "ra2md.csf"
    } else {
        source_name
    }
}

fn source_csf_name(active_name: &str, package_table_exists: bool) -> &str {
    let package_name = package_csf_name(active_name);
    if package_table_exists && package_name != active_name {
        package_name
    } else {
        active_name
    }
}

pub(crate) fn compile(bytes: &[u8]) -> Result<CompiledUi> {
    let raw = RawIni::parse(bytes.into())?;
    let mut strings = BTreeMap::new();
    let mut output = Vec::new();
    let mut copied = 0;
    for line in &raw.lines {
        if !line
            .section
            .get(..7)
            .is_some_and(|s| s.eq_ignore_ascii_case("VeraUI."))
            || !line
                .key
                .as_deref()
                .is_some_and(|s| s.eq_ignore_ascii_case("Label"))
        {
            continue;
        }
        let Ok(text) = std::str::from_utf8(&bytes[line.value.clone()]) else {
            // Unedited legacy bytes are not newly interpreted as UTF-8.
            continue;
        };
        if text.is_ascii() {
            continue;
        }
        // CSF labels are kept within the 31-byte limit used by the other
        // compiler paths. A 100-bit digest leaves ample collision resistance;
        // collisions are rejected below rather than silently overwriting text.
        let digest = sha256_hex(text.as_bytes());
        let label = format!("RA2UI_{}", digest[..25].to_ascii_uppercase());
        ensure!(
            strings.get(&label).is_none_or(|previous| previous == text),
            "Map UI string label hash collision"
        );
        output.extend_from_slice(&bytes[copied..line.value.start]);
        output.extend_from_slice(label.as_bytes());
        copied = line.value.end;
        strings.insert(label, text.to_owned());
    }
    output.extend_from_slice(&bytes[copied..]);
    // A saved map may already have a footer. Its checksum must describe the
    // compiled bytes, even when the playtest doesn't regenerate its preview.
    if !strings.is_empty() {
        output = ra2_map_document::digest::embed(&output)?;
    }
    Ok(CompiledUi {
        bytes: output,
        strings,
    })
}

/// Inspect the effective map after parsing, including child parts in containers.
pub(crate) fn uses_default_art(ini: &vera20k_core::rules::ini_parser::IniFile) -> bool {
    ini.section_names().into_iter().any(|name| {
        name.get(..7)
            .is_some_and(|s| s.eq_ignore_ascii_case("VeraUI."))
            && ini
                .section_or_empty(name)
                .raw_entries()
                .any(|(key, value)| {
                    key.eq_ignore_ascii_case("Art")
                        && value.trim().eq_ignore_ascii_case(DEFAULT_ART)
                })
    })
}

pub(crate) fn include_default_art(
    files: &mut BTreeMap<String, Vec<u8>>,
    manager: &AssetManager,
) -> Result<()> {
    ensure!(
        manager
            .get_ref(DEFAULT_ART)
            .is_none_or(|existing| existing == DEFAULT_PCX)
            && files
                .get(DEFAULT_ART)
                .is_none_or(|existing| existing == DEFAULT_PCX),
        "Map UI default image conflicts with an existing resource: {DEFAULT_ART}"
    );
    files
        .entry(DEFAULT_ART.into())
        .or_insert_with(|| DEFAULT_PCX.to_vec());
    Ok(())
}

impl CompiledUi {
    pub fn resources(
        &mut self,
        manager: &AssetManager,
        map: &mut vera20k_core::map::map_file::MapFile,
        art: crate::map_ui_art::Plan,
    ) -> Result<BTreeMap<String, Vec<u8>>> {
        let mut files = BTreeMap::new();
        art.apply(&mut self.bytes, map, manager, &mut files)?;
        if uses_default_art(&map.ini) {
            include_default_art(&mut files, manager)?;
        }
        if self.strings.is_empty() {
            return Ok(files);
        }
        let active_name = CsfFile::active_csf_name();
        let package_name = package_csf_name(active_name);
        // In RA2 mode the engine loads ra2.csf first, then adds missing labels
        // from ra2md.csf. Preserve that existing fallback table when present;
        // only seed a new fallback from ra2.csf when no ra2md.csf is available.
        let source_name = source_csf_name(active_name, manager.get_ref(package_name).is_some());
        let original = manager
            .get_ref(source_name)
            .with_context(|| format!("Cannot compile map UI text: missing {source_name}"))?;
        files.insert(package_name.to_owned(), self.merge_csf(original)?);
        Ok(files)
    }

    fn merge_csf(&self, original: &[u8]) -> Result<Vec<u8>> {
        let table = CsfFile::from_bytes(original)?;
        for (label, text) in &self.strings {
            let same_raw_text = table
                .raw_entry(label)
                .is_some_and(|(_, existing)| existing == text);
            ensure!(
                same_raw_text || table.get(label).is_none_or(|value| value == text),
                "Map UI string label conflicts with the game string table: {label}"
            );
        }
        let additions: Vec<_> = self
            .strings
            .iter()
            .filter(|(label, _)| table.get(label).is_none())
            .collect();
        if additions.is_empty() {
            return Ok(original.to_vec());
        }
        let mut bytes = original[..24].to_vec();
        let added = u32::try_from(additions.len())?;
        for offset in [8, 12] {
            let count = u32::from_le_bytes(original[offset..offset + 4].try_into()?);
            let count = count
                .checked_add(added)
                .context("Map UI string table is too large")?;
            bytes[offset..offset + 4].copy_from_slice(&count.to_le_bytes());
        }
        // Prepend records: native readers stop on unrecognized trailing bytes.
        // Keep every original record, extra field and header setting verbatim.
        for (label, text) in additions {
            ensure!(
                label.is_ascii() && label.len() <= 31,
                "Map UI string label exceeds the supported CSF label length"
            );
            bytes.extend_from_slice(b" LBL");
            bytes.extend_from_slice(&1u32.to_le_bytes());
            bytes.extend_from_slice(&u32::try_from(label.len())?.to_le_bytes());
            bytes.extend_from_slice(label.as_bytes());
            bytes.extend_from_slice(b" RTS");
            bytes.extend_from_slice(&u32::try_from(text.encode_utf16().count())?.to_le_bytes());
            bytes.extend(text.encode_utf16().flat_map(|unit| (!unit).to_le_bytes()));
        }
        bytes.extend_from_slice(&original[24..]);
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests;
