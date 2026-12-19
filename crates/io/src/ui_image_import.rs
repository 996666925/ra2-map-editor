//! Map-local PNG imports. Source images and game/Mod installations are never edited.
use anyhow::{Context, Result, ensure};
use ra2_map_assets::map_resources::{MapResources, ResourcePath};
use ra2_map_i18n::tr;
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
};
use vera20k_core::assets::pcx_file::encode_direct_rgb;

const MAX_BYTES: u64 = 64 * 1024 * 1024;
const MAX_EDGE: u32 = 4096;

pub struct ImportedImage {
    pub name: String,
    pub folder: PathBuf,
    pub partial_alpha: bool,
}

pub struct ConvertedImage {
    pub bytes: Vec<u8>,
    pub partial_alpha: bool,
}

/// PCX has binary magenta transparency, not alpha. Preserve opaque colours
/// (including nearly-magenta) and explicitly report quantized partial alpha.
pub fn convert_png(bytes: &[u8]) -> Result<ConvertedImage> {
    ensure!(
        bytes.len() as u64 <= MAX_BYTES,
        tr!(files.png_exceeds_64_mib)
    );
    let mut reader =
        image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_EDGE);
    limits.max_image_height = Some(MAX_EDGE);
    limits.max_alloc = Some(MAX_BYTES);
    reader.limits(limits);
    let rgba = reader
        .decode()
        .context(tr!(files.failed_read_png_maximum_4096_4096))?
        .to_rgba8();
    let (width, height) = rgba.dimensions();
    ensure!(
        width > 0 && height > 0 && width <= MAX_EDGE && height <= MAX_EDGE,
        tr!(files.image_dimensions_between_1_4096_pixels)
    );
    let mut partial_alpha = false;
    let mut rgb = Vec::with_capacity(width as usize * height as usize * 3);
    for pixel in rgba.pixels() {
        let [r, g, b, a] = pixel.0;
        partial_alpha |= a != 0 && a != 255;
        let color = if a < 128 {
            [255, 0, 255]
        } else if [r, g, b] == [255, 0, 255] {
            // Exact opaque magenta must not accidentally become transparent.
            [255, 0, 254]
        } else {
            [r, g, b]
        };
        rgb.extend(color);
    }
    let bytes = encode_direct_rgb(width as u16, height as u16, &rgb)?;
    ensure!(
        bytes.len() as u64 <= MAX_BYTES,
        tr!(files.converted_pcx_exceeds_64_mib)
    );
    Ok(ConvertedImage {
        bytes,
        partial_alpha,
    })
}

/// Keep imported images above map overlays, without altering their ordering.
/// Both the saved sidecar and an open resource-settings draft use this helper.
pub fn attach_folder(config: &mut MapResources, folder: &Path) {
    config.high_priority.retain(|entry| entry.path != folder);
    config.high_priority.insert(0, ResourcePath::map(folder));
}

/// Frozen PNG conversion and publication targets. Preparation never creates files.
pub struct PreparedImageImport {
    pub name: String,
    pub folder: PathBuf,
    pub path: PathBuf,
    pub map: PathBuf,
    pub source: PathBuf,
    pub bytes: Vec<u8>,
    pub size: [u32; 2],
    pub partial_alpha: bool,
    source_digest: String,
    map_digest: String,
    sidecar_digest: Option<String>,
    target_digest: Option<String>,
    sidecar_bytes: Vec<u8>,
}
fn digest(bytes: &[u8]) -> String {
    vera20k_core::util::sha256::sha256_hex(bytes)
}
fn bounded(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?.take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= limit,
        tr!(files.import_input_exceeds_byte_budget)
    );
    Ok(bytes)
}
fn optional_digest(path: &Path, limit: u64) -> Result<Option<String>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            ensure!(
                metadata.is_file() && !metadata.file_type().is_symlink(),
                tr!(files.import_path_regular_file)
            );
            Ok(Some(digest(&bounded(path, limit)?)))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}
