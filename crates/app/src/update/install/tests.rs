use super::*;

fn pair(root: &Path) -> Vec<(PathBuf, PathBuf)> {
    ["editor", "mcp"]
        .into_iter()
        .map(|name| {
            let source = root.join(format!("{name}.next"));
            let destination = root.join(name);
            fs::write(&source, format!("new {name}")).unwrap();
            fs::write(&destination, format!("old {name}")).unwrap();
            (source, destination)
        })
        .collect()
}

#[test]
fn restores_the_pair_if_installing_the_second_file_fails() {
    for fresh_editor in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let replacements = pair(root.path());
        if fresh_editor {
            fs::remove_file(&replacements[0].1).unwrap();
        }
        let result = replace_all_with(&replacements, root.path(), |from, to| {
            if from == replacements[1].0 {
                Err(io::Error::other("install failed"))
            } else {
                fs::rename(from, to)
            }
        });
        assert!(result.is_err());
        if fresh_editor {
            assert!(!replacements[0].1.exists());
        } else {
            assert_eq!(fs::read(&replacements[0].1).unwrap(), b"old editor");
        }
        assert_eq!(fs::read(&replacements[1].1).unwrap(), b"old mcp");
        assert!(!fs::read_dir(root.path()).unwrap().any(|entry| {
            entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(BACKUP_PREFIX)
        }));
    }
}

#[test]
fn retains_backups_if_recovery_itself_fails() {
    let root = tempfile::tempdir().unwrap();
    let replacements = pair(root.path());
    let error = replace_all_with(&replacements, root.path(), |from, to| {
        if from == replacements[1].0 || from.file_name().is_some_and(|name| name == "0") {
            Err(io::Error::other("disk error"))
        } else {
            fs::rename(from, to)
        }
    })
    .unwrap_err();
    let backup = fs::read_dir(root.path())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(BACKUP_PREFIX)
        })
        .unwrap();
    assert!(error.to_string().contains(backup.to_str().unwrap()));
    assert_eq!(fs::read(backup.join("0")).unwrap(), b"old editor");
    assert!(!backup.join(COMMITTED).exists());
    cleanup_backups(root.path());
    assert!(backup.exists());
    assert_eq!(fs::read(&replacements[1].1).unwrap(), b"old mcp");
}

#[test]
fn cleans_only_committed_backups() {
    let root = tempfile::tempdir().unwrap();
    let committed = root.path().join(format!("{BACKUP_PREFIX}committed"));
    let incomplete = root.path().join(format!("{BACKUP_PREFIX}incomplete"));
    let unrelated = root.path().join("other-data");
    for path in [&committed, &incomplete, &unrelated] {
        fs::create_dir(path).unwrap();
        fs::write(path.join("0"), b"previous binary").unwrap();
    }
    fs::write(committed.join(COMMITTED), "2").unwrap();
    cleanup_backups(root.path());
    assert!(!committed.exists());
    assert!(incomplete.join("0").is_file());
    assert!(unrelated.join("0").is_file());
}

#[test]
fn locks_the_installation_directory_until_the_handle_is_dropped() {
    let root = tempfile::tempdir().unwrap();
    let first = lock_installation(root.path()).unwrap();
    assert!(lock_installation(root.path()).is_err());
    drop(first);
    assert!(lock_installation(root.path()).is_ok());
}

#[cfg(windows)]
#[test]
fn a_locked_mcp_does_not_leave_a_new_editor_behind() {
    use std::os::windows::fs::OpenOptionsExt;
    let root = tempfile::tempdir().unwrap();
    let replacements = pair(root.path());
    let _locked = OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&replacements[1].1)
        .unwrap();
    assert!(replace_all(&replacements, root.path()).is_err());
    assert_eq!(fs::read(&replacements[0].1).unwrap(), b"old editor");
    drop(_locked);
    assert_eq!(fs::read(&replacements[1].1).unwrap(), b"old mcp");
}

#[test]
fn rejects_an_existing_directory_in_place_of_mcp() {
    let root = tempfile::tempdir().unwrap();
    let replacements = pair(root.path());
    fs::remove_file(&replacements[1].1).unwrap();
    fs::create_dir(&replacements[1].1).unwrap();
    fs::write(replacements[1].1.join("user-data"), b"keep").unwrap();
    assert!(replace_all(&replacements, root.path()).is_err());
    assert_eq!(fs::read(&replacements[0].1).unwrap(), b"old editor");
    assert_eq!(
        fs::read(replacements[1].1.join("user-data")).unwrap(),
        b"keep"
    );
}

#[test]
fn rejects_unsafe_zip_entries_and_preserves_executable_modes() {
    for name in [
        "../escape",
        "/absolute",
        "C:/absolute",
        "a/../../escape",
        "normal",
    ] {
        let root = tempfile::tempdir().unwrap();
        let archive = root.path().join("update.zip");
        let mut zip = zip::ZipWriter::new(File::create(&archive).unwrap());
        let options = zip::write::SimpleFileOptions::default().unix_permissions(0o755);
        zip.start_file(name, options).unwrap();
        zip.write_all(b"binary").unwrap();
        zip.finish().unwrap();
        let destination = root.path().join("out");
        let result = extract(&archive, &destination);
        if name == "normal" {
            result.unwrap();
            validate_binary(&destination.join(name)).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(
                    fs::metadata(destination.join(name))
                        .unwrap()
                        .permissions()
                        .mode()
                        & 0o777,
                    0o755
                );
            }
        } else {
            assert!(result.is_err(), "accepted unsafe ZIP entry: {name}");
        }
    }
    let root = tempfile::tempdir().unwrap();
    let archive = root.path().join("update.zip");
    let mut zip = zip::ZipWriter::new(File::create(&archive).unwrap());
    zip.add_symlink("link", "target", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.finish().unwrap();
    assert!(extract(&archive, &root.path().join("out")).is_err());
}

#[test]
fn replaces_an_app_bundle_as_a_whole() {
    let root = tempfile::tempdir().unwrap();
    let installed = root.path().join(APP_NAME);
    let staged = root.path().join("staged.app");
    for (bundle, version) in [(&installed, "old"), (&staged, "new")] {
        let binaries = bundle.join("Contents/MacOS");
        fs::create_dir_all(&binaries).unwrap();
        fs::write(binaries.join("ra2-map-editor"), format!("{version} editor")).unwrap();
        fs::write(binaries.join("ra2-map-mcp"), format!("{version} mcp")).unwrap();
        fs::write(bundle.join("signature"), format!("{version} signature")).unwrap();
    }
    let exe = installed.join("Contents/MacOS/ra2-map-editor");
    assert_eq!(bundle_root(&exe), Some(installed.clone()));
    assert!(bundle_root(&root.path().join("ra2-map-editor")).is_none());
    replace_all(&[(staged, installed.clone())], root.path()).unwrap();
    assert_eq!(fs::read(exe).unwrap(), b"new editor");
    assert_eq!(
        fs::read(installed.join("Contents/MacOS/ra2-map-mcp")).unwrap(),
        b"new mcp"
    );
    assert_eq!(
        fs::read(installed.join("signature")).unwrap(),
        b"new signature"
    );
}
