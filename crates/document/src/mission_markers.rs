//! Persistent, editor-only trigger colour markers. No game CSV fields are touched.
//!
//! Wire as `#[path = "mission_markers.rs"] pub mod markers;` in `mission.rs`.
//! The caller owns `commit` (or `Editor::commit`): each successful batch stages one
//! atomic change set in the existing document transaction, never its own history.
//!
//! Evidence: local `target/trigger-workspace/references/wae/sources-manifest.json`,
//! CnCNet/WorldAlteringEditor @ 1e8bbd5b2a4c620127b77ec2b6d54205c8fd1f10:
//! - source/src/MapEditorLibrary/Models/Trigger.cs:49-75,169-177: exact named
//!   scalar in [EditorTriggerInfo], independent of [Triggers].
//! - source/src/MapEditorLibrary/Misc/NamedColors.cs:7-24: supported names.
//! - source/src/MapEditorLibrary/Initialization/MapWriter.cs:243-253: writer
//!   rebuilds the section; WAE itself does NOT promise opaque-tail preservation.
//!
//! Plain scalar values written here use that WAE format. A comma suffix is
//! conservatively retained as opaque foreign metadata, NOT a WAE feature or a
//! promise that WAE will recognize or preserve an extended entry. Unknown colour
//! tokens display as unmarked. Only an explicit set/clear replaces that token;
//! reading, listing, and changing other triggers never normalize its bytes.
use ra2_map_i18n::tr;

use crate::{
    document::{MapDocument, Target},
    ini_edit,
};
use anyhow::{Result, ensure};
use std::collections::{BTreeMap, BTreeSet};

pub const SECTION: &str = "EditorTriggerInfo";

/// All exact, case-sensitive names accepted by the fixed WAE source.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MarkerColor {
    Teal,
    Green,
    DarkGreen,
    LimeGreen,
    Yellow,
    Orange,
    Red,
    BloodRed,
    Pink,
    Cherry,
    Purple,
    SkyBlue,
    Blue,
    Brown,
    Metalic,
}