// Existing directories must remain inside the selected map; absent ones stay absent in prepare.
fn local_folder(map: &Path) -> Result<PathBuf> {
    let parent = map.parent().context(tr!(files.map_no_parent))?;
    let mut name = map
        .file_name()
        .context(tr!(files.map_no_filename))?
        .to_os_string();
    name.push(".assets");
    let assets = parent.join(name);
    let assets = if assets.exists() {
        let actual = assets.canonicalize()?;
        ensure!(
            actual.starts_with(parent) && actual != parent && actual.is_dir(),
            tr!(files.map_assets_directory_escapes_map_directory)
        );
        actual
    } else {
        assets
    };
    let folder = assets.join("ui");
    if folder.exists() {
        let actual = folder.canonicalize()?;
        ensure!(
            actual.starts_with(&assets) && actual != assets && actual.is_dir(),
            tr!(files.ui_directory_escapes_map_assets)
        );
        Ok(actual)
    } else {
        Ok(folder)
    }
}
impl PreparedImageImport {
    pub fn prepare(source: &Path, map: &Path, reserved: &[String]) -> Result<Self> {
        ensure!(map.is_file(), tr!(files.save_map_before_importing_images));
        let map = map.canonicalize()?;
        let source = source.canonicalize()?;
        let input = bounded(&source, MAX_BYTES)?;
        let source_digest = digest(&input);
        let converted = convert_png(&input)?;
        let image = vera20k_core::assets::pcx_file::PcxFile::from_bytes(&converted.bytes)?;
        let size = [u32::from(image.width), u32::from(image.height)];
        let sidecar = MapResources::sidecar(&map);
        let sidecar_digest = optional_digest(&sidecar, 65536)?;
        let mut config = MapResources::read(&map)?.unwrap_or_default();
        ensure!(
            optional_digest(&sidecar, 65536)? == sidecar_digest,
            tr!(files.resource_sidecar_changed_preparing)
        );
        let folder = local_folder(&map)?;
        let stem: String = source
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("image")
            .chars()
            .take(24)
            .map(|ch| {
                if ch.is_ascii_alphanumeric() {
                    ch.to_ascii_lowercase()
                } else {
                    '_'
                }
            })
            .collect();
        let stem = stem.trim_matches('_');
        let stem = if stem.is_empty() { "image" } else { stem };
        let hash = ra2_map_assets::profile::hash(&converted.bytes);
        let prefix = format!("mui_{stem}_{hash:016x}");
        let reserved: BTreeSet<_> = reserved
            .iter()
            .map(|name| name.to_ascii_lowercase())
            .collect();
        let mut selected = None;
        for suffix in 0..1000 {
            let name = if suffix == 0 {
                format!("{prefix}.pcx")
            } else {
                format!("{prefix}_{suffix}.pcx")
            };
            let path = folder.join(&name);
            let existing = optional_digest(&path, MAX_BYTES)?;
            if existing.as_deref() == Some(digest(&converted.bytes).as_str()) {
                selected = Some((name, path, existing));
                break;
            }
            if existing.is_some() || reserved.contains(&name) {
                continue;
            }
            selected = Some((name, path, None));
            break;
        }
        let (name, path, target_digest) =
            selected.context(tr!(files.could_not_find_unused_filename_imported))?;
        attach_folder(&mut config, &folder);
        let sidecar_bytes = config.stored_bytes_with_pending_directory(&map, &folder)?;
        let map_digest =
            optional_digest(&map, 256 * 1024 * 1024)?.context(tr!(files.map_disappeared))?;
        let prepared = Self {
            name,
            folder,
            path,
            map,
            source,
            bytes: converted.bytes,
            size,
            partial_alpha: converted.partial_alpha,
            source_digest,
            map_digest,
            sidecar_digest,
            target_digest,
            sidecar_bytes,
        };
        prepared.check()?;
        Ok(prepared)
    }
    pub fn sidecar(&self) -> PathBuf {
        MapResources::sidecar(&self.map)
    }
    pub fn output(&self) -> serde_json::Value {
        serde_json::json!({"operation":"import_ui_png","name":self.name,"path":self.path,"folder":self.folder,"sidecar":self.sidecar(),"size":self.size,"partial_alpha":self.partial_alpha,"png_sha256":self.source_digest,"pcx_sha256":digest(&self.bytes),"sidecar_sha256":digest(&self.sidecar_bytes),"resource_refresh_required":true,"binding_tool":"map_ui_edit.art_reference","undo_policy":"file_effects_not_map_history"})
    }
    pub fn check(&self) -> Result<()> {
        ensure!(
            optional_digest(&self.source, MAX_BYTES)?.as_ref() == Some(&self.source_digest),
            tr!(files.png_source_changed_after_preparation)
        );
        ensure!(
            optional_digest(&self.map, 256 * 1024 * 1024)?.as_ref() == Some(&self.map_digest),
            tr!(files.map_file_changed_after_preparation)
        );
        ensure!(
            optional_digest(&self.sidecar(), 65536)? == self.sidecar_digest,
            tr!(files.resource_sidecar_changed_after_preparation)
        );
        ensure!(
            local_folder(&self.map)? == self.folder,
            tr!(files.ui_import_folder_changed_after_preparation)
        );
        ensure!(
            optional_digest(&self.path, MAX_BYTES)? == self.target_digest,
            tr!(files.pcx_destination_changed_after_preparation)
        );
        Ok(())
    }
    pub fn apply(self) -> Result<ImportedImage> {
        self.check()?;
        fs::create_dir_all(&self.folder)?;
        ensure!(
            local_folder(&self.map)? == self.folder,
            tr!(files.ui_import_folder_changed_during_publication)
        );
        let created = self.target_digest.is_none();
        if created {
            let mut temp = tempfile::NamedTempFile::new_in(&self.folder)?;
            temp.write_all(&self.bytes)?;
            temp.as_file().sync_all()?;
            self.check()?;
            temp.persist_noclobber(&self.path).map_err(|e| e.error)?;
        }
        let result = (|| -> Result<()> {
            ensure!(
                optional_digest(&self.source, MAX_BYTES)?.as_ref() == Some(&self.source_digest),
                tr!(files.png_source_changed_during_publication)
            );
            ensure!(
                optional_digest(&self.map, 256 * 1024 * 1024)?.as_ref() == Some(&self.map_digest),
                tr!(files.map_file_changed_during_publication)
            );
            ensure!(
                optional_digest(&self.sidecar(), 65536)? == self.sidecar_digest,
                tr!(files.resource_sidecar_changed_during_publication)
            );
            ensure!(
                optional_digest(&self.path, MAX_BYTES)?.as_deref()
                    == Some(digest(&self.bytes).as_str()),
                tr!(files.published_pcx_changed_during_publication)
            );
            let parent = self.map.parent().unwrap();
            let mut temp = tempfile::NamedTempFile::new_in(parent)?;
            temp.write_all(&self.sidecar_bytes)?;
            temp.as_file().sync_all()?;
            ensure!(
                optional_digest(&self.sidecar(), 65536)? == self.sidecar_digest,
                tr!(files.resource_sidecar_changed_before_publication)
            );
            ensure!(
                local_folder(&self.map)? == self.folder,
                tr!(files.ui_folder_changed_before_sidecar_publication)
            );
            ensure!(
                optional_digest(&self.map, 256 * 1024 * 1024)?.as_ref() == Some(&self.map_digest),
                tr!(files.map_changed_before_sidecar_publication)
            );
            ensure!(
                optional_digest(&self.path, MAX_BYTES)?.as_deref()
                    == Some(digest(&self.bytes).as_str()),
                tr!(files.pcx_changed_before_sidecar_publication)
            );
            temp.persist(self.sidecar()).map_err(|e| e.error)?;
            Ok(())
        })();
        if let Err(error) = result {
            if created
                && optional_digest(&self.path, MAX_BYTES)
                    .ok()
                    .flatten()
                    .as_deref()
                    == Some(digest(&self.bytes).as_str())
            {
                let _ = fs::remove_file(&self.path);
            }
            return Err(error);
        }
        Ok(ImportedImage {
            name: self.name,
            folder: self.folder,
            partial_alpha: self.partial_alpha,
        })
    }
}
pub fn import_png(source: &Path, map: &Path, reserved: &[String]) -> Result<ImportedImage> {
    PreparedImageImport::prepare(source, map, reserved)?.apply()
}

