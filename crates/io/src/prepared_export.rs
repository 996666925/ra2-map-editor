//! Exact single-file exports share preparation and fingerprint-checked publication.
use crate::editor_io::{Saved, Stamp};
use anyhow::{Context, Result, ensure};
use ra2_map_i18n::tr;
use std::{io::Write, path::PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportKind {
    LoadedOriginal,
    PreviewPack,
    HdPreview,
}
impl ExportKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::LoadedOriginal => "export_loaded_original",
            Self::PreviewPack => "export_preview_pack",
            Self::HdPreview => "export_hd_preview",
        }
    }
}

pub struct PreparedExport {
    pub path: PathBuf,
    pub bytes: Vec<u8>,
    pub expected: Option<Stamp>,
    pub source_stamp: Stamp,
    pub size: Option<[u32; 2]>,
    pub kind: ExportKind,
}
impl PreparedExport {
    pub fn prepare(
        bytes: &[u8],
        kind: ExportKind,
        path: PathBuf,
        allow_replace: bool,
    ) -> Result<Self> {
        let expected = Stamp::file(&path)?;
        ensure!(
            allow_replace || expected.is_none(),
            "Target exists; explicitly choose overwrite=if_unchanged"
        );
        let source_stamp = Stamp::bytes(bytes);
        let (bytes, size) = match kind {
            ExportKind::LoadedOriginal => (bytes.to_vec(), None),
            ExportKind::PreviewPack => {
                let (png, size) = crate::publication::preview_png_bytes(bytes)?;
                (png, Some(size))
            }
            ExportKind::HdPreview => {
                anyhow::bail!("Use the dedicated frozen PNG preparation entry")
            }
        };
        Ok(Self {
            path,
            bytes,
            expected,
            source_stamp,
            size,
            kind,
        })
    }
    pub fn apply(self) -> Result<Saved> {
        ensure!(
            Stamp::file(&self.path)? == self.expected,
            tr!(files.export_target_changed_after_preparation)
        );
        let parent = self
            .path
            .parent()
            .context(tr!(files.export_path_no_parent))?;
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        temp.write_all(&self.bytes)?;
        temp.as_file().sync_all()?;
        ensure!(
            Stamp::file(&self.path)? == self.expected,
            tr!(files.export_target_changed_before_publication)
        );
        if self.expected.is_none() {
            temp.persist_noclobber(&self.path)
                .map_err(|e| e.error)
                .context(tr!(files.publish_export_without_replacing_existing))?;
        } else {
            temp.persist(&self.path)
                .map_err(|e| e.error)
                .context(tr!(files.publish_prepared_export))?;
        }
        Ok(Saved {
            stamp: Stamp::bytes(&self.bytes),
            warning: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_original_and_custom_preview_have_no_preparation_writes_and_check_conflicts() {
        let root = tempfile::tempdir().unwrap();
        let rgba = [1, 2, 3, 255, 120, 80, 40, 255, 250, 240, 230, 255];
        let source = ra2_map_document::preview::embed(
            b";preserved\r\n[Basic]\r\nName=Custom\r\n",
            3,
            1,
            &rgba,
        )
        .unwrap();
        let original = root.path().join("original.map");
        let plan =
            PreparedExport::prepare(&source, ExportKind::LoadedOriginal, original.clone(), false)
                .unwrap();
        assert!(!original.exists());
        plan.apply().unwrap();
        assert_eq!(std::fs::read(&original).unwrap(), source);
        assert!(
            PreparedExport::prepare(&source, ExportKind::LoadedOriginal, original.clone(), false)
                .is_err()
        );
        let png = root.path().join("preview.png");
        let plan =
            PreparedExport::prepare(&source, ExportKind::PreviewPack, png.clone(), false).unwrap();
        assert!(!png.exists());
        assert_eq!(plan.size, Some([3, 1]));
        plan.apply().unwrap();
        assert_eq!(image::open(&png).unwrap().to_rgba8().as_raw(), &rgba);
        let plan =
            PreparedExport::prepare(&source, ExportKind::PreviewPack, png.clone(), true).unwrap();
        std::fs::write(&png, b"external edit").unwrap();
        assert!(plan.apply().is_err());
        assert_eq!(std::fs::read(&png).unwrap(), b"external edit");
        assert!(
            PreparedExport::prepare(b"[Basic]\n", ExportKind::PreviewPack, png.clone(), true)
                .is_err()
        );
        assert_eq!(std::fs::read(&png).unwrap(), b"external edit");
        let race = root.path().join("race.map");
        let plan =
            PreparedExport::prepare(&source, ExportKind::LoadedOriginal, race.clone(), false)
                .unwrap();
        std::fs::write(&race, b"new file").unwrap();
        assert!(plan.apply().is_err());
        assert_eq!(std::fs::read(&race).unwrap(), b"new file");
    }
}
