//! A single map and its additional assets at the ZIP root.
use super::*;
use crate::editor_io::{same_destination, validate};
use ra2_map_document::document::Snapshot;
use ra2_map_i18n::tr;
use std::{
    fs,
    io::{self, Write},
};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

impl Publisher {
    pub fn publish_zip(
        &mut self,
        snapshot: Snapshot,
        directory: &Path,
        source: Option<&Path>,
        path: &Path,
    ) -> Result<usize> {
        ensure!(
            path.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("zip")),
            tr!(files.published_file_use_zip_extension)
        );
        ensure!(
            !source.is_some_and(|p| same_destination(p, path)),
            tr!(files.publication_path_cannot_overwrite_original)
        );
        let expected = fingerprint(path)?;
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let _dialect = vera20k_core::rules::ares_switch::read_ares_way(snapshot.base.reads_ares);
        let read_config = || {
            source
                .map(MapResources::read)
                .transpose()
                .map(Option::flatten)
        };
        let resources = read_config()?;
        let revision = self.check_profile_with_resources(
            directory,
            resources.as_ref(),
            snapshot.resource_profile.as_deref(),
        )?;
        let mut compiled = crate::map_ui_text::compile(&snapshot.bytes()?)?;
        let scene =
            self.scene_with_resources(compiled.bytes.clone(), directory, resources.clone())?;
        compiled.bytes = embed_scene_preview(&scene)?;
        drop(scene);
        let mut map = validate(&compiled.bytes)?;
        crate::wasm_mission::verify_map(&map.ini)?;
        let (_, install) = self
            .cached
            .as_ref()
            .context(tr!(common.map_resources_not_loaded))?;
        ensure!(
            *install.revision == revision,
            tr!(files.resources_changed_refresh_map_try_again)
        );
        let scratch = tempfile::tempdir()?;
        let mut files = install.package_files(&map, scratch.path())?;
        let art = crate::map_ui_art::Plan::read(&map.ini);
        for (name, bytes) in compiled.resources(&install.manager, &mut map, art)? {
            let target = scratch.path().join(&name);
            fs::write(&target, bytes)?;
            files.insert(name, target);
        }
        let stem = source
            .unwrap_or(path)
            .file_stem()
            .and_then(|s| s.to_str())
            .context(tr!(files.invalid_map_filename))?
            .trim_start_matches('.');
        // The launcher skips hidden entries, including a hidden map.
        ensure!(!stem.is_empty(), tr!(files.invalid_map_filename));
        let map_name = format!("{stem}.yrm");
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        let mut zip = ZipWriter::new(temp.as_file_mut());
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        safe_name(&map_name)?;
        zip.start_file(&map_name, options)?;
        zip.write_all(&compiled.bytes)?;
        for (name, input) in &files {
            safe_name(name)?;
            let mut file = fs::File::open(input)
                .with_context(|| tr!(files.reading_asset_publication_name, name = name))?;
            let len = file.metadata()?.len();
            zip.start_file(name, options.large_file(len >= u64::from(u32::MAX)))?;
            ensure!(
                io::copy(&mut file, &mut zip)? == len,
                tr!(files.asset_changed_during_packaging_name, name = name)
            );
        }
        zip.finish()?.sync_all()?;
        ensure!(
            read_config()? == resources,
            tr!(files.map_resource_configuration_changed_refresh)
        );
        self.check_profile_with_resources(directory, resources.as_ref(), Some(&revision.id()))?;
        ensure!(
            fingerprint(path)? == expected,
            tr!(files.destination_changed_during_publication)
        );
        if expected.is_some() {
            temp.persist(path)
        } else {
            temp.persist_noclobber(path)
        }
        .map_err(|e| e.error)
        .context(tr!(files.failed_write_map_archive))?;
        Ok(files.len())
    }
}

fn fingerprint(path: &Path) -> Result<Option<u64>> {
    path.try_exists()?
        .then(|| ra2_map_assets::profile::file_hash(path))
        .transpose()
}