impl MarkerColor {
    pub const ALL: [Self; 15] = [
        Self::Teal,
        Self::Green,
        Self::DarkGreen,
        Self::LimeGreen,
        Self::Yellow,
        Self::Orange,
        Self::Red,
        Self::BloodRed,
        Self::Pink,
        Self::Cherry,
        Self::Purple,
        Self::SkyBlue,
        Self::Blue,
        Self::Brown,
        Self::Metalic,
    ];
    /// Small, distinguishable picker; the reader still understands all 15 names.
    pub const PICKER: [Self; 8] = [
        Self::Red,
        Self::Orange,
        Self::Yellow,
        Self::Green,
        Self::Teal,
        Self::SkyBlue,
        Self::Purple,
        Self::Pink,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Teal => "Teal",
            Self::Green => "Green",
            Self::DarkGreen => "Dark Green",
            Self::LimeGreen => "Lime Green",
            Self::Yellow => "Yellow",
            Self::Orange => "Orange",
            Self::Red => "Red",
            Self::BloodRed => "Blood Red",
            Self::Pink => "Pink",
            Self::Cherry => "Cherry",
            Self::Purple => "Purple",
            Self::SkyBlue => "Sky Blue",
            Self::Blue => "Blue",
            Self::Brown => "Brown",
            Self::Metalic => "Metalic",
        }
    }

    /// Case-sensitive scalar decoder. No lossy UTF-8 conversion or arbitrary RGB.
    pub fn from_name(name: &[u8]) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|color| color.name().as_bytes() == name)
    }

    /// WAE swatch RGB, independent of any particular UI toolkit.
    pub const fn rgb(self) -> [u8; 3] {
        match self {
            Self::Teal => [0, 196, 196],
            Self::Green => [0, 255, 0],
            Self::DarkGreen => [0, 128, 0],
            Self::LimeGreen => [50, 205, 50],
            Self::Yellow => [255, 255, 0],
            Self::Orange => [255, 165, 0],
            Self::Red => [255, 0, 0],
            Self::BloodRed => [139, 0, 0],
            Self::Pink => [255, 105, 180],
            Self::Cherry => [255, 192, 203],
            Self::Purple => [147, 112, 219],
            Self::SkyBlue => [135, 206, 235],
            Self::Blue => [40, 40, 255],
            Self::Brown => [165, 42, 42],
            Self::Metalic => [160, 160, 200],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Marker {
    /// Unknown/invalid colour tokens are unmarked, never panics or invented RGB.
    pub color: Option<MarkerColor>,
    /// Original effective value, including any non-UTF-8 opaque suffix.
    pub raw: Option<Vec<u8>>,
    /// An extended entry is not a WAE scalar, even if its first token is known.
    pub has_opaque_tail: bool,
}

impl Marker {
    pub fn from_raw(raw: Option<Vec<u8>>) -> Self {
        let value = raw.as_deref().unwrap_or_default();
        let head = value.split(|&b| b == b',').next().unwrap_or_default();
        Self {
            color: MarkerColor::from_name(head.trim_ascii()),
            has_opaque_tail: value.contains(&b','),
            raw,
        }
    }
}

/// Read-only, including unknown IDs. Does not create missing metadata.
pub fn read(doc: &MapDocument, trigger: &str) -> Marker {
    Marker::from_raw(doc.ini_value(SECTION, trigger))
}

pub fn color(doc: &MapDocument, trigger: &str) -> Option<MarkerColor> {
    read(doc, trigger).color
}

/// Current list/graph decoration map, excluding orphan and unknown colour rows.
/// Recompute after document edits/undo/redo, or cache against `edit_revision()`.
pub fn colors(doc: &MapDocument) -> BTreeMap<String, MarkerColor> {
    super::ids(doc, super::Kind::Trigger)
        .into_iter()
        .filter_map(|id| color(doc, &id).map(|color| (id, color)))
        .collect()
}

/// Set or clear one colour; returns whether bytes changed. Does not commit.
pub fn set_color(doc: &mut MapDocument, trigger: &str, color: Option<MarkerColor>) -> Result<bool> {
    Ok(set_colors(doc, [trigger], color)? != 0)
}

/// Atomic all-or-nothing batch, deduplicated by exact ID. Empty selection is a no-op.
/// Reject stale/nonexistent/invalid IDs rather than accidentally creating orphans.
/// Return the number of changed triggers, NOT the number of requested IDs.
/// A failure preserves earlier pending edits as well as existing undo/redo history.
/// On success the caller should commit once, only if the result is nonzero.
pub fn set_colors<I, S>(
    doc: &mut MapDocument,
    triggers: I,
    color: Option<MarkerColor>,
) -> Result<usize>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let triggers: BTreeSet<String> = triggers
        .into_iter()
        .map(|id| id.as_ref().to_owned())
        .collect();
    doc.atomic(|doc| {
        let mut changed = 0;
        for trigger in triggers {
            ini_edit::validate_target(SECTION, &trigger)?;
            ensure!(
                doc.ini_value("Triggers", &trigger).is_some(),
                tr!(mission.trigger_does_not_exist_trigger, trigger = trigger)
            );
            let old = read(doc, &trigger).raw;
            if old.is_none() && color.is_none() {
                continue;
            }
            let new = patched(old.as_deref().unwrap_or_default(), color);
            if old.as_deref() != Some(new.as_slice()) {
                // Ares set_ini(empty) would delete shadow rows. Reject ambiguous
                // physical metadata even in that dialect rather than lose bytes.
                let physical_rows = doc
                    .base
                    .raw
                    .entries(SECTION)
                    .filter(|(line, row)| {
                        row.key.as_deref() == Some(trigger.as_str())
                            && doc.value(&Target::IniLine(*line)).is_some()
                    })
                    .take(2)
                    .count();
                ensure!(
                    physical_rows <= 1,
                    tr!(
                        mission.duplicate_trigger_color_metadata_trigger,
                        trigger = trigger
                    )
                );
                // Keep an empty scalar on clear, not a deleted line: its original
                // whitespace and inline comment still belong to the map author.
                doc.set_ini(SECTION, &trigger, Some(new))?;
                changed += 1;
            }
        }
        Ok(changed)
    })
}

/// Only the first token is mutable. Keep its surrounding spaces and EVERYTHING
/// starting with the first comma exactly as bytes (including extra empty fields).
fn patched(raw: &[u8], color: Option<MarkerColor>) -> Vec<u8> {
    let boundary = raw.iter().position(|&b| b == b',').unwrap_or(raw.len());
    let head = &raw[..boundary];
    let start = head.len() - head.trim_ascii_start().len();
    let end = head.trim_ascii_end().len().max(start);
    let mut out = raw[..start].to_vec();
    if let Some(color) = color {
        out.extend_from_slice(color.name().as_bytes());
    }
    out.extend_from_slice(&raw[end..]);
    out
}

#[cfg(test)]
#[path = "mission_markers/tests.rs"]
mod tests;
