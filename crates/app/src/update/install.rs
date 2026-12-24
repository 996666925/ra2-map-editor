use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use self_update::update::{Release, ReleaseAsset};
use sha2::{Digest, Sha256};

use super::{InstallProgress, http_client, parse_url, sha256_digest};
use crate::i18n::tr;

const BACKUP_PREFIX: &str = ".ra2-update-backup-";
const COMMITTED: &str = "committed";
const MAX_ARCHIVE_SIZE: u64 = 512 * 1024 * 1024;
const MAX_EXTRACTED_SIZE: u64 = 1024 * 1024 * 1024;
const APP_NAME: &str = "RA2 Map Editor.app";

pub(super) fn install(
    release: Release,
    destination: &Path,
    report: impl Fn(InstallProgress),
) -> Result<()> {
    let destination = fs::canonicalize(destination)?;
    let bundle = installed_bundle(&destination);
    let parent = bundle
        .as_deref()
        .unwrap_or(&destination)
        .parent()
        .context(tr!(settings.executable_no_parent_directory))?
        .to_owned();
    let _lock = lock_installation(&parent)?;
    cleanup_backups(&parent);
    let staging = tempfile::Builder::new()
        .prefix(".ra2-update-")
        .tempdir_in(&parent)?;
    let archive = staging.path().join("update.zip");
    // Download exactly the asset and digest confirmed by the user; never re-read the manifest.
    let asset = release
        .assets()
        .first()
        .context(tr!(settings.no_newer_update_install))?;
    download(asset, &archive, &report)?;
    let files = staging.path().join("files");
    extract(&archive, &files)?;

    let binaries = if cfg!(target_os = "macos") {
        files.join(APP_NAME).join("Contents/MacOS")
    } else {
        files.clone()
    };
    let editor = binaries.join(format!("ra2-map-editor{}", std::env::consts::EXE_SUFFIX));
    let mcp_name = format!("ra2-map-mcp{}", std::env::consts::EXE_SUFFIX);
    let mcp = binaries.join(&mcp_name);
    validate_binary(&editor)?;
    validate_binary(&mcp)?;
    #[cfg(target_os = "macos")]
    verify_bundle(&files.join(APP_NAME))?;

    let replacements = if let Some(bundle) = bundle {
        vec![(files.join(APP_NAME), bundle)]
    } else {
        vec![(editor, destination), (mcp, parent.join(mcp_name))]
    };
    report(InstallProgress::Applying);
    replace_all(&replacements, &parent)
}

fn download(
    asset: &ReleaseAsset,
    destination: &Path,
    report: &impl Fn(InstallProgress),
) -> Result<()> {
    let expected = sha256_digest(asset)?;
    let url = parse_url(asset.download_url())?;
    let mut response = http_client(&url)?
        .get(url)
        .header("Accept", "application/octet-stream")
        .timeout(std::time::Duration::from_secs(180))
        .send()?
        .error_for_status()?;
    let total = response.content_length();
    ensure!(
        total.is_none_or(|size| size <= MAX_ARCHIVE_SIZE),
        tr!(settings.update_package_too_large)
    );
    let mut file = File::create(destination)?;
    let mut sha = Sha256::new();
    let mut bytes = 0;
    let mut buffer = [0; 64 * 1024];
    report(InstallProgress::Downloading { bytes, total });
    loop {
        let read = response.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        bytes += read as u64;
        ensure!(
            bytes <= MAX_ARCHIVE_SIZE,
            tr!(settings.update_package_too_large)
        );
        file.write_all(&buffer[..read])?;
        sha.update(&buffer[..read]);
        report(InstallProgress::Downloading { bytes, total });
    }
    ensure!(
        total.is_none_or(|total| bytes == total),
        tr!(settings.incomplete_update_download)
    );
    ensure!(
        format!("{:x}", sha.finalize()).eq_ignore_ascii_case(expected),
        tr!(settings.update_digest_mismatch)
    );
    file.sync_all()?;
    Ok(())
}