fn safe_name(name: &str) -> Result<()> {
    ensure!(
        name.split('/').all(|part| !part.is_empty()
            && !matches!(part, "." | "..")
            && !part.contains(['\\', ':', '\0'])
            && !part.ends_with(['.', ' '])
            && !part.eq_ignore_ascii_case("mod.ini")),
        tr!(files.cannot_publish_filename_name, name = name)
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ra2_map_assets::{map_resources::ResourcePath, test_support::Fixture};
    use ra2_map_document::{
        document::{Baseline, MapDocument},
        new_map::NewMapOptions,
    };
    use std::io::Read;
    use zip::ZipArchive;

    fn document() -> MapDocument {
        let bytes = NewMapOptions {
            width: 20,
            height: 20,
            ..Default::default()
        }
        .bytes()
        .unwrap();
        let map = validate(&bytes).unwrap();
        MapDocument::new(Baseline::parse(bytes.into(), &map).unwrap())
    }

    #[test]
    fn publish_zip_captures_edits_and_overrides_without_mod_manifest_or_source_writes() {
        let game = Fixture::with_startup_archives();
        let root = tempfile::tempdir().unwrap();
        let assets = root.path().join("assets");
        fs::create_dir_all(assets.join("art")).unwrap();
        for name in [
            "MOD.INI",
            "art/Mod.ini",
            "other.yrm",
            "tools.exe",
            "VERA.INI",
            "art/image.png",
        ] {
            fs::write(assets.join(name), b"test").unwrap();
        }
        let source = root.path().join("named.map");
        let mut doc = document();
        let original = doc.snapshot().bytes().unwrap();
        fs::write(&source, &original).unwrap();
        MapResources {
            directories: vec![ResourcePath::map(&assets)],
            ..Default::default()
        }
        .write(&source)
        .unwrap();
        doc.waypoint(7, [20, 20]).unwrap();
        doc.commit("edit");
        let path = root.path().join("release.zip");
        fs::write(&path, b"old").unwrap();
        let mut publisher = Publisher::default();
        assert_eq!(
            publisher
                .publish_zip(doc.snapshot(), &game.0, Some(&source), &path)
                .unwrap(),
            1
        );
        let mut zip = ZipArchive::new(fs::File::open(&path).unwrap()).unwrap();
        assert_eq!(zip.len(), 2);
        let mut bytes = Vec::new();
        zip.by_name("named.yrm")
            .unwrap()
            .read_to_end(&mut bytes)
            .unwrap();
        let map = validate(&bytes).unwrap();
        assert!(map.waypoints.contains_key(&7));
        assert!(map.preview.decoded.is_some());
        assert_eq!(bytes, ra2_map_document::digest::embed(&bytes).unwrap());
        let mut image = Vec::new();
        zip.by_name("art/image.png")
            .unwrap()
            .read_to_end(&mut image)
            .unwrap();
        assert_eq!(image, b"test");
        assert_eq!(fs::read(source).unwrap(), original);
    }

    #[test]
    fn publish_zip_contains_only_the_mounted_mix_entries_and_resolves_custom_ini() {
        use vera20k_core::assets::{
            asset_manager::{
                AssetManager, MediaArchiveMode, test_support::make_new_format_mix_bytes,
            },
            mix_archive::MixArchive,
        };
        let game = Fixture::with_startup_archives();
        let root = tempfile::tempdir().unwrap();
        let assets = root.path().join("art");
        fs::create_dir(&assets).unwrap();
        let source = root.path().join("example.yrm");
        let doc = document();
        fs::write(&source, doc.snapshot().bytes().unwrap()).unwrap();
        let mix = root.path().join("custom.mix");
        fs::write(&mix, make_new_format_mix_bytes("extra.shp", b"custom")).unwrap();
        fs::write(
            game.0.join("expandmd99.mix"),
            make_new_format_mix_bytes("game.shp", b"game"),
        )
        .unwrap();
        fs::write(game.0.join("rulesmd.ini"), b"[General]\n").unwrap();
        fs::write(game.0.join("aimd.ini"), b"[AITriggerTypes]\n").unwrap();
        let ini = b"[Movies]\nINTRO=intro\n".to_vec();
        fs::write(assets.join("custom.ini"), &ini).unwrap();
        MapResources {
            directories: vec![ResourcePath::map(&assets)],
            archives: vec![ResourcePath::map(&mix)],
            ini: [("art".into(), "custom.ini".into())].into(),
            ..Default::default()
        }
        .write(&source)
        .unwrap();
        let path = root.path().join("example.zip");
        Publisher::default()
            .publish_zip(doc.snapshot(), &game.0, Some(&source), &path)
            .unwrap();
        let mut zip = ZipArchive::new(fs::File::open(path).unwrap()).unwrap();
        assert!(zip.by_name("langmd.mix").is_err());
        assert!(zip.by_name("expandmd99.mix").is_err());
        assert!(zip.by_name("custom.ini").is_err());
        let mut data = Vec::new();
        zip.by_name("ecache-map-assets.mix")
            .unwrap()
            .read_to_end(&mut data)
            .unwrap();
        let imported = tempfile::tempdir().unwrap();
        fs::write(imported.path().join("ecache-map-assets.mix"), &data).unwrap();
        let manager = AssetManager::with_mod(
            &game.0,
            Some(imported.path()),
            MediaArchiveMode::STOCK_DIGITAL,
        )
        .unwrap();
        assert_eq!(manager.get_ref("extra.shp"), Some(b"custom".as_slice()));
        assert_eq!(manager.get_ref("game.shp"), Some(b"game".as_slice()));
        let archive = MixArchive::from_bytes(data).unwrap();
        assert_eq!(archive.entries().len(), 1);
        assert_eq!(
            archive.get_by_id(archive.entries()[0].id),
            Some(b"custom".as_slice())
        );
        let mut published = Vec::new();
        zip.by_name("artmd.ini")
            .unwrap()
            .read_to_end(&mut published)
            .unwrap();
        assert_eq!(published, ini);
    }

    #[test]
    fn publish_zip_keeps_compacted_terrain_separate_from_installed_assets() {
        use vera20k_core::assets::{
            asset_manager::test_support::make_new_format_mix_bytes, mix_archive::MixArchive,
            mix_hash::mix_hash,
        };
        let game = Fixture::with_startup_archives();
        let root = tempfile::tempdir().unwrap();
        let assets = root.path().join("tiles");
        fs::create_dir(&assets).unwrap();
        fs::write(game.0.join("loose.tem"), b"installed").unwrap();
        fs::write(assets.join("loose.tem"), b"override").unwrap();
        fs::write(
            game.0.join("expandmd99.mix"),
            make_new_format_mix_bytes("stock.shp", b"stock"),
        )
        .unwrap();
        for i in 0..257 {
            fs::write(assets.join(format!("tile{i:03}.tem")), b"tile").unwrap();
        }
        let source = root.path().join(".draft.yrm");
        let doc = document();
        fs::write(&source, doc.snapshot().bytes().unwrap()).unwrap();
        let extra = root.path().join("extra.mix");
        fs::write(&extra, make_new_format_mix_bytes("extra.shp", b"extra")).unwrap();
        for with_extra in [false, true] {
            MapResources {
                directories: vec![ResourcePath::map(&assets)],
                archives: with_extra
                    .then(|| ResourcePath::map(&extra))
                    .into_iter()
                    .collect(),
                ..Default::default()
            }
            .write(&source)
            .unwrap();
            let path = root.path().join("draft.zip");
            Publisher::default()
                .publish_zip(doc.snapshot(), &game.0, Some(&source), &path)
                .unwrap();
            let mut zip = ZipArchive::new(fs::File::open(path).unwrap()).unwrap();
            assert_eq!(zip.len(), 3);
            assert!(zip.by_name("draft.yrm").is_ok());
            assert!(zip.by_name("loose.tem").is_ok());
            let mut bytes = Vec::new();
            zip.by_name("ecache-map-assets.mix")
                .unwrap()
                .read_to_end(&mut bytes)
                .unwrap();
            let mix = MixArchive::from_bytes(bytes).unwrap();
            assert_eq!(mix.entries().len(), 257 + usize::from(with_extra));
            assert_eq!(
                mix.get_by_id(mix_hash("tile256.tem")),
                Some(b"tile".as_slice())
            );
            assert!(mix.get_by_id(mix_hash("stock.shp")).is_none());
            assert_eq!(mix.get_by_id(mix_hash("extra.shp")).is_some(), with_extra);
        }
    }

    #[test]
    fn publish_zip_plain_map_and_failure_preserve_existing_output() {
        let game = Fixture::with_startup_archives();
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("plain.zip");
        let mut publisher = Publisher::default();
        let mut snap = document().snapshot();
        assert_eq!(
            publisher
                .publish_zip(snap.clone(), &game.0, None, &path)
                .unwrap(),
            0
        );
        let bytes = fs::read(&path).unwrap();
        let mut zip = ZipArchive::new(io::Cursor::new(&bytes)).unwrap();
        assert_eq!(zip.len(), 1);
        assert!(zip.by_name("plain.yrm").is_ok());
        snap.resource_profile = Some("obsolete".into());
        assert!(publisher.publish_zip(snap, &game.0, None, &path).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert!(safe_name("../file").is_err());
        assert!(safe_name("side/MOD.INI").is_err());
    }

    #[test]
    fn publish_zip_scales_each_size_once_and_preserves_automatic_art() {
        use ra2_map_assets::ui_art::DEFAULT_ART;
        use vera20k_core::assets::picture_file::FrameStream;
        let game = Fixture::with_startup_archives();
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("scaled.zip");
        let mut doc = document();
        doc.set_ini("VeraUI", "Parts", Some(b"Row,Full".to_vec()))
            .unwrap();
        doc.set_ini("VeraUI.Row", "Type", Some(b"Row".to_vec()))
            .unwrap();
        doc.set_ini("VeraUI.Row", "Parts", Some(b"Wide,Copy,Tall".to_vec()))
            .unwrap();
        for (part, width, height) in [
            ("Wide", Some("300"), None),
            ("Copy", Some("300"), None),
            ("Tall", Some("20"), Some("90")),
            ("Full", None, None),
        ] {
            let section = format!("VeraUI.{part}");
            doc.set_ini(&section, "Type", Some(b"Image".to_vec()))
                .unwrap();
            doc.set_ini(&section, "Art", Some(DEFAULT_ART.as_bytes().to_vec()))
                .unwrap();
            for (key, value) in [("Width", width), ("Height", height)] {
                if let Some(value) = value {
                    doc.set_ini(&section, key, Some(value.as_bytes().to_vec()))
                        .unwrap();
                }
            }
        }
        doc.commit("Resize");
        let source = doc.snapshot().bytes().unwrap();
        let count = Publisher::default()
            .publish_zip(doc.snapshot(), &game.0, None, &path)
            .unwrap();
        assert_eq!(count, 3);
        assert_eq!(doc.snapshot().bytes().unwrap(), source);
        let mut zip = ZipArchive::new(fs::File::open(path).unwrap()).unwrap();
        let mut bytes = Vec::new();
        zip.by_name("scaled.yrm")
            .unwrap()
            .read_to_end(&mut bytes)
            .unwrap();
        assert_eq!(bytes, ra2_map_document::digest::embed(&bytes).unwrap());
        let map = validate(&bytes).unwrap();
        let art = |part: &str| {
            map.ini
                .section_or_empty(&format!("VeraUI.{part}"))
                .read_string("Art", "", 128)
        };
        assert_eq!(art("Full"), DEFAULT_ART);
        assert_eq!(art("Wide"), art("Copy"));
        for (part, expected) in [("Wide", [300, 192]), ("Tall", [20, 90])] {
            let mut image = Vec::new();
            zip.by_name(&art(part))
                .unwrap()
                .read_to_end(&mut image)
                .unwrap();
            assert_eq!(FrameStream::new(&image).unwrap().size(), expected);
        }
    }

    #[test]
    fn publish_zip_includes_default_art_only_while_referenced() {
        use ra2_map_assets::ui_art::{DEFAULT_ART, DEFAULT_PCX};
        let game = Fixture::with_startup_archives();
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("picture.zip");
        let mut doc = document();
        doc.set_ini("VeraUI", "Parts", Some(b"Picture".to_vec()))
            .unwrap();
        doc.set_ini("VeraUI.Picture", "Type", Some(b"Image".to_vec()))
            .unwrap();
        let mut publisher = Publisher::default();
        for name in [DEFAULT_ART, "custom.pcx"] {
            doc.set_ini("VeraUI.Picture", "Art", Some(name.as_bytes().to_vec()))
                .unwrap();
            doc.commit("Change image");
            let count = publisher
                .publish_zip(doc.snapshot(), &game.0, None, &path)
                .unwrap();
            let mut zip = ZipArchive::new(fs::File::open(&path).unwrap()).unwrap();
            assert_eq!(count, usize::from(name == DEFAULT_ART));
            let mut map = Vec::new();
            zip.by_name("picture.yrm")
                .unwrap()
                .read_to_end(&mut map)
                .unwrap();
            assert_eq!(
                validate(&map)
                    .unwrap()
                    .ini
                    .section_or_empty("VeraUI.Picture")
                    .read_string("Art", "", 128),
                name
            );
            if name == DEFAULT_ART {
                let mut image = Vec::new();
                zip.by_name(DEFAULT_ART)
                    .unwrap()
                    .read_to_end(&mut image)
                    .unwrap();
                assert_eq!(image, DEFAULT_PCX);
            } else {
                assert!(zip.by_name(DEFAULT_ART).is_err());
            }
        }
    }

    #[test]
    fn publish_zip_compiles_chinese_map_ui_into_the_root_csf_table() {
        let game = Fixture::with_startup_archives();
        let mut csf = b" FSC".to_vec();
        for word in [3u32, 1, 1, 0, 9] {
            csf.extend(word.to_le_bytes());
        }
        csf.extend_from_slice(b" LBL");
        csf.extend_from_slice(&1u32.to_le_bytes());
        csf.extend_from_slice(&6u32.to_le_bytes());
        csf.extend_from_slice(b"GUI:OK");
        csf.extend_from_slice(b" RTS");
        csf.extend_from_slice(&2u32.to_le_bytes());
        csf.extend("OK".encode_utf16().flat_map(|unit| (!unit).to_le_bytes()));
        fs::write(game.0.join("ra2md.csf"), csf).unwrap();

        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("chinese.yrm");
        let mut doc = document();
        doc.set(
            ra2_map_document::document::Target::IniNew("VeraUI".into(), "Parts".into()),
            Some(ra2_map_document::document::Value::Ini(b"Caption".to_vec())),
        )
        .unwrap();
        for (key, value) in [("Type", "Text"), ("Label", "战役开始")] {
            doc.set(
                ra2_map_document::document::Target::IniNew("VeraUI.Caption".into(), key.into()),
                Some(ra2_map_document::document::Value::Ini(
                    value.as_bytes().to_vec(),
                )),
            )
            .unwrap();
        }
        doc.commit("Chinese map UI");
        fs::write(&source, doc.snapshot().bytes().unwrap()).unwrap();
        let path = root.path().join("chinese.zip");
        Publisher::default()
            .publish_zip(doc.snapshot(), &game.0, Some(&source), &path)
            .unwrap();

        let mut zip = ZipArchive::new(fs::File::open(path).unwrap()).unwrap();
        let mut bytes = Vec::new();
        zip.by_name("chinese.yrm")
            .unwrap()
            .read_to_end(&mut bytes)
            .unwrap();
        let map = validate(&bytes).unwrap();
        let compiled = crate::map_ui_text::compile(&doc.snapshot().bytes().unwrap()).unwrap();
        let (label, text) = compiled.strings.iter().next().unwrap();
        assert_eq!(
            map.ini
                .section_or_empty("VeraUI.Caption")
                .read_string("Label", "", 128),
            *label
        );
        let mut csf = Vec::new();
        zip.by_name("ra2md.csf")
            .unwrap()
            .read_to_end(&mut csf)
            .unwrap();
        let table = vera20k_core::assets::csf_file::CsfFile::from_bytes(&csf).unwrap();
        assert_eq!(table.get(label), Some(text.as_str()));
        assert_eq!(table.get("GUI:OK"), Some("OK"));
    }

    #[test]
    #[ignore = "requires retail RA2_DIR, RA2_MAP and a new MAP_ZIP_OUTPUT path"]
    fn publish_zip_retail_map() {
        let env = |name| PathBuf::from(std::env::var_os(name).unwrap());
        let source = env("RA2_MAP");
        let path = env("MAP_ZIP_OUTPUT");
        assert!(!path.exists());
        let original = fs::read(&source).unwrap();
        let map = validate(&original).unwrap();
        let doc = MapDocument::new(Baseline::parse(original.clone().into(), &map).unwrap());
        let count = Publisher::default()
            .publish_zip(doc.snapshot(), &env("RA2_DIR"), Some(&source), &path)
            .unwrap();
        let mut zip = ZipArchive::new(fs::File::open(path).unwrap()).unwrap();
        assert_eq!(zip.len(), count + 1);
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i).unwrap();
            let name = entry.name().unwrap();
            println!("{name}");
            safe_name(&name).unwrap();
            io::copy(&mut entry, &mut io::sink()).unwrap();
        }
        assert_eq!(fs::read(source).unwrap(), original);
    }
}
