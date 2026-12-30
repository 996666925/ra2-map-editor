//! Shared UI/Agent save command: prepare exact bytes, then validate and publish them.
use crate::{editor_io::*, publication::Publisher};
use anyhow::{Result, ensure};
use ra2_map_assets::{map_resources::MapResources, profile::Revision};
use ra2_map_document::document::Snapshot;
use ra2_map_i18n::tr;
use std::path::{Path, PathBuf};

pub struct PreparedSave {
    pub document: u64,
    pub state: u64,
    pub path: PathBuf,
    pub bytes: Vec<u8>,
    pub expected: Option<Stamp>,
    directory: Option<PathBuf>,
    resources: Option<MapResources>,
    revision: Option<Revision>,
    target_sidecar: Option<Stamp>,
    source_sidecar: Option<(PathBuf, Option<Stamp>)>,
    save_as: bool,
    reads_ares: bool,
}
impl PreparedSave {
    pub fn prepare(
        publisher: &mut Publisher,
        snapshot: Snapshot,
        directory: Option<PathBuf>,
        source: Option<PathBuf>,
        path: PathBuf,
        expected: Expected,
        allow_replace: bool,
    ) -> Result<Self> {
        let _dialect = vera20k_core::rules::ares_switch::read_ares_way(snapshot.base.reads_ares);
        let expected = match expected {
            Expected::Exact(value) => value,
            Expected::Capture => Stamp::file(&path)?,
        };
        ensure!(
            allow_replace || expected.is_none(),
            "Target exists; explicitly choose overwrite=if_unchanged"
        );
        ensure!(
            Stamp::file(&path)? == expected,
            tr!(files.target_changed_since_document_loaded)
        );
        let bytes = snapshot.bytes()?;
        let resources = source
            .as_deref()
            .map(MapResources::read)
            .transpose()?
            .flatten();
        let source_sidecar = source
            .as_ref()
            .map(|source| {
                let path = MapResources::sidecar(source);
                Stamp::file(&path).map(|stamp| (path, stamp))
            })
            .transpose()?;
        let save_as = !source
            .as_deref()
            .is_some_and(|source| same_destination(source, &path));
        let target_sidecar = Stamp::file(&MapResources::sidecar(&path))?;
        if save_as && target_sidecar.is_some() {
            ensure!(
                MapResources::read(&path)? == resources,
                tr!(
                    files.target_map_different_resource_configuration,
                    path = path.display()
                )
            );
        }
        let revision = directory
            .as_ref()
            .map(|d| {
                publisher.check_profile_with_resources(
                    d,
                    resources.as_ref(),
                    snapshot.resource_profile.as_deref(),
                )
            })
            .transpose()?;
        let bytes = if let Some(directory) = &directory {
            let scene = publisher.scene_with_resources(bytes, directory, resources.clone())?;
            crate::publication::embed_scene_preview(&scene)?
        } else {
            ra2_map_document::preview::save_without_render(&bytes)?
        };
        validate(&bytes)?;
        Ok(Self {
            document: snapshot.document_id,
            state: snapshot.state_id,
            path,
            bytes,
            expected,
            directory,
            resources,
            revision,
            target_sidecar,
            source_sidecar,
            save_as,
            reads_ares: snapshot.base.reads_ares,
        })
    }
    pub fn apply(self, publisher: &mut Publisher) -> Result<Saved> {
        let _dialect = vera20k_core::rules::ares_switch::read_ares_way(self.reads_ares);
        ensure!(
            Stamp::file(&MapResources::sidecar(&self.path))? == self.target_sidecar,
            tr!(files.target_resource_sidecar_changed_after)
        );
        if let Some((path, stamp)) = &self.source_sidecar {
            ensure!(
                Stamp::file(path)? == *stamp,
                tr!(files.source_resource_configuration_changed_after)
            );
        }
        if let (Some(directory), Some(revision)) = (&self.directory, &self.revision) {
            publisher.check_profile_with_resources(
                directory,
                self.resources.as_ref(),
                Some(&revision.id()),
            )?;
        }
        let stamp = replace_map_with_resources(
            &self.path,
            &self.bytes,
            self.expected,
            self.resources.as_ref(),
            self.save_as,
        )?;
        let warning = self
            .revision
            .as_ref()
            .and_then(|revision| {
                crate::provenance::write(
                    &crate::provenance::sidecar(&self.path),
                    &self.bytes,
                    revision,
                    None,
                )
                .err()
            })
            .map(|e| tr!(files.failed_write_version_history_e, e = format!("{e:#}")));
        Ok(Saved { stamp, warning })
    }
    pub fn target(&self) -> &Path {
        &self.path
    }
}
