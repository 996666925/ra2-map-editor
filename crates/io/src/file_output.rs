//! Single-file outputs are staged beside their destination so publication never
//! crosses filesystems. Dropping a staged output abandons it without touching the target.
use anyhow::Result;
use std::{fs::File, io::Write, path::Path};
use tempfile::{Builder, TempPath};

#[must_use = "publish the staged file or it will be removed"]
pub(crate) struct StagedFile<'a> {
    target: &'a Path,
    temp: TempPath,
}

impl<'a> StagedFile<'a> {
    pub(crate) fn write(target: &'a Path, bytes: &[u8]) -> Result<Self> {
        Self::write_with(target, |file| Ok(file.write_all(bytes)?))
    }

    pub(crate) fn write_with(
        target: &'a Path,
        write: impl FnOnce(&mut File) -> Result<()>,
    ) -> Result<Self> {
        let parent = target
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        // Match ordinary output files' creation mode, including the user's umask.
        let mut file = Builder::new().make_in(parent, |path| File::create_new(path))?;
        write(file.as_file_mut())?;
        file.as_file().sync_all()?;
        Ok(Self {
            target,
            temp: file.into_temp_path(),
        })
    }

    /// Callers can recheck fingerprints after writing and before this final step.
    pub(crate) fn publish(self, overwrite: bool) -> Result<()> {
        if overwrite {
            self.temp.persist(self.target)
        } else {
            self.temp.persist_noclobber(self.target)
        }
        .map_err(|e| e.error.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[cfg(unix)]
    #[test]
    fn published_files_follow_the_same_umask_as_regular_files() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let regular = dir.path().join("regular");
        let exported = dir.path().join("exported");
        fs::write(&regular, b"data").unwrap();
        StagedFile::write(&exported, b"data")
            .unwrap()
            .publish(false)
            .unwrap();
        assert_eq!(
            fs::metadata(regular).unwrap().permissions().mode(),
            fs::metadata(exported).unwrap().permissions().mode()
        );
    }

    #[test]
    fn failed_write_and_failed_publish_leave_the_destination_alone() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("existing.png");
        fs::write(&target, b"original").unwrap();
        let result = StagedFile::write_with(&target, |file| {
            file.write_all(b"partial")?;
            anyhow::bail!("encoder failed")
        });
        assert!(result.is_err());
        assert_eq!(fs::read(&target).unwrap(), b"original");
        let blocked = dir.path().join("directory");
        fs::create_dir(&blocked).unwrap();
        let output = StagedFile::write(&blocked, b"new").unwrap();
        assert!(output.publish(true).is_err());
        assert!(blocked.is_dir());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn concurrent_outputs_use_distinct_files_and_respect_overwrite_at_publication() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("对照图.png");
        let first = StagedFile::write(&target, b"first").unwrap();
        let second = StagedFile::write(&target, b"second").unwrap();
        assert!(!target.exists());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
        first.publish(false).unwrap();
        assert!(second.publish(false).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"first");
        StagedFile::write(&target, b"third")
            .unwrap()
            .publish(true)
            .unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"third");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