fn extract(archive: &Path, destination: &Path) -> Result<()> {
    let mut archive = zip::ZipArchive::new(File::open(archive)?)?;
    let mut remaining = MAX_EXTRACTED_SIZE;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        let name = entry.name()?;
        ensure!(
            !name.starts_with('/')
                && !name.contains('\\')
                && name
                    .split('/')
                    .all(|part| part != ".." && !part.contains(':')),
            tr!(settings.invalid_update_package)
        );
        let relative = entry
            .enclosed_name()
            .context(tr!(settings.invalid_update_package))?;
        let output = destination.join(relative);
        let kind = entry.unix_mode().unwrap_or(0) & 0o170000;
        // Release packages contain regular files and directories, never links or devices.
        ensure!(
            matches!(kind, 0 | 0o100000 | 0o040000),
            tr!(settings.invalid_update_package)
        );
        if entry.is_dir() {
            fs::create_dir_all(&output)?;
            continue;
        }
        ensure!(
            entry.size() <= remaining,
            tr!(settings.update_package_too_large)
        );
        fs::create_dir_all(
            output
                .parent()
                .context(tr!(settings.invalid_update_package))?,
        )?;
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&output)?;
        // Bound the actual output as well as the sizes recorded in the ZIP directory.
        let written = io::copy(&mut entry.by_ref().take(remaining + 1), &mut file)?;
        ensure!(written <= remaining, tr!(settings.update_package_too_large));
        remaining -= written;
        file.sync_all()?;
        #[cfg(unix)]
        if let Some(mode) = entry.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&output, fs::Permissions::from_mode(mode & 0o777))?;
        }
    }
    Ok(())
}

fn validate_binary(path: &Path) -> Result<()> {
    let valid = fs::symlink_metadata(path).is_ok_and(|meta| {
        let valid = meta.is_file() && meta.len() > 0;
        #[cfg(unix)]
        let valid = {
            use std::os::unix::fs::PermissionsExt;
            valid && meta.permissions().mode() & 0o111 != 0
        };
        valid
    });
    ensure!(
        valid,
        tr!(
            settings.update_package_missing_binary,
            name = path.file_name().unwrap_or_default().to_string_lossy()
        )
    );
    Ok(())
}

#[cfg(target_os = "macos")]
fn verify_bundle(bundle: &Path) -> Result<()> {
    ensure!(
        bundle.join("Contents/Info.plist").is_file(),
        tr!(settings.invalid_update_package)
    );
    let output = std::process::Command::new("/usr/bin/codesign")
        .args(["--verify", "--deep", "--strict"])
        .arg(bundle)
        .output()?;
    ensure!(
        output.status.success(),
        "{}: {}",
        tr!(settings.invalid_update_signature),
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(())
}

fn installed_bundle(executable: &Path) -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        bundle_root(executable)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = executable;
        None
    }
}

#[cfg(any(target_os = "macos", test))]
fn bundle_root(executable: &Path) -> Option<PathBuf> {
    let macos = executable.parent()?;
    let contents = macos.parent()?;
    let bundle = contents.parent()?;
    (macos.file_name()? == "MacOS"
        && contents.file_name()? == "Contents"
        && bundle.extension()? == "app")
        .then(|| bundle.to_owned())
}

fn lock_installation(parent: &Path) -> Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Windows removes the lock even if the process crashes.
        options.share_mode(0).custom_flags(0x0400_0000); // FILE_FLAG_DELETE_ON_CLOSE
    }
    let file = options
        .open(parent.join(".ra2-map-update.lock"))
        .context(tr!(settings.cannot_lock_editor_executable_updating))?;
    #[cfg(not(windows))]
    file.try_lock()
        .context(tr!(settings.cannot_lock_editor_executable_updating))?;
    Ok(file)
}

struct Applied {
    source: PathBuf,
    destination: PathBuf,
    backup: Option<PathBuf>,
    installed: bool,
}

fn replace_all(replacements: &[(PathBuf, PathBuf)], parent: &Path) -> Result<()> {
    replace_all_with(replacements, parent, |from, to| fs::rename(from, to))
}

