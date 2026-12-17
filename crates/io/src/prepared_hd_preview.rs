//! Freeze the current document through the same VERA renderer as GUI HD export.
use crate::{
    editor_io::{SessionResources, Stamp},
    prepared_export::{ExportKind, PreparedExport},
};
use anyhow::{Context, Result, ensure};
use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
use ra2_map_document::document::Snapshot;
use serde_json::{Value, json};
use std::{fs, path::PathBuf};

/// A prepared PNG has no dependency on subsequent GUI engine preferences.
pub fn prepare(
    snapshot: Snapshot,
    directory: PathBuf,
    source: Option<PathBuf>,
    engine: PathBuf,
    root: PathBuf,
    path: PathBuf,
    allow_replace: bool,
) -> Result<(PreparedExport, Value)> {
    ensure!(
        engine.is_absolute(),
        "HD engine must be an absolute executable path"
    );
    let engine = engine
        .canonicalize()
        .context("VERA20k executable does not exist")?;
    ensure!(engine.is_file(), "VERA20k executable is not a file");
    let expected = Stamp::file(&path)?;
    ensure!(
        allow_replace || expected.is_none(),
        "Target exists; explicitly choose overwrite=if_unchanged"
    );
    let engine_bytes = fs::read(&engine).context("Read VERA20k executable identity")?;
    let engine_sha256 = vera20k_core::util::sha256::sha256_hex(&engine_bytes);
    drop(engine_bytes);
    let _dialect = vera20k_core::rules::ares_switch::read_ares_way(snapshot.base.reads_ares);
    let bytes = snapshot.bytes()?;
    let snapshot_sha256 = vera20k_core::util::sha256::sha256_hex(&bytes);
    let resources = SessionResources::read(
        &directory,
        source.as_deref(),
        snapshot.resource_profile.as_deref(),
    )?;
    let image = crate::map_picture::render_with_resources(&bytes, &engine, &resources, &root)?;
    ensure!(
        vera20k_core::util::sha256::sha256_hex(&fs::read(&engine)?) == engine_sha256,
        "VERA20k executable changed during rendering"
    );
    ensure!(
        Stamp::file(&path)? == expected,
        "HD export target changed during rendering"
    );
    let size = [image.width(), image.height()];
    let mut png = Vec::new();
    PngEncoder::new(&mut png).write_image(
        image.as_raw(),
        size[0],
        size[1],
        ExtendedColorType::Rgba8,
    )?;
    let details = json!({"operation":"export_hd_preview","source":"current_unsaved_document","snapshot_sha256":snapshot_sha256,
        "document_id":snapshot.document_id.to_string(),"resource_revision":snapshot.resource_profile,"engine_path":engine,"engine_sha256":engine_sha256,
        "size":size,"png_sha256":vera20k_core::util::sha256::sha256_hex(&png),"max_size":[4096,4096],"area":"view"});
    Ok((
        PreparedExport {
            path,
            source_stamp: Stamp::bytes(&bytes),
            bytes: png,
            expected,
            size: Some(size),
            kind: ExportKind::HdPreview,
        },
        details,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn snapshot() -> Snapshot {
        let bytes = ra2_map_document::new_map::NewMapOptions {
            width: 40,
            height: 25,
            ..Default::default()
        }
        .bytes()
        .unwrap();
        let map = crate::editor_io::validate(&bytes).unwrap();
        let base =
            ra2_map_document::document::Baseline::parse(std::sync::Arc::from(bytes), &map).unwrap();
        ra2_map_document::document::MapDocument::new(base).snapshot()
    }
    #[test]
    fn missing_engine_and_existing_target_refuse_without_writing_or_mutating_snapshot() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("preview.png");
        fs::write(&path, b"external target").unwrap();
        let snapshot = snapshot();
        let before = snapshot.bytes().unwrap();
        let attempt = |engine, overwrite| {
            prepare(
                snapshot.clone(),
                root.path().into(),
                None,
                engine,
                root.path().into(),
                path.clone(),
                overwrite,
            )
        };
        assert!(attempt(root.path().join("missing.exe"), true).is_err());
        let engine = std::env::current_exe().unwrap();
        assert!(format!("{:#}", attempt(engine, false).err().unwrap()).contains("Target exists"));
        assert!(attempt(PathBuf::from("relative.exe"), true).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"external target");
        assert_eq!(snapshot.bytes().unwrap(), before);
        assert!(!root.path().join("map-pictures").exists());
    }
    #[test]
    #[ignore = "requires retail RA2_DIR, VERA20K_EXE and a GPU"]
    fn retail_preparation_freezes_unsaved_snapshot_and_publishes_exact_png_once() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("current.png");
        let snapshot = snapshot();
        let before = snapshot.bytes().unwrap();
        let (prepared, details) = prepare(
            snapshot,
            std::env::var_os("RA2_DIR").unwrap().into(),
            None,
            std::env::var_os("VERA20K_EXE").unwrap().into(),
            root.path().into(),
            path.clone(),
            false,
        )
        .unwrap();
        assert!(!path.exists());
        assert_eq!(
            details["snapshot_sha256"],
            vera20k_core::util::sha256::sha256_hex(&before)
        );
        assert_eq!(details["engine_sha256"].as_str().unwrap().len(), 64);
        let png = prepared.bytes.clone();
        let image = image::load_from_memory(&png).unwrap().to_rgba8();
        assert!(
            image.width() > 0
                && image.height() > 0
                && image.width() <= 4096
                && image.height() <= 4096
        );
        assert!(image.pixels().any(|p| p.0[..3] != [0; 3]));
        assert_eq!(details["size"], json!([image.width(), image.height()]));
        prepared.apply().unwrap();
        assert_eq!(fs::read(path).unwrap(), png);
        assert_eq!(
            fs::read_dir(root.path().join("map-pictures"))
                .unwrap()
                .count(),
            0
        );
    }
}
