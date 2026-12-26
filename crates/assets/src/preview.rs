//! Independent CPU resource browser. Does not change the legacy smoke preview API.
//!
//! The caller supplies an applied resource snapshot; no sidecar or UI settings are read.
//! Requests and responses are bounded latest-only mailboxes. Cancellation is cooperative:
//! synchronous engine parsing cannot be interrupted, but stale results are never published.

mod formats;
pub use formats::{RESOURCE_FORMATS, ResourceFormat, format_for_name};

use crate::{assets::AssetInfo, map_resources::MapResources};
use anyhow::Result;
use ra2_map_i18n::LocalizedString;
use std::{path::PathBuf, sync::Arc};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewSource {
    pub directory: PathBuf,
    pub resources: Option<MapResources>,
    pub theater: String,
    pub bundled_ice: bool,
    /// Application resource identity, not a filesystem timestamp. Changes force a rebuild.
    pub revision: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum AssetKind {
    Tmp,
    Shp,
    Palette,
    Pcx,
    Picture,
    Vxl,
    Model,
    Audio,
    SoundBag,
    Video,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaletteSelection {
    Iso,
    Unit,
    Named(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PictureView {
    #[default]
    Color,
    MaskRed,
    MaskGreen,
    MaskBlue,
    MaskAlpha,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewOptions {
    pub pcx_color_key: bool,
    pub picture_view: PictureView,
    pub tmp_template: bool,
    pub tmp_depth: bool,
}
impl Default for PreviewOptions {
    fn default() -> Self {
        Self {
            pcx_color_key: true,
            picture_view: PictureView::Color,
            tmp_template: false,
            tmp_depth: false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct PreviewSelection {
    pub kind: AssetKind,
    pub name: String,
    /// TMP: usize::MAX selects the first nonempty cell. An empty slot 0 also falls back.
    pub index: usize,
    pub palette: PaletteSelection,
    pub options: PreviewOptions,
}

/// One SHP frame projected by the applied map's appearance rules.
#[derive(Clone, Debug)]
pub struct ObjectShpFrame {
    pub candidates: Vec<String>,
    pub index: usize,
    /// Optional ART palette and the same theater fallback as the map.
    pub palette: Option<String>,
    pub fallback_iso_palette: bool,
}

#[derive(Clone, Debug)]
pub enum PreviewAction {
    Catalog,
    Thumbnail(PreviewSelection),
    Audio(AudioRequest),
    Video(String),
    Decode(PreviewSelection),
    ObjectShp(ObjectShpFrame),
    Scene3d(scene3d::Selection3d),
    Model3d(model3d::ModelSelection3d),
    GameModel3d(model3d::GameModelSelection3d),
    VxlRaster(scene3d::RasterSelection3d),
}

/// File chosen in the browser, independent of the current list filter.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MixRequest {
    pub file: Option<PathBuf>,
    pub member: Option<(Arc<str>, String)>,
}

#[derive(Clone, Debug)]
pub struct PreviewRequest {
    pub mix: MixRequest,
    pub source: PreviewSource,
    pub refresh: bool,
    pub action: PreviewAction,
}

pub struct PreviewResponse {
    pub id: u64,
    pub source: PreviewSource,
    /// Available even when decoding the selected resource fails.
    pub catalog: Result<Arc<PreviewCatalog>>,
    pub result: Result<PreviewOutput>,
}

pub enum PreviewOutput {
    Catalog(Arc<PreviewCatalog>),
    Thumbnail(egui::ColorImage),
    Audio(Box<AudioResource>),
    Video(Box<VideoResource>),
    Loaded(Box<Loaded>),
    Scene3d(Arc<scene3d::Scene3d>),
    VxlRaster(Box<Loaded>),
}

pub struct Loaded {
    pub image: PreviewImage,
    pub indices: Vec<u8>,
    pub metadata: PreviewMetadata,
    /// SHP file canvas, not the cropped frame. TMP uses the full composited image size.
    /// Place the image at image.info.offset (zero for TMP).
    pub canvas: [u32; 2],
    pub catalog: Arc<PreviewCatalog>,
}
pub type DecodedPreview = Loaded;

pub struct PreviewImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// Image dimensions are the actual uploaded buffer (1x1 for an empty SHP).
    pub info: AssetInfo,
}

#[derive(Clone, Debug)]
pub struct PreviewMetadata {
    pub resolved_name: String,
    pub frame_duration_ms: Option<u32>,
    pub view_note: LocalizedString,
    pub name: String,
    pub kind: AssetKind,
    pub source: String,
    pub palette: LocalizedString,
    pub palette_source: String,
    pub index: usize,
    pub count: usize,
    pub available_indices: Vec<usize>,
    pub actual_size: [u32; 2],
    pub canvas_size: [u32; 2],
    /// Native offset for diagnostics. TMP image.info.offset is normalized to zero.
    pub offset: [i32; 2],
    pub empty: bool,
}

/// Winning location in the mounted catalog, before reading any asset bytes.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CatalogSource {
    Loose,
    Mix(Arc<str>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogEntry {
    /// Slash-separated filename normalized to ASCII lowercase.
    pub name: String,
    pub kind: AssetKind,
    pub source: CatalogSource,
}

#[derive(Clone, Debug, Default)]
pub struct PreviewCatalog {
    /// Known names only: MIX hashes cannot in general be reversed to filenames.
    pub entries: Vec<CatalogEntry>,
    /// Each MIX has its own rows, including copies shadowed in normal lookup.
    pub mixes: std::collections::BTreeMap<Arc<str>, Vec<CatalogEntry>>,
    pub truncated: bool,
    pub notes: Vec<ra2_map_i18n::Message>,
}

impl PreviewCatalog {
    pub fn search<'a>(
        &'a self,
        text: &str,
        kind: Option<AssetKind>,
    ) -> impl Iterator<Item = &'a CatalogEntry> + 'a {
        let text = text.trim().to_ascii_lowercase();
        self.entries.iter().filter(move |entry| {
            kind.is_none_or(|kind| kind == entry.kind)
                && entry.name.to_ascii_lowercase().contains(&text)
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct PreviewLimits {
    pub audio: audio::AudioLimits,
    pub max_file_bytes: usize,
    pub max_cached_bytes: usize,
    pub max_pixels: usize,
    pub max_dimension: u32,
    pub max_frames: usize,
    pub max_catalog_entries: usize,
    pub max_scan_entries: usize,
}
impl Default for PreviewLimits {
    fn default() -> Self {
        Self {
            audio: audio::AudioLimits::default(),
            max_file_bytes: 32 << 20,
            max_cached_bytes: 128 << 20,
            max_pixels: 4 << 20,
            max_dimension: 8192,
            max_frames: 65_025,
            max_catalog_entries: 50_000,
            max_scan_entries: 200_000,
        }
    }
}

mod thumbnail;
#[path = "preview/worker.rs"]
mod worker;
pub use worker::PreviewService;
#[path = "preview/backend.rs"]
mod backend;
#[cfg(test)]
#[path = "preview/tests.rs"]
mod tests;

#[path = "preview/model3d.rs"]
pub mod model3d;
#[path = "preview/model3d_game_light.rs"]
pub(crate) mod model3d_game_light;
#[path = "preview/model3d_native.rs"]
pub mod model3d_native;

#[path = "preview/model3d_game.rs"]
pub mod model3d_game;
#[path = "preview/scene3d.rs"]
pub mod scene3d;

#[path = "preview/audio.rs"]
pub mod audio;

#[path = "preview/video.rs"]
pub mod video;
pub use backend::video_backend::VideoResource;

#[derive(Clone, Debug)]
pub struct AudioRequest {
    pub name: String,
    pub entry: Option<usize>,
    pub bag_layout: Option<audio::BagLayout>,
}

pub struct AudioResource {
    pub bag_layout: Option<audio::BagLayout>,
    pub name: String,
    pub source: String,
    pub index_name: Option<String>,
    pub index_source: Option<String>,
    pub directory: Option<Arc<audio::BagDirectory>>,
    pub entry: Option<usize>,
    pub clip: Option<audio::AudioClip>,
    pub waveform: Vec<[f32; 2]>,
}

#[path = "preview/picture_worker.rs"]
pub mod picture_worker;

#[path = "preview/picture_session.rs"]
pub mod picture_session;
