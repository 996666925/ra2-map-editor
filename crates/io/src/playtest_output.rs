//! Bounded reads of one editor-created playtest directory.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs::{self, File, Metadata, OpenOptions},
    io::Read,
    path::{Path, PathBuf},
    time::{Duration, Instant, UNIX_EPOCH},
};
use vera20k_core::util::sha256::sha256_hex;

const LOG_LIMIT: u64 = 64 * 1024 * 1024;
const ENTRY_LIMIT: usize = 8192;
const REPORT_LIMIT: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct LogCursor {
    pub file_id: String,
    pub length: u64,
    pub prefix_sha256: String,
}
#[derive(Debug)]
pub struct LogPage {
    pub bytes: Vec<u8>,
    pub offset: u64,
    pub next_offset: u64,
    pub cursor: LogCursor,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub path: String,
    pub kind: String,
    pub bytes: u64,
    pub modified_unix_ms: Option<String>,
    pub origin: String,
}
#[derive(Debug)]
pub struct Inventory {
    pub entries: Vec<Entry>,
    pub text: String,
    pub sha256: String,
}

fn link(meta: &Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        false
    }
}
fn normalized(path: &Path) -> String {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::{OsStrExt, OsStringExt};
        use windows_sys::Win32::Storage::FileSystem::GetLongPathNameW;
        let input: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let mut output = vec![0u16; 32768];
        let count =
            unsafe { GetLongPathNameW(input.as_ptr(), output.as_mut_ptr(), output.len() as u32) }
                as usize;
        let expanded = if count > 0 && count < output.len() {
            std::ffi::OsString::from_wide(&output[..count])
        } else {
            path.as_os_str().to_owned()
        };
        let text = expanded.to_string_lossy();
        if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
            format!(r"\\{unc}").to_lowercase()
        } else {
            text.strip_prefix(r"\\?\")
                .unwrap_or(&text)
                .replace('/', "\\")
                .to_lowercase()
        }
    }
    #[cfg(not(windows))]
    {
        path.to_string_lossy().into_owned()
    }
}
fn root_path(root: &Path) -> Result<PathBuf> {
    ensure!(
        root.is_absolute(),
        "Playtest output directory must be absolute"
    );
    let meta = fs::symlink_metadata(root)?;
    ensure!(
        meta.is_dir() && !link(&meta),
        "Playtest directory was replaced by a link"
    );
    let canonical = root.canonicalize()?;
    ensure!(
        normalized(&canonical) == normalized(root),
        "Playtest directory was redirected: {} -> {}",
        root.display(),
        canonical.display()
    );
    Ok(canonical)
}
fn inside(root: &Path, path: &Path) -> Result<()> {
    ensure!(
        path.starts_with(root),
        "Output path is outside the playtest directory"
    );
    let mut current = root.to_owned();
    for component in path.strip_prefix(root)?.components() {
        current.push(component);
        ensure!(
            !link(&fs::symlink_metadata(&current)?),
            "Output path contains a link"
        );
    }
    Ok(())
}
#[cfg(windows)]
fn file_identity(file: &File) -> Result<(String, PathBuf)> {
    use std::os::windows::{ffi::OsStringExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle, GetFinalPathNameByHandleW,
    };
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    ensure!(
        unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } != 0,
        "Read output file identity: {}",
        std::io::Error::last_os_error()
    );
    let mut path = vec![0u16; 32768];
    let length = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle(),
            path.as_mut_ptr(),
            path.len() as u32,
            0,
        )
    } as usize;
    ensure!(
        length > 0 && length < path.len(),
        "Read output file path: {}",
        std::io::Error::last_os_error()
    );
    Ok((
        format!(
            "{:08x}-{:08x}{:08x}",
            info.dwVolumeSerialNumber, info.nFileIndexHigh, info.nFileIndexLow
        ),
        PathBuf::from(std::ffi::OsString::from_wide(&path[..length])),
    ))
}
#[cfg(unix)]
fn file_identity(file: &File) -> Result<(String, PathBuf)> {
    use std::os::{fd::AsRawFd, unix::fs::MetadataExt};
    let meta = file.metadata()?;
    Ok((
        format!("{}-{}", meta.dev(), meta.ino()),
        fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))?,
    ))
}
#[cfg(not(any(windows, unix)))]
fn file_identity(_file: &File) -> Result<(String, PathBuf)> {
    anyhow::bail!("This platform cannot validate output file handles")
}

