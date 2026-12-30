use super::*;
use crate::resource_view::ResourceView;
use anyhow::{Context, ensure};
use ra2_map_i18n::{deferred, tr};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};
use vera20k_core::{
    assets::{
        asset_manager::{AssetManager, MediaArchiveMode},
        mix_archive::MixArchive,
        mix_hash::mix_hash,
        pal_file::Palette,
    },
    rules::{
        ini_parser::IniFile,
        theater::{THEATER_DEFS, TheaterDef, theater_def},
    },
};

#[path = "audio_backend.rs"]
mod audio_backend;
#[path = "decode.rs"]
mod decode;
#[path = "mix_library.rs"]
mod mix_library;
#[path = "picture.rs"]
pub(super) mod picture;
#[path = "raster_backend.rs"]
mod raster_backend;
#[path = "scene3d_backend.rs"]
mod scene3d_backend;
#[path = "terrain.rs"]
mod terrain;
#[path = "video_backend.rs"]
pub(super) mod video_backend;

pub(super) struct Backend {
    pub source: PreviewSource,
    pub catalog: Arc<PreviewCatalog>,
    // Own the lease for the entire lifetime of the manager's mapped resources.
    view: Option<ResourceView>,
    pub(super) mix: MixRequest,
    archives: BTreeMap<Arc<str>, MixArchive>,
    root: PathBuf,
    manager: AssetManager,
    limits: PreviewLimits,
    retained: BTreeMap<String, usize>,
    pictures: BTreeMap<String, picture::PictureDecoder>,
    picture_key: String,
    picture_factory: Option<Arc<dyn super::picture_session::PictureSessionFactory>>,
    isolated_picture: Option<Box<dyn super::picture_session::PictureSession>>,
}

impl Backend {
    /// Reopening changes the immutable first-read source generation. Drop the
    /// source accounting and every decoder/plan together; a same-name image in
    /// the new manager must never reuse pixels from an older snapshot.
    pub(super) fn reopen_sources(&mut self) -> Result<()> {
        let mut manager = if let Some(view) = &self.view {
            open_manager(&self.source, view, &self.root)?
        } else {
            AssetManager::from_archives_only(Vec::new())
        };
        if let Some(member) = &self.mix.member {
            manager.pin_names(Some(self.member_pins(member)?));
        }
        self.release_picture_decoders();
        self.retained.clear();
        self.manager = manager;
        Ok(())
    }

