//! Editor-only layout travels inside the playable composite, including underlays.
use super::*;
use crate::raw_ini::{RawIni, base64, pack_lines};
use anyhow::Context;
use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};
use fnv::FnvHasher;
use ra2_map_i18n::tr;
use serde::{Deserialize, Serialize};
use std::{
    hash::Hasher,
    io::{Read, Write},
};

pub(super) const SECTION: &str = "YRMapEditorLayersPack";
const MAX_LAYOUT_BYTES: usize = 128 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
struct Layout<C = Clipboard> {
    version: u32,
    checksum: u64,
    baseline: String,
    shift: [i32; 2],
    pieces: Vec<SavedPiece<C>>,
}
#[derive(Serialize, Deserialize)]
struct SavedPiece<C> {
    name: String,
    theater: String,
    clip: C,
    offset: [i32; 2],
    extent: [[i32; 2]; 2],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    provenance: Option<SourceProvenance>,
}

pub(super) fn without_layout(raw: &RawIni) -> Vec<u8> {
    let mut bytes = Vec::new();
    for line in &raw.lines {
        if line.section != SECTION {
            bytes.extend_from_slice(&raw.bytes[line.bytes.clone()]);
        }
    }
    bytes
}

// Publication regenerates previews and may add empty lines. Everything authored
// in the actual composite remains part of this consistency check.
fn checksum(raw: &RawIni) -> u64 {
    let mut hash = FnvHasher::default();
    for line in &raw.lines {
        if matches!(
            line.section.as_str(),
            SECTION | "Preview" | "PreviewPack" | "Digest"
        ) {
            continue;
        }
        let bytes = raw.bytes[line.bytes.clone()].trim_ascii_end();
        if bytes.is_empty() {
            continue;
        }
        hash.write(bytes);
        hash.write(b"\n");
    }
    hash.finish()
}

#[test]
fn layout_checksum_preserves_saved_line_normalization() {
    let bytes = b"[Map]\r\nName=Test \t\r\n\r\n[Preview]\nSize=1\n[PreviewPack]\n1=data\n[Digest]\n1=old\n[YRMapEditorLayersPack]\n1=layout";
    let raw = RawIni::parse(bytes.as_slice().into()).unwrap();
    // FNV-1a of "[Map]\nName=Test\n".
    assert_eq!(checksum(&raw), 0xc168_fe0a_2518_de43);
}

impl Workspace {
    pub(super) fn persist(&self, bytes: Vec<u8>, shift: [i32; 2]) -> Result<Vec<u8>> {
        let raw = RawIni::parse(bytes.into())?;
        for piece in &self.pieces {
            if let Some(provenance) = &piece.provenance {
                provenance.validate()?;
            }
        }
        let layout = Layout {
            version: 1,
            checksum: checksum(&raw),
            baseline: base64(&without_layout(&RawIni::parse(
                self.baseline.snapshot().bytes()?.into(),
            )?)),
            shift,
            pieces: self
                .pieces
                .iter()
                .map(|p| SavedPiece {
                    name: p.name.clone(),
                    theater: p.theater.clone(),
                    clip: p.clip.as_ref(),
                    offset: p.offset,
                    extent: p.extent,
                    provenance: p.provenance.clone(),
                })
                .collect(),
        };
        let json = serde_json::to_vec(&layout)?;
        ensure!(
            json.len() <= MAX_LAYOUT_BYTES,
            tr!(map.independent_map_layer_data_exceeds_size)
        );
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(&json)?;
        let mut output = without_layout(&raw);
        output.extend_from_slice(b"\r\n[YRMapEditorLayersPack]\r\n");
        output.extend_from_slice(&pack_lines(&encoder.finish()?, b"\r\n"));
        ensure!(
            output.len() <= crate::source::MAX_SOURCE_BYTES,
            tr!(map.saving_combined_maps_exceed_map_file)
        );
        Ok(output)
    }

