//! Map-local PNG imports. Source images and game/Mod installations are never edited.
use anyhow::{Context, Result, ensure};
use ra2_map_assets::map_resources::{MapResources, ResourcePath};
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
    ensure!(bytes.len() as u64 <= MAX_BYTES, "PNG 文件超过 64 MiB");
    let mut reader =
        image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_EDGE);
    limits.max_image_height = Some(MAX_EDGE);
    limits.max_alloc = Some(MAX_BYTES);
    reader.limits(limits);
    let rgba = reader
        .decode()
        .context("读取 PNG 失败（最大 4096 × 4096）")?
        .to_rgba8();
    let (width, height) = rgba.dimensions();
    ensure!(
        width > 0 && height > 0 && width <= MAX_EDGE && height <= MAX_EDGE,
        "图片尺寸须在 1～4096 像素之间"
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
    ensure!(bytes.len() as u64 <= MAX_BYTES, "转换后的 PCX 超过 64 MiB");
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

pub fn import_png(source: &Path, map: &Path, reserved: &[String]) -> Result<ImportedImage> {
    ensure!(map.is_file(), "请先保存地图，再导入图片");
    let map = map.canonicalize()?;
    let parent = map.parent().context("地图路径没有父目录")?;
    let mut input = Vec::new();
    File::open(source)?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut input)?;
    let converted = convert_png(&input)?;
    // Reject broken existing sidecars before creating any resource files.
    let mut config = MapResources::read(&map)?.unwrap_or_default();
    let mut folder_name = map.file_name().context("地图文件名无效")?.to_os_string();
    folder_name.push(".assets");
    let assets = parent.join(folder_name);
    fs::create_dir_all(&assets)?;
    let assets = assets.canonicalize()?;
    ensure!(
        assets.starts_with(parent) && assets != parent,
        "地图素材目录不能指向地图目录以外的位置"
    );
    let folder = assets.join("ui");
    fs::create_dir_all(&folder)?;
    let folder = folder.canonicalize()?;
    ensure!(
        folder.starts_with(&assets) && folder != assets,
        "图片目录不能指向地图素材目录以外的位置"
    );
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
        if path.is_file() {
            let mut existing = Vec::new();
            File::open(&path)?
                .take(MAX_BYTES + 1)
                .read_to_end(&mut existing)?;
            if existing == converted.bytes {
                selected = Some((name, path, false));
                break;
            }
            continue;
        }
        if reserved.contains(&name) {
            continue;
        }
        let mut file = match File::create_new(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.into()),
        };
        let result = file
            .write_all(&converted.bytes)
            .and_then(|_| file.sync_all());
        drop(file);
        if let Err(error) = result {
            let _ = fs::remove_file(&path);
            return Err(error.into());
        }
        selected = Some((name, path, true));
        break;
    }
    let (name, path, created) = selected.context("无法为导入图片分配不冲突的文件名")?;
    attach_folder(&mut config, &folder);
    if let Err(error) = config.write(&map) {
        if created {
            let _ = fs::remove_file(path);
        }
        return Err(error);
    }
    Ok(ImportedImage {
        name,
        folder,
        partial_alpha: converted.partial_alpha,
    })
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