    #[cfg(test)]
    pub fn open(
        source: &PreviewSource,
        limits: PreviewLimits,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self> {
        Self::open_with_mix(source, None, limits, cancelled)
    }

    pub(super) fn open_with_mix(
        source: &PreviewSource,
        file: Option<&Path>,
        limits: PreviewLimits,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self> {
        check(cancelled)?;
        definition(source)?;
        let (view, root, manager) = if source.directory.as_os_str().is_empty() && file.is_some() {
            (
                None,
                PathBuf::new(),
                AssetManager::from_archives_only(Vec::new()),
            )
        } else {
            let view = ResourceView::open(&source.directory, source.resources.as_ref(), cancelled)?;
            ensure!(
                source.revision.is_empty() || view.revision.id() == source.revision,
                tr!(preview.preview_uses_different_resource_version)
            );
            let root = view.materialize(&source.theater, cancelled)?;
            check(cancelled)?;
            let manager = open_manager(source, &view, &root)?;
            (Some(view), root, manager)
        };
        check(cancelled)?;
        let (catalog, archives) = build_catalog(&manager, source, file, limits, cancelled)?;
        // Drop discovery's first-read INI snapshots before decoding.
        drop(manager);
        check(cancelled)?;
        let manager = if let Some(view) = &view {
            open_manager(source, view, &root)?
        } else {
            AssetManager::from_archives_only(Vec::new())
        };
        Ok(Self {
            source: source.clone(),
            catalog: Arc::new(catalog),
            view,
            mix: MixRequest {
                file: file.map(Path::to_owned),
                member: None,
            },
            archives,
            root,
            manager,
            limits,
            retained: BTreeMap::new(),
            pictures: BTreeMap::new(),
            picture_key: String::new(),
            picture_factory: None,
            isolated_picture: None,
        })
    }

    pub(super) fn set_picture_factory(
        &mut self,
        factory: Arc<dyn super::picture_session::PictureSessionFactory>,
    ) {
        self.release_picture_decoders();
        self.picture_factory = Some(factory);
    }

    pub(super) fn release_picture_decoders(&mut self) {
        self.pictures.clear();
        self.isolated_picture = None;
        self.picture_key.clear();
    }

    #[cfg(test)]
    pub(super) fn cached_picture_names(&self) -> Vec<&str> {
        self.pictures.keys().map(String::as_str).collect()
    }

    pub fn decode_object_shp(
        &mut self,
        frame: &ObjectShpFrame,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Loaded> {
        ensure!(
            !frame.candidates.is_empty() && frame.candidates.len() <= 64,
            tr!(preview.object_shp_candidate_list_empty)
        );
        for name in &frame.candidates {
            check(cancelled)?;
            validate_name(name)?;
        }
        let name = frame
            .candidates
            .iter()
            .find(|name| self.manager.contains(name))
            .context(tr!(preview.mounted_assets_do_not_include_required))?;
        let fallback = if frame.fallback_iso_palette {
            PaletteSelection::Iso
        } else {
            PaletteSelection::Unit
        };
        self.decode_frame(
            &PreviewSelection {
                kind: AssetKind::Shp,
                name: name.clone(),
                index: frame.index,
                palette: frame
                    .palette
                    .clone()
                    .map_or_else(|| fallback.clone(), PaletteSelection::Named),
                options: PreviewOptions::default(),
            },
            Some(fallback),
            cancelled,
        )
    }

    pub fn decode(
        &mut self,
        selection: &PreviewSelection,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Loaded> {
        self.decode_frame(selection, None, cancelled)
    }

    fn decode_frame(
        &mut self,
        selection: &PreviewSelection,
        fallback: Option<PaletteSelection>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Loaded> {
        check(cancelled)?;
        let name = selection.name.trim();
        validate_name(name)?;
        ensure!(
            !matches!(
                selection.kind,
                AssetKind::Model | AssetKind::Audio | AssetKind::SoundBag | AssetKind::Video
            ),
            "This resource requires PreviewAction::Model3d or PreviewAction::Audio; Decode only accepts CPU images"
        );
        if matches!(selection.kind, AssetKind::Pcx | AssetKind::Picture) {
            return self.decode_raster(selection, cancelled);
        }
        self.release_picture_decoders();
        let def = definition(&self.source)?;
        let palette_name = match &selection.palette {
            PaletteSelection::Iso => def.iso_palette_name,
            PaletteSelection::Unit => def.unit_palette_name,
            PaletteSelection::Named(name) => name.trim(),
        };
        let fallback = fallback
            .map(|fallback| match fallback {
                PaletteSelection::Iso => def.iso_palette_name,
                _ => def.unit_palette_name,
            })
            .filter(|fallback| !palette_name.eq_ignore_ascii_case(fallback));
        let depth_only = selection.kind == AssetKind::Tmp && selection.options.tmp_depth;
        if selection.kind != AssetKind::Palette && !depth_only {
            validate_name(palette_name)?;
        }
        let mut wanted = BTreeMap::from([(name.to_ascii_lowercase(), self.limits.max_file_bytes)]);
        if selection.kind != AssetKind::Palette && !depth_only {
            wanted
                .entry(palette_name.to_ascii_lowercase())
                .and_modify(|v| *v = (*v).max(768))
                .or_insert(768);
        }
        if let Some(fallback) = fallback {
            wanted.entry(fallback.to_ascii_lowercase()).or_insert(768);
        }
        ensure!(
            wanted.values().sum::<usize>() <= self.limits.max_cached_bytes,
            tr!(preview.object_assets_exceed_total_preview_cache)
        );
        let additional = wanted
            .iter()
            .filter(|(name, _)| !self.retained.contains_key(*name))
            .map(|(_, bytes)| *bytes)
            .sum::<usize>();
        let retained = self.retained.values().sum::<usize>();
        if retained.saturating_add(additional) > self.limits.max_cached_bytes {
            // AssetManager keeps first-read loose bytes. Reopen its mappings,
            // not the verified ResourceView or directory catalog, to bound that
            // hidden cache even after browsing thousands of distinct files.
            self.reopen_sources()?;
        }
        self.retained.extend(wanted);
        let asset = self
            .manager
            .resolve_ref_bounded(name, self.limits.max_file_bytes)?
            .with_context(|| tr!(preview.asset_not_found_name_enter_known, name = name))?;
        check(cancelled)?;
        let (palette, palette_name, palette_source): (_, LocalizedString, _) =
            if selection.kind == AssetKind::Palette {
                (
                    Palette::from_bytes(asset.bytes)?,
                    name.into(),
                    asset.source_archive.to_owned(),
                )
            } else if depth_only {
                // Z-byte inspection is independent of any art palette.
                (
                    Palette::from_bytes(&[0; 768])?,
                    LocalizedString::new(|| tr!(preview.z_bytes_no_palette).to_owned()),
                    String::new(),
                )
            } else if self.view.is_none()
                && !matches!(selection.palette, PaletteSelection::Named(_))
                && !self.manager.contains(palette_name)
            {
                // An isolated archive may not include the game's theater palettes.
                let gray = std::array::from_fn::<_, 768, _>(|i| ((i / 3) / 4) as u8);
                (
                    Palette::from_bytes(&gray)?,
                    LocalizedString::new(|| tr!(preview.mix_grayscale).to_owned()),
                    String::new(),
                )
            } else {
                let read = |name: &str| -> Result<(Palette, String)> {
                    let resolved = self
                        .manager
                        .resolve_ref_bounded(name, 768)?
                        .with_context(|| tr!(common.palette_not_found_name, name = name))?;
                    let palette = Palette::from_bytes(resolved.bytes)
                        .with_context(|| tr!(preview.failed_parse_palette_name, name = name))?;
                    Ok((palette, resolved.source_archive.into()))
                };
                match read(palette_name) {
                    Ok((colors, source)) => (colors, palette_name.into(), source),
                    Err(error) => {
                        let Some(fallback) = fallback else {
                            return Err(error);
                        };
                        check(cancelled)?;
                        let (colors, source) = read(fallback)?;
                        (colors, fallback.into(), source)
                    }
                }
            };
        let mut loaded = if selection.kind == AssetKind::Tmp
            && (selection.options.tmp_template || selection.options.tmp_depth)
        {
            let frame = terrain::decode(
                asset.bytes,
                selection.index,
                &palette,
                selection.options.tmp_template,
                selection.options.tmp_depth,
                self.limits,
                cancelled,
            )?;
            let mut loaded = raster_backend::loaded_raster(
                selection,
                picture::RasterFrame {
                    size: frame.size,
                    rgba: frame.rgba,
                    indices: frame.indices,
                    count: frame.count,
                    index: frame.index,
                    delay_ms: None,
                    embedded_palette: false,
                },
            );
            loaded.metadata.offset = frame.offset;
            loaded.metadata.available_indices = frame.available;
            loaded.metadata.view_note = LocalizedString::new(|| {
                if selection.options.tmp_depth {
                    tr!(preview.tmp_depth_grayscale_values_indicate_depth)
                } else {
                    tr!(preview.tmp_complete_template)
                }
                .to_owned()
            });
            loaded
        } else {
            decode::decode(asset.bytes, selection, &palette, self.limits, cancelled)
                .with_context(|| tr!(preview.could_not_preview_name, name = name))?
        };
        loaded.metadata.name = name.into();
        loaded.metadata.source = asset.source_archive.into();
        loaded.metadata.palette_source = palette_source.clone();
        loaded.image.info = AssetInfo {
            name: name.into(),
            source: asset.source_archive.into(),
            palette: palette_name.to_string(),
            palette_source,
            index: loaded.metadata.index,
            count: loaded.metadata.count,
            offset: if selection.kind == AssetKind::Tmp {
                [0, 0]
            } else {
                loaded.metadata.offset
            },
            width: loaded.image.width,
            height: loaded.image.height,
        };
        loaded.metadata.palette = palette_name;
        loaded.catalog = self.catalog.clone();
        check(cancelled)?;
        Ok(loaded)
    }
}

fn definition(source: &PreviewSource) -> Result<&'static TheaterDef> {
    theater_def(&source.theater).with_context(|| {
        tr!(
            preview.unknown_asset_theater_theater,
            theater = source.theater
        )
    })
}

fn open_manager(source: &PreviewSource, view: &ResourceView, root: &Path) -> Result<AssetManager> {
    let overlay = (root != view.directory).then_some(root);
    let mut manager = AssetManager::with_mod_and_ares(
        &view.directory,
        overlay,
        MediaArchiveMode::STOCK_DIGITAL,
        view.ares,
        &Default::default(),
    )
    .context(tr!(preview.cannot_open_preview_archives))?;
    if let Some(config) = &source.resources {
        manager.set_npatch_setting(config.npatch.extension_setting());
        manager.set_kratos_setting(config.kratos.extension_setting());
        manager.set_phobos_setting(config.phobos.extension_setting());
    }
    manager = manager.with_selected_ini_roots(
        view.ini_config()
            .resolve(|_| true)
            .map_err(anyhow::Error::msg)?,
    );
    let def = definition(source)?;
    // Activate archive search only: do NOT require theater INI, ISO/UNIT
    // palettes, a scene Catalog, or a valid TMP merely to preview one SHP.
    manager.activate_theater_archives(&source.theater, def.mix_archives)?;
    if source.bundled_ice {
        ensure!(
            source.theater.eq_ignore_ascii_case("SNOW"),
            tr!(preview.vera_ice_assets_require_snow_theater)
        );
        vera20k_core::map::theater::load_theater_with_bundled_ice(
            &mut manager,
            &source.theater,
            true,
            false,
        )?
        .context(tr!(preview.cannot_mount_vera_ice_assets_map))?;
    }
    Ok(manager)
}

pub(super) fn check(cancelled: &dyn Fn() -> bool) -> Result<()> {
    ensure!(!cancelled(), tr!(preview.asset_preview_request_canceled));
    Ok(())
}

fn validate_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty() && name.len() <= 512,
        tr!(preview.asset_name_empty_exceeds_512_bytes)
    );
    ensure!(
        !name.chars().any(char::is_control)
            && !name.contains(':')
            && !name.starts_with(['/', '\\'])
            && !name.split(['/', '\\']).any(|part| part == ".."),
        tr!(preview.invalid_asset_name_name, name = name)
    );
    Ok(())
}

struct CatalogBuilder<'a> {
    manager: &'a AssetManager,
    archives: Vec<(Arc<str>, &'a MixArchive)>,
    loose: BTreeSet<String>,
    hints: BTreeMap<i32, String>,
    disk_mixes: Vec<PathBuf>,
    entries: BTreeMap<String, (AssetKind, CatalogSource)>,
    limits: PreviewLimits,
    scanned: usize,
    truncated: bool,
}
impl<'a> CatalogBuilder<'a> {
    fn new(manager: &'a AssetManager, limits: PreviewLimits) -> Self {
        Self {
            manager,
            archives: manager
                .registered_archives()
                .map(|(name, mix)| (Arc::from(name), mix))
                .collect(),
            loose: BTreeSet::new(),
            hints: BTreeMap::new(),
            disk_mixes: Vec::new(),
            entries: BTreeMap::new(),
            limits,
            scanned: 0,
            truncated: false,
        }
    }

    fn scan_root(
        &mut self,
        root: &Path,
        notes: &mut Vec<ra2_map_i18n::Message>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<()> {
        check(cancelled)?;
        // A file in the 16th nested directory is at entry depth 17.
        // Keep all levels open to avoid buffering unscanned siblings.
        let mut walk = walkdir::WalkDir::new(root)
            .min_depth(1)
            .max_depth(17)
            .max_open(18)
            .into_iter();
        while let Some(entry) = walk.next() {
            check(cancelled)?;
            if !self.step() {
                break;
            }
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    if let Some(path) = error.path() {
                        notes.push(deferred!(
                            preview.cannot_list_path_error,
                            path = path.display(),
                            error = error
                        ));
                    }
                    continue;
                }
            };
            let directory = entry.path().parent().unwrap_or(root);
            let loose_root =
                self.manager.mod_dir() == Some(directory) || directory == self.manager.ra2_dir();
            let kind = entry.file_type();
            if kind.is_dir() && loose_root {
                walk.skip_current_dir();
            } else if kind.is_file() || kind.is_symlink() {
                // Only the two nonrecursive roots supply loose files.
                // Configured source trees also contain hints for generated MIXes.
                let name = entry
                    .path()
                    .strip_prefix(root)?
                    .to_string_lossy()
                    .replace('\\', "/");
                if loose_root && name.to_ascii_lowercase().ends_with(".mix") {
                    self.disk_mixes.push(entry.into_path());
                }
                if loose_root && AssetKind::from_name(&name).is_some() {
                    self.loose.insert(name.to_ascii_lowercase());
                }
                self.add(&name);
            }
        }
        Ok(())
    }

    fn step(&mut self) -> bool {
        if self.scanned >= self.limits.max_scan_entries {
            self.truncated = true;
            false
        } else {
            self.scanned += 1;
            true
        }
    }
    // Match the manager's loose-first, then first-registered MIX lookup.
    // resolve_ref would read and retain payloads for the whole catalog.
    fn source(&self, name: &str) -> Option<CatalogSource> {
        if !self.manager.contains(name) {
            return None;
        }
        if !self.loose.contains(name) {
            let id = mix_hash(name);
            if let Some((source, _)) = self.archives.iter().find(|(_, mix)| mix.contains_id(id)) {
                return Some(CatalogSource::Mix(source.clone()));
            }
        }
        Some(CatalogSource::Loose)
    }

    fn add(&mut self, name: &str) {
        let name = name.trim().replace('\\', "/").to_ascii_lowercase();
        if validate_name(&name).is_err() {
            return;
        }
        let Some(kind) = AssetKind::from_name(&name) else {
            return;
        };
        if self.hints.len() < self.limits.max_scan_entries {
            self.hints
                .entry(mix_hash(&name))
                .or_insert_with(|| name.clone());
        }
        if self.entries.contains_key(&name) {
            return;
        }
        let source = if kind == AssetKind::Picture {
            vera20k_core::assets::picture_file::find_picture(&name, |candidate| {
                self.source(candidate)
            })
            .map(|(_, source)| source)
        } else {
            self.source(&name)
        };
        let Some(source) = source else { return };
        if self.entries.len() >= self.limits.max_catalog_entries {
            self.truncated = true;
            return;
        }
        self.entries.insert(name, (kind, source));
    }
}

type ArchiveMap = BTreeMap<Arc<str>, MixArchive>;

fn build_catalog(
    manager: &AssetManager,
    source: &PreviewSource,
    file: Option<&Path>,
    limits: PreviewLimits,
    cancelled: &dyn Fn() -> bool,
) -> Result<(PreviewCatalog, ArchiveMap)> {
    let mut builder = CatalogBuilder::new(manager, limits);
    let mut notes = vec![deferred!(preview.catalog_lists_known_names_resolved_enter)];
    // Nonrecursive, like the engine's loose-file catalog. Materialized overlays
    // expose loadable relative names; original configured trees also recover
    // known TMP names packed into generated terrain archives.
    let mut roots: Vec<PathBuf> = std::iter::once(manager.ra2_dir())
        .chain(manager.mod_dir())
        .filter(|path| !path.as_os_str().is_empty())
        .map(Path::to_owned)
        .collect();
    if let Some(config) = &source.resources {
        roots.extend(
            config
                .paths(&source.directory)?
                .directories()
                .map(|(_, path)| path.clone()),
        );
    }
    let mut seen_roots = BTreeSet::new();
    for root in roots {
        if !seen_roots.insert(root.clone()) {
            continue;
        }
        builder.scan_root(&root, &mut notes, cancelled)?;
    }
    let def = definition(source)?;
    for (_, def) in THEATER_DEFS {
        for name in [
            def.iso_palette_name,
            def.unit_palette_name,
            def.theater_palette_name,
        ] {
            builder.add(name);
        }
    }
    for name in [
        "cameo.pal",
        "anim.pal",
        "mousepal.pal",
        "palette.pal",
        "gi.shp",
        "mouse.shp",
        "mouse.sha",
        "pips.shp",
        "clock.shp",
        "audio.bag",
        "audio.idx",
        "audiomd.bag",
        "audiomd.idx",
    ] {
        builder.add(name);
    }
    if manager.ships_ares() {
        for stem in
            std::iter::once("ares".to_owned()).chain((1..100).map(|i| format!("audio{i:02}")))
        {
            check(cancelled)?;
            for extension in ["bag", "idx"] {
                builder.add(&format!("{stem}.{extension}"));
            }
        }
    }
    let theater_ini = manager.ini_roots().theater_ini(def.control_name);
    // Bounds are checked before the engine parses any INI. A broken discovery
    // source becomes a note, not a reason to disable manual-name decoding.
    for name in [
        theater_ini.as_str(),
        manager.ini_roots().art(),
        manager.ini_roots().rules(),
        manager.ini_roots().sound(),
        manager.ini_roots().eva(),
        manager.ini_roots().theme(),
        "theme.ini",
    ] {
        if manager.ra2_dir().as_os_str().is_empty() {
            break;
        }
        check(cancelled)?;
        let bytes = match manager.resolve_ref_bounded(name, limits.max_file_bytes.min(2 << 20)) {
            Ok(Some(asset)) => asset.bytes,
            Ok(None) => {
                notes.push(deferred!(
                    preview.catalog_index_name_missing_enter_name,
                    name = name
                ));
                continue;
            }
            Err(error) => {
                notes.push(deferred!(
                    preview.skipping_catalog_index_name_error,
                    name = name,
                    error = error
                ));
                continue;
            }
        };
        if name == theater_ini {
            // The engine's standalone TilesetLookup parser is test-only.
            // These are bounded filename hints, not a duplicate terrain registry:
            // production IniFile typed readers still own INI/native string rules.
            let _dialect = vera20k_core::rules::ares_switch::read_ares_way(manager.ships_ares());
            match IniFile::from_bytes(bytes) {
                Ok(mut ini) => {
                    if source.bundled_ice {
                        let (_, definitions) = vera20k_core::assets::ice_pack::load()
                            .context(tr!(preview.cannot_read_tileset_name_pinned_vera))?;
                        ini.merge(&IniFile::from_bytes(&definitions)?);
                    }
                    for ordinal in 0..limits.max_scan_entries {
                        check(cancelled)?;
                        if !builder.step() {
                            break;
                        }
                        let section_name = format!("TileSet{ordinal:04}");
                        let Some(section) = ini.section(&section_name) else {
                            if source.bundled_ice {
                                continue;
                            }
                            break;
                        };
                        let count = section.read_int("TilesInSet", -1);
                        if count == -1 {
                            if source.bundled_ice {
                                continue;
                            }
                            break;
                        }
                        let stem = section.read_name("FileName", 0x40).unwrap_or("");
                        if stem.is_empty() {
                            continue;
                        }
                        for index in 1..=count.max(0) {
                            if !builder.step() {
                                break;
                            }
                            builder.add(&format!("{stem}{index:02}.{}", def.extension));
                        }
                    }
                }
                Err(error) => notes.push(deferred!(
                    preview.invalid_terrain_catalog_index_name_error,
                    name = name,
                    error = error
                )),
            }
        } else {
            let _dialect = vera20k_core::rules::ares_switch::read_ares_way(manager.ships_ares());
            match IniFile::from_bytes(bytes) {
                Ok(ini) => {
                    for section_name in ini.section_names() {
                        check(cancelled)?;
                        if !builder.step() {
                            break;
                        }
                        builder.add(&format!("{section_name}.shp"));
                        for suffix in ["", "tur", "barl"] {
                            builder.add(&format!("{section_name}{suffix}.vxl"));
                        }
                        if let Some(section) = ini.section(section_name) {
                            for (key, value) in section.raw_entries() {
                                if !builder.step() {
                                    break;
                                }
                                if ["Sound", "Sounds"]
                                    .iter()
                                    .any(|candidate| key.eq_ignore_ascii_case(candidate))
                                {
                                    // Filename hints only. Playback selection and sample
                                    // admission continue to belong to the core registry.
                                    for token in
                                        value.split(|c: char| c == ',' || c.is_ascii_whitespace())
                                    {
                                        if !builder.step() {
                                            break;
                                        }
                                        let token = token.trim().trim_start_matches(['$', '#']);
                                        if token.is_empty() {
                                            continue;
                                        }
                                        builder.add(token);
                                        for extension in ["wav", "aud", "opus"] {
                                            builder.add(&format!("{token}.{extension}"));
                                        }
                                    }
                                }
                                for token in value.split(',') {
                                    if !builder.step() {
                                        break;
                                    }
                                    builder.add(token);
                                    if ["Image", "Cameo", "AltCameo"]
                                        .iter()
                                        .any(|candidate| key.eq_ignore_ascii_case(candidate))
                                        && !token.contains('.')
                                    {
                                        builder.add(&format!("{}.shp", token.trim()));
                                        for suffix in ["", "tur", "barl"] {
                                            builder.add(&format!("{}{suffix}.vxl", token.trim()));
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                Err(error) => notes.push(deferred!(
                    preview.invalid_object_catalog_index_name_error,
                    name = name,
                    error = error
                )),
            }
        }
    }
    // Embedded XCC local databases are name hints only, never an alternate VFS.
    for (_, archive) in manager.registered_archives() {
        check(cancelled)?;
        if let Some(bytes) = archive.get_by_name("local mix database.dat") {
            if bytes.len() > limits.max_file_bytes {
                notes.push(deferred!(preview.skipped_oversized_mix_local_name_table));
                continue;
            }
            for token in bytes.split(|b| *b == 0) {
                check(cancelled)?;
                if !builder.step() {
                    break;
                }
                if let Ok(name) = std::str::from_utf8(token) {
                    builder.add(name);
                }
            }
        }
    }
    let (mixes, archives) = builder.index_mixes(file, cancelled, &mut notes)?;
    if builder.truncated {
        notes.push(deferred!(preview.catalog_scan_entry_limit_reached_still));
    }
    Ok((
        PreviewCatalog {
            mixes,
            entries: builder
                .entries
                .into_iter()
                .map(|(name, (kind, source))| CatalogEntry { name, kind, source })
                .collect(),
            truncated: builder.truncated,
            notes,
        },
        archives,
    ))
}

#[cfg(test)]
mod scan_tests {
    use super::*;
    use std::fs;

    #[test]
    fn configured_tree_limits_depth_and_charges_directories_to_the_scan_budget() {
        let root = tempfile::tempdir().unwrap();
        let prefix = "a/".repeat(16);
        let last = root.path().join(&prefix);
        fs::create_dir_all(last.join("extra")).unwrap();
        fs::write(last.join("unit.shp"), []).unwrap();
        fs::write(last.join("extra/deeper.shp"), []).unwrap();
        let manager = AssetManager::from_archives_only(Vec::new());
        let mut builder = CatalogBuilder::new(&manager, PreviewLimits::default());
        let mut notes = Vec::new();
        builder
            .scan_root(root.path(), &mut notes, &|| false)
            .unwrap();
        assert!(notes.is_empty());
        assert_eq!(builder.scanned, 18);
        assert_eq!(
            builder.hints.into_values().collect::<Vec<_>>(),
            [format!("{prefix}unit.shp")]
        );

        let limits = PreviewLimits {
            max_scan_entries: 16,
            ..Default::default()
        };
        let mut limited = CatalogBuilder::new(&manager, limits);
        limited
            .scan_root(root.path(), &mut notes, &|| false)
            .unwrap();
        assert!(limited.truncated);
        assert_eq!(limited.scanned, 16);
        assert!(limited.hints.is_empty());
    }
}