pub fn read_log(
    root: &Path,
    stream: &str,
    offset: u64,
    limit: u32,
    previous: Option<&LogCursor>,
) -> Result<LogPage> {
    ensure!(
        (1..=1536).contains(&limit),
        "Log page must contain 1..1536 bytes"
    );
    ensure!(
        offset == 0 || previous.is_some(),
        "Continue a log using its returned cursor, or restart at offset 0"
    );
    let relative = match stream {
        "stdout" => "stdout.log",
        "stderr" => "stderr.log",
        "engine" => "logs/ra2.log",
        "exception" => "except.txt",
        _ => anyhow::bail!("Unknown playtest log stream"),
    };
    let root = root_path(root)?;
    let path = root.join(relative);
    inside(&root, &path).context("Log is not available inside this playtest directory")?;
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x00200000).share_mode(7);
    }
    let mut file = options.open(&path)?;
    let (file_id, actual_path) = file_identity(&file)?;
    ensure!(
        actual_path.starts_with(&root),
        "Log handle points outside the playtest directory"
    );
    let meta = file.metadata()?;
    ensure!(meta.is_file() && !link(&meta), "Log is not a regular file");
    let length = meta.len();
    ensure!(length <= LOG_LIMIT, "Log exceeds the 64 MiB query limit");
    ensure!(
        offset <= length,
        "Log was truncated or offset is beyond its length; restart at offset 0"
    );
    let mut bytes = Vec::with_capacity(length as usize);
    (&mut file).take(length).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 == length && file.metadata()?.len() >= length,
        "Log was truncated during the read; restart at offset 0"
    );
    if let Some(previous) = previous {
        ensure!(
            previous.file_id == file_id && previous.length <= length,
            "Log was replaced or truncated; restart at offset 0"
        );
        ensure!(
            sha256_hex(&bytes[..previous.length as usize]) == previous.prefix_sha256,
            "Existing log content changed; restart at offset 0"
        );
    }
    let cursor = LogCursor {
        file_id,
        length,
        prefix_sha256: sha256_hex(&bytes),
    };
    let end = offset.saturating_add(u64::from(limit)).min(length);
    Ok(LogPage {
        bytes: bytes[offset as usize..end as usize].to_vec(),
        offset,
        next_offset: end,
        cursor,
    })
}

