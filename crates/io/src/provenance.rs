//! Sidecars record the actual map, schema, resources and executable used.
use anyhow::Result;
use ra2_map_assets::profile::{self, Revision};
use std::path::{Path, PathBuf};

pub fn sidecar(map: &Path) -> PathBuf {
    let mut path = map.as_os_str().to_os_string();
    path.push(".yr-editor.json");
    path.into()
}
pub fn write(path: &Path, bytes: &[u8], revision: &Revision, exe: Option<&Path>) -> Result<()> {
    let bytes = stored_bytes(bytes, revision, exe)?;
    let temp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    std::fs::write(&temp, bytes)?;
    std::fs::rename(temp, path)?;
    Ok(())
}
pub fn stored_bytes(bytes: &[u8], revision: &Revision, exe: Option<&Path>) -> Result<Vec<u8>> {
    let executable = exe
        .map(|exe| -> Result<_> {
            Ok(serde_json::json!({"path":exe,"hash":format!("{:016x}",profile::file_hash(exe)?)}))
        })
        .transpose()?;
    let record = serde_json::json!({"version":1,"editor":env!("CARGO_PKG_VERSION"),"map_hash":format!("{:016x}",profile::hash(bytes)),"resource_profile":revision,"executable":executable});
    Ok(serde_json::to_vec_pretty(&record)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn frozen_sidecar_is_the_normal_write_representation() {
        let root =
            std::env::temp_dir().join(format!("batch-provenance-{}", crate::editor_io::unique()));
        std::fs::create_dir_all(&root).unwrap();
        let target = root.join("map.json");
        let revision = Revision::default();
        let bytes = stored_bytes(b"map", &revision, None).unwrap();
        write(&target, b"map", &revision, None).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), bytes);
        std::fs::remove_dir_all(root).unwrap();
    }
}