#[cfg(test)]
mod tests {
    use super::*;
    use vera20k_core::assets::pcx_file::PcxFile;

    fn png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::write_buffer_with_format(
            &mut out,
            rgba,
            width,
            height,
            image::ExtendedColorType::Rgba8,
            image::ImageFormat::Png,
        )
        .unwrap();
        out.into_inner()
    }

    #[test]
    fn prepared_import_is_frozen_zero_write_and_checks_every_external_input() {
        for changed in ["source", "map", "sidecar", "target"] {
            let root = tempfile::tempdir().unwrap();
            let map = root.path().join("test.map");
            let source = root.path().join("test.png");
            fs::write(&map, b"[Basic]\r\nName=original\r\n").unwrap();
            fs::write(&source, png(2, 1, &[1, 2, 3, 255, 4, 5, 6, 127])).unwrap();
            let prepared = PreparedImageImport::prepare(&source, &map, &[]).unwrap();
            assert!(!prepared.folder.exists());
            assert!(!prepared.sidecar().exists());
            assert_eq!(prepared.size, [2, 1]);
            assert!(prepared.partial_alpha);
            let path = match changed {
                "source" => source,
                "map" => map,
                "sidecar" => prepared.sidecar(),
                _ => {
                    fs::create_dir_all(&prepared.folder).unwrap();
                    prepared.path.clone()
                }
            };
            fs::write(&path, b"external content").unwrap();
            let output = prepared.path.clone();
            let sidecar = prepared.sidecar();
            assert!(prepared.check().is_err(), "{changed}");
            assert!(prepared.apply().is_err(), "{changed}");
            assert_eq!(fs::read(&path).unwrap(), b"external content");
            if changed != "target" {
                assert!(!output.exists());
            }
            if changed != "sidecar" {
                assert!(!sidecar.exists());
            }
        }
    }

    #[test]
    fn prepared_import_publishes_exact_bytes_and_relative_config_then_reuses_content() {
        let root = tempfile::tempdir().unwrap();
        let map = root.path().join("test.map");
        let source = root.path().join("test.png");
        fs::write(&map, b"[Basic]\r\nName=original\r\n").unwrap();
        fs::write(&source, png(1, 1, &[7, 8, 9, 255])).unwrap();
        let prepared = PreparedImageImport::prepare(&source, &map, &[]).unwrap();
        let bytes = prepared.bytes.clone();
        let path = prepared.path.clone();
        let sidecar = prepared.sidecar();
        let config = prepared.sidecar_bytes.clone();
        let name = prepared.name.clone();
        prepared.apply().unwrap();
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_eq!(fs::read(&sidecar).unwrap(), config);
        assert!(
            !String::from_utf8(config)
                .unwrap()
                .contains(&root.path().display().to_string().replace('\\', "\\\\"))
        );
        let prepared =
            PreparedImageImport::prepare(&source, &map, std::slice::from_ref(&name)).unwrap();
        assert_eq!(prepared.name, name);
        assert!(prepared.target_digest.is_some());
        prepared.apply().unwrap();
        assert_eq!(fs::read(&path).unwrap(), bytes);
        let decoded = PcxFile::from_bytes(&bytes).unwrap();
        assert_eq!(decoded.to_rgba(None), [7, 8, 9, 255]);
    }

    #[test]
    fn conversion_preserves_colors_and_dimensions_and_handles_binary_transparency() {
        let out = convert_png(&png(
            5,
            1,
            &[
                10, 20, 30, 255, 1, 2, 3, 0, 255, 0, 255, 255, 40, 50, 60, 127, 70, 80, 90, 128,
            ],
        ))
        .unwrap();
        assert!(out.partial_alpha);
        let pcx = PcxFile::from_bytes(&out.bytes).unwrap();
        assert_eq!((pcx.width, pcx.height), (5, 1));
        assert_eq!(
            pcx.to_rgba(None),
            [
                10, 20, 30, 255, 255, 0, 255, 255, 255, 0, 254, 255, 255, 0, 255, 255, 70, 80, 90,
                255
            ]
        );
        assert!(
            !convert_png(&png(1, 1, &[1, 2, 3, 255]))
                .unwrap()
                .partial_alpha
        );
    }

    #[test]
    fn invalid_and_oversized_images_are_rejected_without_creating_assets() {
        assert!(convert_png(b"not a PNG").is_err());
        assert!(convert_png(&png(4097, 1, &[0, 0, 0, 255].repeat(4097))).is_err());
        let root = tempfile::tempdir().unwrap();
        let map = root.path().join("test.yrm");
        fs::write(&map, b"map").unwrap();
        let source = root.path().join("broken.png");
        fs::write(&source, b"broken").unwrap();
        assert!(import_png(&source, &map, &[]).is_err());
        assert!(!root.path().join("test.yrm.assets").exists());
        assert!(!MapResources::sidecar(&map).exists());
    }

    #[test]
    fn import_is_map_local_repeatable_and_preserves_existing_resources() {
        let root = tempfile::tempdir().unwrap();
        let map = root.path().join("mission.yrm");
        fs::write(&map, b"unchanged map").unwrap();
        let source = root.path().join("中文 图标.png");
        let bytes = png(3, 1, &[5, 6, 7, 255].repeat(3));
        fs::write(&source, &bytes).unwrap();
        let old = root.path().join("mod");
        fs::create_dir(&old).unwrap();
        let config = MapResources {
            directories: vec![ResourcePath::map(old.canonicalize().unwrap())],
            ini: [("rules".into(), "custom.ini".into())].into(),
            ..Default::default()
        };
        config.write(&map).unwrap();
        let first = import_png(&source, &map, &[]).unwrap();
        let again = import_png(&source, &map, std::slice::from_ref(&first.name)).unwrap();
        assert_eq!(first.name, again.name);
        assert!(first.name.is_ascii());
        assert_eq!(fs::read(&source).unwrap(), bytes);
        assert_eq!(fs::read(&map).unwrap(), b"unchanged map");
        let loaded = MapResources::read(&map).unwrap().unwrap();
        assert_eq!(loaded.directories, config.directories);
        assert_eq!(loaded.ini, config.ini);
        assert_eq!(loaded.high_priority.len(), 1);
        let stored: serde_json::Value =
            serde_json::from_slice(&fs::read(MapResources::sidecar(&map)).unwrap()).unwrap();
        assert!(!Path::new(stored["high_priority"][0]["path"].as_str().unwrap()).is_absolute());
        assert!(fs::read_dir(old).unwrap().next().is_none());
    }

    #[test]
    fn imports_do_not_overwrite_conflicting_files_or_reserved_resource_names() {
        let root = tempfile::tempdir().unwrap();
        let map = root.path().join("test.yrm");
        fs::write(&map, b"map").unwrap();
        let source = root.path().join("icon.png");
        fs::write(&source, png(1, 1, &[10, 20, 30, 255])).unwrap();
        let first = import_png(&source, &map, &[]).unwrap();
        fs::write(first.folder.join(&first.name), b"existing user asset").unwrap();
        let second = import_png(&source, &map, &[]).unwrap();
        assert_ne!(first.name, second.name);
        assert_eq!(
            fs::read(first.folder.join(&first.name)).unwrap(),
            b"existing user asset"
        );
        assert!(PcxFile::from_bytes(&fs::read(second.folder.join(&second.name)).unwrap()).is_ok());

        let other = root.path().join("other.yrm");
        fs::write(&other, b"map").unwrap();
        let reserved = import_png(&source, &other, std::slice::from_ref(&first.name)).unwrap();
        assert_ne!(first.name, reserved.name);
        assert!(!reserved.folder.join(&first.name).exists());
    }

    #[test]
    fn broken_resource_configuration_is_not_replaced_by_an_import() {
        let root = tempfile::tempdir().unwrap();
        let map = root.path().join("test.yrm");
        fs::write(&map, b"map").unwrap();
        let sidecar = MapResources::sidecar(&map);
        fs::write(&sidecar, b"invalid JSON").unwrap();
        let source = root.path().join("icon.png");
        fs::write(&source, png(1, 1, &[10, 20, 30, 255])).unwrap();
        assert!(import_png(&source, &map, &[]).is_err());
        assert_eq!(fs::read(&sidecar).unwrap(), b"invalid JSON");
        assert!(!root.path().join("test.yrm.assets").exists());
    }

    #[test]
    fn imported_pcx_is_available_to_the_real_playtest_resource_pipeline() {
        let game = ra2_map_assets::test_support::Fixture::with_startup_archives();
        let root = tempfile::tempdir().unwrap();
        let map = root.path().join("test.yrm");
        let bytes = ra2_map_document::test_support::fixture();
        fs::write(&map, &bytes).unwrap();
        let source = root.path().join("icon.png");
        fs::write(&source, png(2, 1, &[40, 80, 120, 255, 0, 0, 0, 0])).unwrap();
        let imported = import_png(&source, &map, &[]).unwrap();
        let folder = root.path().join("session");
        fs::create_dir(&folder).unwrap();
        let session = crate::editor_io::SessionResources::read(&game.0, Some(&map), None).unwrap();
        let prepared = session
            .prepare(&bytes, &folder, &crate::playtest::PlayOptions::default())
            .unwrap();
        let manager = vera20k_core::assets::asset_manager::AssetManager::from_ini_probe_root(
            &prepared.directory,
        )
        .unwrap();
        let pcx = PcxFile::from_bytes(manager.get_ref(&imported.name).unwrap()).unwrap();
        assert_eq!((pcx.width, pcx.height), (2, 1));
        assert_eq!(pcx.to_rgba(None), [40, 80, 120, 255, 255, 0, 255, 255]);
        assert!(!game.0.join(&imported.name).exists());
    }
}
