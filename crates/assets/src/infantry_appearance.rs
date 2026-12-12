//! SHP appearance from a published, scenario-applied infantry catalog.

use crate::{catalog::Catalog, mission_resources::InfantryAppearance};
use vera20k_core::{
    rules::{
        infantry_sequence::{DO_STRUGGLE, InfantrySequenceEntry, NATIVE_SEQUENCE_NAMES},
        object_image::ObjectImageLoad,
    },
    sim::animation::resolve_shp_frame,
};

/// A single action sample ready for the caller's bounded VFS and SHP decode.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct InfantryShpPlan {
    image: String,
    candidates: Vec<String>,
    palette_filename: Option<String>,
    iso_palette_fallback: bool,
    physical_frame: usize,
    action_frame_count: usize,
}

impl InfantryShpPlan {
    /// The retained ART image ID, which may differ from the rules type ID.
    pub fn image(&self) -> &str {
        &self.image
    }

    /// SHP names in the retained load order. Duplicates preserve native retries.
    pub fn candidates(&self) -> &[String] {
        &self.candidates
    }

    /// The declared custom palette filename, if any.
    pub fn palette_filename(&self) -> Option<&str> {
        self.palette_filename.as_deref()
    }

    /// Whether the map object falls back to the theater ISO palette when its
    /// custom palette is absent or unreadable. Otherwise it uses the unit palette.
    pub fn uses_iso_palette_fallback(&self) -> bool {
        self.iso_palette_fallback
    }

    /// Zero-based SHP index. The caller checks it against the resolved file.
    pub fn physical_frame(&self) -> usize {
        self.physical_frame
    }

    /// Positive per-facing frame count from the retained native action record.
    pub fn action_frame_count(&self) -> usize {
        self.action_frame_count
    }
}

/// A timed action present in the published infantry type's native record bank.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InfantryShpAction {
    action: i32,
    name: &'static str,
    frame_count: usize,
}

impl InfantryShpAction {
    pub fn action(&self) -> i32 {
        self.action
    }

    pub fn name(&self) -> &'static str {
        self.name
    }

    pub fn frame_count(&self) -> usize {
        self.frame_count
    }
}

impl Catalog {
    /// Sample a retained SHP action for this published catalog and its theater.
    /// The caller supplies the source and theater that produced the catalog.
    /// `relative_frame` is zero-based within the action. Absent actions,
    /// out-of-range samples, and types using Picture or voxel art return `None`.
    pub fn infantry_shp_plan(
        &self,
        id: &str,
        theater_ext: &str,
        theater_name: &str,
        action: i32,
        facing: u8,
        relative_frame: usize,
    ) -> Option<InfantryShpPlan> {
        let appearance = self.published_infantry_shp(id)?;
        let record = appearance.sequences.infantry_action(action)?;
        let action_frame_count = positive_frame_count(record)?;
        if relative_frame >= action_frame_count {
            return None;
        }
        let physical_frame =
            physical_shp_frame(record, facing, i32::try_from(relative_frame).ok()?)?;
        // The file's u16 frame count cannot cover index u16::MAX.
        if physical_frame >= usize::from(u16::MAX) {
            return None;
        }
        let candidates = retained_shp_candidates(&appearance.shp_loads, theater_ext, theater_name);
        let palette_filename = techno_palette_filename(self, &appearance.image, theater_ext);
        Some(InfantryShpPlan {
            image: appearance.image.clone(),
            candidates,
            palette_filename,
            iso_palette_fallback: self
                .art
                .get(&appearance.image)
                .is_some_and(|art| art.terrain_palette),
            physical_frame,
            action_frame_count,
        })
    }

    /// Positive-count actions in native order. The caller validates the
    /// selected facing and relative frame through `infantry_shp_plan`.
    pub fn infantry_shp_actions(&self, id: &str) -> Vec<InfantryShpAction> {
        let Some(records) = self
            .published_infantry_shp(id)
            .and_then(|appearance| appearance.sequences.infantry_actions())
        else {
            return Vec::new();
        };
        records
            .iter()
            .enumerate()
            .filter_map(|(index, record)| {
                let action = i32::try_from(index).ok()?;
                let name = if action == DO_STRUGGLE {
                    "Struggle"
                } else {
                    *NATIVE_SEQUENCE_NAMES.get(index)?
                };
                Some(InfantryShpAction {
                    action,
                    name,
                    frame_count: positive_frame_count(record)?,
                })
            })
            .collect()
    }

    fn published_infantry_shp(&self, id: &str) -> Option<&InfantryAppearance> {
        let appearance = self.infantry_appearance(id)?;
        if appearance.shp_loads.is_empty()
            || crate::sprites::picture_declaration(self, "Infantry", id).is_some()
            || self.art.get(&appearance.image).is_some_and(|art| art.voxel)
        {
            return None;
        }
        Some(appearance)
    }
}

fn positive_frame_count(record: &InfantrySequenceEntry) -> Option<usize> {
    let count = usize::try_from(record.frames_per_facing).ok()?;
    (count > 0).then_some(count)
}

pub(crate) fn physical_shp_frame(
    record: &InfantrySequenceEntry,
    facing: u8,
    relative_frame: i32,
) -> Option<usize> {
    usize::try_from(resolve_shp_frame(record, facing, relative_frame)).ok()
}

pub(crate) fn retained_shp_candidates(
    loads: &[ObjectImageLoad],
    theater_ext: &str,
    theater_name: &str,
) -> Vec<String> {
    loads
        .iter()
        .flat_map(|load| load.shp_names(theater_ext, theater_name))
        .collect()
}

pub(crate) fn techno_palette_filename(
    catalog: &Catalog,
    image: &str,
    theater_ext: &str,
) -> Option<String> {
    let name = catalog.art.techno_palette(image)?;
    Some(if name.to_ascii_lowercase().ends_with(".pal") {
        name.to_owned()
    } else {
        format!("{name}{theater_ext}.pal")
    })
}

#[cfg(test)]
#[path = "infantry_appearance_tests.rs"]
mod tests;