    /// None means ordinary edits changed the composite since this layout was
    /// applied. Do not replace those edits with an older independent underlay.
    pub fn restore(doc: &MapDocument) -> Result<Option<(Self, [i32; 2])>> {
        let raw = RawIni::parse(doc.snapshot().bytes()?.into())?;
        if raw.entries(SECTION).next().is_none() {
            return Ok(None);
        }
        let packed = raw
            .packed(SECTION)
            .context(tr!(map.could_not_read_independent_map_layers))?;
        let mut json = Vec::new();
        ZlibDecoder::new(packed.as_slice())
            .take(MAX_LAYOUT_BYTES as u64 + 1)
            .read_to_end(&mut json)?;
        ensure!(
            json.len() <= MAX_LAYOUT_BYTES,
            tr!(map.independent_map_layer_data_exceeds_size)
        );
        let layout: Layout =
            serde_json::from_slice(&json).context(tr!(map.invalid_independent_map_layer_data))?;
        ensure!(
            layout.version == 1,
            tr!(map.unsupported_multi_map_layout_version)
        );
        if layout.checksum != checksum(&raw) {
            return Ok(None);
        }
        ensure!(
            !layout.pieces.is_empty(),
            tr!(map.list_independent_map_layers_empty)
        );
        let baseline = vera20k_core::util::base64::base64_decode(&layout.baseline)
            .map_err(anyhow::Error::msg)?;
        let (source, _) = crate::source::SourceMap::parse_with_ares(
            "layout.yrm".into(),
            "layout".into(),
            baseline,
            doc.base.reads_ares,
        )?;
        let mut baseline = MapDocument::new(source.edit_base.map_err(anyhow::Error::msg)?);
        baseline.resource_profile = doc.resource_profile.clone();
        let mut pieces = Vec::new();
        for saved in layout.pieces {
            if let Some(provenance) = &saved.provenance {
                provenance.validate()?;
            }
            let [[u0, v0], [u1, v1]] = saved.extent;
            let width = (i64::from(u1) - i64::from(u0)) / 2;
            let height = (i64::from(v1) - i64::from(v0)) / 2;
            ensure!(
                (1..MAX_MAP_SPAN as i64).contains(&width)
                    && (1..MAX_MAP_SPAN as i64).contains(&height)
                    && width + height <= MAX_MAP_SPAN as i64
                    && saved.extent
                        == [
                            [1 - width as i32, width as i32 + 1],
                            [width as i32 + 1, width as i32 + 2 * height as i32 + 1]
                        ],
                tr!(map.invalid_independent_map_dimensions)
            );
            let mut clip = saved.clip;
            clip.resource_profile = doc.resource_profile.clone();
            ensure!(
                clip.theater.eq_ignore_ascii_case(&doc.base.header.theater),
                tr!(map.invalid_destination_theater_independent_map)
            );
            let cells: BTreeSet<_> = clip.cells.iter().map(|c| c.at).collect();
            ensure!(
                cells.len() == ((2 * width - 1) * height) as usize
                    && cells.len() == clip.cells.len()
                    && cells.iter().all(|at| {
                        let x = i64::from(at[0]);
                        let y = i64::from(at[1]);
                        x < 1024
                            && y < 1024
                            && (1 - width..width).contains(&(x - y))
                            && (width + 1..=width + 2 * height).contains(&(x + y))
                    }),
                tr!(map.invalid_independent_map_grid)
            );
            ensure!(
                clip.records
                    .iter()
                    .all(|(_, r)| r.cell().is_some_and(|at| cells.contains(&at))),
                tr!(map.invalid_object_coordinates_independent_map)
            );
            let max_level = clip
                .cells
                .iter()
                .filter_map(|c| c.terrain.map(|v| v.level))
                .max()
                .unwrap_or(0);
            pieces.push(Piece {
                name: saved.name,
                theater: saved.theater,
                clip: Arc::new(clip),
                offset: saved.offset,
                max_level,
                provenance: saved.provenance,
                extent: saved.extent,
            });
        }
        let workspace = Self {
            baseline,
            identity: (doc.id, doc.state_id, doc.edit_revision()),
            pieces,
        };
        ensure!(
            workspace.geometry()?.1 == layout.shift,
            tr!(map.invalid_coordinate_offset_independent_map)
        );
        Ok(Some((workspace, layout.shift)))
    }
}