pub fn inventory(root: &Path, inputs: &BTreeSet<String>) -> Result<Inventory> {
    let root = root_path(root)?;
    let started = Instant::now();
    let mut entries = Vec::new();
    let mut report_bytes = 2usize;
    let mut pending = vec![(root.clone(), 0u32)];
    while let Some((directory, depth)) = pending.pop() {
        ensure!(depth <= 32, "Playtest directory exceeds 32 levels");
        inside(&root, &directory)?;
        for item in fs::read_dir(&directory)? {
            ensure!(
                started.elapsed() < Duration::from_secs(8),
                "Playtest inventory exceeded 8 seconds"
            );
            ensure!(
                entries.len() < ENTRY_LIMIT,
                "Playtest inventory exceeds 8192 entries"
            );
            let item = item?;
            let path = item.path();
            let meta = fs::symlink_metadata(&path)?;
            let relative = path
                .strip_prefix(&root)?
                .to_str()
                .context("Output path is not valid Unicode")?
                .replace('\\', "/");
            let kind = if link(&meta) {
                "link"
            } else if meta.is_dir() {
                "directory"
            } else if meta.is_file() {
                "file"
            } else {
                "other"
            };
            if kind == "directory" {
                pending.push((path, depth + 1));
            }
            let entry = Entry {
                origin: if inputs.contains(&relative) {
                    "prepared_input"
                } else {
                    "runtime_output"
                }
                .into(),
                path: relative,
                kind: kind.into(),
                bytes: meta.len(),
                modified_unix_ms: meta
                    .modified()
                    .ok()
                    .and_then(|value| value.duration_since(UNIX_EPOCH).ok())
                    .map(|value| value.as_millis().to_string()),
            };
            report_bytes += serde_json::to_vec(&entry)?.len() + 1;
            ensure!(
                report_bytes <= REPORT_LIMIT,
                "Playtest inventory exceeds 8 MiB"
            );
            entries.push(entry);
        }
    }
    entries.sort_by(|left, right| left.path.cmp(&right.path));
    let text = serde_json::to_string(&entries)?;
    ensure!(
        text.len() <= REPORT_LIMIT,
        "Playtest inventory exceeds 8 MiB"
    );
    Ok(Inventory {
        sha256: sha256_hex(text.as_bytes()),
        text,
        entries,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    #[test]
    fn exact_bytes_continue_after_append_but_reject_truncation_replacement_and_rewrite() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("stdout.log");
        fs::write(&path, b"\xff\xe4\xbd\xa0\n").unwrap();
        let first = read_log(root.path(), "stdout", 0, 2, None).unwrap();
        assert_eq!(first.bytes, [255, 228]);
        #[cfg(windows)]
        {
            use std::os::windows::ffi::{OsStrExt, OsStringExt};
            use windows_sys::Win32::Storage::FileSystem::GetShortPathNameW;
            let input: Vec<u16> = root
                .path()
                .as_os_str()
                .encode_wide()
                .chain(Some(0))
                .collect();
            let mut buffer = vec![0u16; 32768];
            let count = unsafe {
                GetShortPathNameW(input.as_ptr(), buffer.as_mut_ptr(), buffer.len() as u32)
            } as usize;
            assert!(count > 0 && count < buffer.len());
            let short = PathBuf::from(std::ffi::OsString::from_wide(&buffer[..count]));
            let alias = read_log(&short, "stdout", 0, 2, None).unwrap();
            assert_eq!(alias.bytes, first.bytes);
            assert_eq!(alias.cursor.file_id, first.cursor.file_id);
        }
        OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"next")
            .unwrap();
        let second = read_log(
            root.path(),
            "stdout",
            first.next_offset,
            20,
            Some(&first.cursor),
        )
        .unwrap();
        assert_eq!(second.bytes, b"\xbd\xa0\nnext");
        assert_eq!(second.cursor.file_id, first.cursor.file_id);
        fs::write(&path, b"other-long-content").unwrap();
        assert!(read_log(root.path(), "stdout", 2, 2, Some(&first.cursor)).is_err());
        fs::write(&path, b"a").unwrap();
        assert!(read_log(root.path(), "stdout", 2, 2, Some(&first.cursor)).is_err());
        fs::rename(&path, root.path().join("old.log")).unwrap();
        fs::write(&path, b"\xff\xe4\xbd\xa0\n").unwrap();
        assert!(read_log(root.path(), "stdout", 2, 2, Some(&first.cursor)).is_err());
        assert!(read_log(root.path(), "../../other", 0, 1, None).is_err());
        assert!(read_log(root.path(), "stdout", 1, 1, None).is_err());
    }
    #[test]
    fn inventory_is_sorted_frozen_and_marks_actual_prepared_inputs() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("logs")).unwrap();
        fs::write(root.path().join("spawnmap.ini"), b"map").unwrap();
        fs::write(root.path().join("logs/ra2.log"), b"log").unwrap();
        let inputs = BTreeSet::from(["spawnmap.ini".into()]);
        let first = inventory(root.path(), &inputs).unwrap();
        assert_eq!(first.entries.len(), 3);
        assert_eq!(first.entries[1].path, "logs/ra2.log");
        assert_eq!(first.entries[1].origin, "runtime_output");
        assert_eq!(first.entries[2].origin, "prepared_input");
        assert_eq!(first.sha256, sha256_hex(first.text.as_bytes()));
        fs::write(root.path().join("later.txt"), b"later").unwrap();
        assert_eq!(first.entries.len(), 3);
        assert_eq!(inventory(root.path(), &inputs).unwrap().entries.len(), 4);
    }
    #[test]
    fn oversized_logs_and_deep_trees_fail_explicitly() {
        let root = tempfile::tempdir().unwrap();
        File::create(root.path().join("stdout.log"))
            .unwrap()
            .set_len(LOG_LIMIT + 1)
            .unwrap();
        assert!(read_log(root.path(), "stdout", 0, 1, None).is_err());
        let mut path = root.path().to_owned();
        for _ in 0..33 {
            path.push("d");
            fs::create_dir(&path).unwrap();
        }
        assert!(inventory(root.path(), &BTreeSet::new()).is_err());
    }
    #[cfg(windows)]
    #[test]
    fn directory_junction_is_listed_without_following_and_cannot_supply_logs() {
        use std::os::windows::process::CommandExt;
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("ra2.log"), b"outside").unwrap();
        // mklink creates only this test's junction; no shell input is interpolated.
        let mut command = std::process::Command::new("cmd.exe");
        command
            .args(["/c", "mklink", "/J"])
            .arg(root.path().join("logs"))
            .arg(outside.path())
            .creation_flags(0x08000000);
        assert!(command.output().unwrap().status.success());
        let result = inventory(root.path(), &BTreeSet::new()).unwrap();
        assert_eq!(result.entries.len(), 1);
        assert_eq!(result.entries[0].kind, "link");
        assert!(read_log(root.path(), "engine", 0, 20, None).is_err());
        fs::create_dir(outside.path().join("nested")).unwrap();
        assert!(inventory(&root.path().join("logs/nested"), &BTreeSet::new()).is_err());
        fs::remove_dir(root.path().join("logs")).unwrap();
        assert!(outside.path().join("ra2.log").exists());
    }
}