fn replace_all_with(
    replacements: &[(PathBuf, PathBuf)],
    parent: &Path,
    mut rename: impl FnMut(&Path, &Path) -> io::Result<()>,
) -> Result<()> {
    let backups = tempfile::Builder::new()
        .prefix(BACKUP_PREFIX)
        .tempdir_in(parent)?;
    let mut applied = Vec::new();
    let result = (|| -> Result<()> {
        for (index, (source, destination)) in replacements.iter().enumerate() {
            let metadata = match fs::symlink_metadata(destination) {
                Ok(metadata) => Some(metadata),
                Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                Err(error) => return Err(error.into()),
            };
            let backup = if let Some(metadata) = metadata {
                let source_type = fs::symlink_metadata(source)?.file_type();
                ensure!(
                    (metadata.is_file() && source_type.is_file())
                        || (metadata.is_dir() && source_type.is_dir()),
                    tr!(
                        settings.invalid_update_destination,
                        path = destination.display()
                    )
                );
                let backup = backups.path().join(index.to_string());
                let result = if cfg!(unix) && metadata.is_file() {
                    // Keep /proc/self/exe in the installation directory on Linux.
                    // Renaming a live executable into the backup directory would move it.
                    fs::hard_link(destination, &backup)
                        .or_else(|_| fs::copy(destination, &backup).map(|_| ()))
                } else {
                    rename(destination, &backup)
                };
                result.with_context(|| {
                    tr!(
                        settings.cannot_replace_update_file,
                        path = destination.display()
                    )
                })?;
                Some(backup)
            } else {
                None
            };
            applied.push(Applied {
                source: source.clone(),
                destination: destination.clone(),
                backup,
                installed: false,
            });
            rename(source, destination).with_context(|| {
                tr!(
                    settings.cannot_replace_update_file,
                    path = destination.display()
                )
            })?;
            applied.last_mut().unwrap().installed = true;
        }
        Ok(())
    })();
    if let Err(error) = result {
        let mut recovered = true;
        for step in applied.iter().rev() {
            // Move the new file aside first: Windows cannot overwrite a mapped executable.
            if step.installed
                && let Err(error) = rename(&step.destination, &step.source)
            {
                log::error!(
                    "Update rollback could not move {} aside: {error}",
                    step.destination.display()
                );
                recovered = false;
            }
            if let Some(backup) = &step.backup
                && let Err(error) = rename(backup, &step.destination)
            {
                log::error!(
                    "Update rollback could not restore {}: {error}",
                    step.destination.display()
                );
                recovered = false;
            }
        }
        if !recovered {
            // Never let TempDir drop the only remaining copy after a failed rollback.
            return Err(error).context(tr!(
                settings.update_failed_automatic_recovery_could_not,
                path = backups.keep().display()
            ));
        }
        return Err(error);
    }
    // A running editor or MCP can be renamed on Windows, but cannot be deleted yet.
    // Retain committed backups until their processes have exited, then clean on next launch.
    let backups = backups.keep();
    if let Err(error) = fs::write(backups.join(COMMITTED), replacements.len().to_string()) {
        log::warn!(
            "Could not mark update backup {} for cleanup: {error}",
            backups.display()
        );
    } else if let Err(error) = cleanup_backup(&backups) {
        log::debug!("Update backup will be cleaned after restart: {error}");
    }
    Ok(())
}

fn cleanup_backup(path: &Path) -> Result<()> {
    let count: usize = fs::read_to_string(path.join(COMMITTED))?.parse()?;
    ensure!((1..=2).contains(&count), "invalid update backup marker");
    for index in 0..count {
        let item = path.join(index.to_string());
        match fs::symlink_metadata(&item) {
            Ok(metadata) if metadata.is_dir() && !metadata.is_symlink() => {
                fs::remove_dir_all(item)?
            }
            Ok(_) => fs::remove_file(item)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    fs::remove_file(path.join(COMMITTED))?;
    fs::remove_dir(path)?;
    Ok(())
}

fn cleanup_backups(parent: &Path) {
    let Ok(entries) = fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten() {
        if entry
            .file_name()
            .to_string_lossy()
            .starts_with(BACKUP_PREFIX)
            && entry.file_type().is_ok_and(|kind| kind.is_dir())
            && entry.path().join(COMMITTED).is_file()
        {
            let _ = cleanup_backup(&entry.path());
        }
    }
}

pub(super) fn cleanup_previous_update() {
    let Ok(executable) = std::env::current_exe().and_then(fs::canonicalize) else {
        return;
    };
    let bundle = installed_bundle(&executable);
    if let Some(parent) = bundle.as_deref().unwrap_or(&executable).parent()
        && let Ok(_lock) = lock_installation(parent)
    {
        cleanup_backups(parent);
    }
}

#[cfg(test)]
mod tests;
