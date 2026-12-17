use super::*;
use ra2_map_assets::test_support::Fixture;
use std::io::Write;

fn map_bytes(title: &str) -> Vec<u8> {
    ra2_map_document::new_map::NewMapOptions {
        title: title.into(),
        width: 20,
        height: 20,
        ..Default::default()
    }
    .bytes()
    .unwrap()
}

fn write_mix(path: &Path, name: &str, bytes: &[u8]) {
    let mut mix = Vec::new();
    mix.extend_from_slice(&0u32.to_le_bytes());
    mix.extend_from_slice(&1u16.to_le_bytes());
    mix.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    mix.extend_from_slice(&vera20k_core::assets::mix_hash::mix_hash(name).to_le_bytes());
    mix.extend_from_slice(&0u32.to_le_bytes());
    mix.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    mix.extend_from_slice(bytes);
    std::fs::write(path, mix).unwrap();
}

/// Avoid changing the process working directory while other tests use it.
struct CwdMap(std::path::PathBuf);
impl CwdMap {
    fn create(name: &str, bytes: &[u8]) -> Self {
        let path = std::env::current_dir().unwrap().join(name);
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        file.write_all(bytes).unwrap();
        Self(path)
    }
}
impl Drop for CwdMap {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[test]
fn typed_archive_ignores_same_name_working_directory_and_game_loose_maps() {
    let fixture = Fixture::new();
    let name = format!(
        "typed-archive-{}.map",
        fixture.0.file_name().unwrap().to_string_lossy()
    );
    let archived = map_bytes("Archive map");
    let loose = map_bytes("Loose map");
    write_mix(&fixture.0.join("maps.mix"), &name, &archived);
    std::fs::write(fixture.0.join(&name), &loose).unwrap();
    let _cwd_map = CwdMap::create(&name, &map_bytes("Working directory map"));
    let mut install = fixture.install();
    install.manager.load_all_disk_mixes().unwrap();
    let input = MapInput::Archive { name: name.clone() };

    let scene = load_scene_input_interactive_controlled(&mut install, &input, &|| false).unwrap();
    assert_eq!(scene.source.bytes(), archived);
    assert_eq!(scene.source.title, "Archive map");
    assert_eq!(scene.source.name, name);
    assert_eq!(scene.source.input, Some(input));
    assert!(scene.source.origin.ends_with("maps.mix"));
}

#[test]
fn typed_missing_sources_never_fall_back_to_another_source_kind() {
    let fixture = Fixture::new();
    let name = "missing-disk.map";
    write_mix(&fixture.0.join("maps.mix"), name, &map_bytes("Archive"));
    std::fs::write(fixture.0.join("loose-only.map"), map_bytes("Loose")).unwrap();
    let mut install = fixture.install();
    install.manager.load_all_disk_mixes().unwrap();

    let missing_disk = MapInput::Disk {
        path: fixture.0.join(name),
    };
    assert!(read_map_input(&install, &missing_disk, &|| false).is_err());
    assert!(
        read_map_input(
            &install,
            &MapInput::Archive {
                name: "loose-only.map".into()
            },
            &|| false
        )
        .is_err()
    );
    assert!(
        read_map_input(
            &install,
            &MapInput::Archive {
                name: "vera-ice-lake.map".into()
            },
            &|| false
        )
        .is_err()
    );
    let bundled = MapInput::Bundled {
        name: "vera-ice-lake.map".into(),
    };
    let (bytes, origin) = read_map_input(&install, &bundled, &|| false).unwrap();
    assert!(!bytes.is_empty());
    assert_eq!(origin, "VERA20k");
    assert!(
        read_map_input(&install, &MapInput::Bundled { name: name.into() }, &|| {
            false
        })
        .is_err()
    );
}

#[test]
fn typed_disk_keeps_explicit_identity_and_enforces_size_and_cancellation() {
    let fixture = Fixture::new();
    let path = fixture.0.join("disk.map");
    let bytes = map_bytes("Disk map");
    std::fs::write(&path, &bytes).unwrap();
    let mut install = fixture.install();
    let input = MapInput::Disk { path: path.clone() };
    let scene = load_scene_input_interactive_controlled(&mut install, &input, &|| false).unwrap();
    assert_eq!(scene.source.input, Some(input.clone()));
    assert_eq!(scene.source.bytes(), bytes);
    assert!(read_map_input(&install, &input, &|| true).is_err());

    std::fs::File::create(&path)
        .unwrap()
        .set_len((MAX_SOURCE_BYTES + 1) as u64)
        .unwrap();
    let error = read_map_input(&install, &input, &|| false).unwrap_err();
    assert!(error.to_string().contains("32 MiB"));
}

#[test]
fn typed_archive_rejects_oversized_member_and_path_like_names() {
    let fixture = Fixture::new();
    write_mix(
        &fixture.0.join("oversized.mix"),
        "large.map",
        &vec![0; MAX_SOURCE_BYTES + 1],
    );
    let mut install = fixture.install();
    install.manager.load_all_disk_mixes().unwrap();
    let error = read_map_input(
        &install,
        &MapInput::Archive {
            name: "large.map".into(),
        },
        &|| false,
    )
    .unwrap_err();
    assert!(error.to_string().contains("32 MiB"));
    for name in ["", ".", "..", "sub/map.map", "sub\\map.map", "C:map.map"] {
        assert!(
            read_map_input(&install, &MapInput::Archive { name: name.into() }, &|| {
                false
            },)
            .is_err()
        );
    }
}

#[test]
fn legacy_loader_records_the_resolved_source_kind_for_reload() {
    let fixture = Fixture::new();
    let name = format!(
        "legacy-source-{}.map",
        fixture.0.file_name().unwrap().to_string_lossy()
    );
    let path = fixture.0.join(&name);
    std::fs::write(&path, map_bytes("Loose map")).unwrap();
    let mut install = fixture.install();
    let scene = load_scene(&mut install, &name).unwrap();
    assert_eq!(scene.source.input, Some(MapInput::Disk { path }));
}
