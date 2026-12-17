//! Frozen map sources shared by map validation and editor workflows.
use anyhow::{Context, Result, ensure};
use ra2_map_assets::map_resources::MapResources;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};
use vera20k_core::{
    assets::mix_archive::MixArchive,
    util::sha256::{Sha256, digest_hex, sha256_hex},
};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Input {
    Disk {
        path: PathBuf,
    },
    Archive {
        path: PathBuf,
        member: String,
        #[serde(default)]
        containers: Vec<String>,
    },
}

impl Input {
    pub(crate) fn path(&self) -> &Path {
        match self {
            Self::Disk { path } | Self::Archive { path, .. } => path,
        }
    }
    pub(crate) fn name(&self) -> Result<&str> {
        match self {
            Self::Disk { path } => path
                .file_name()
                .and_then(|s| s.to_str())
                .context("Map filename is required"),
            Self::Archive { member, .. } => Ok(member),
        }
    }
    pub(crate) fn check(&self) -> Result<()> {
        let path = self.path();
        let text = path.to_str().context("Path must be Unicode")?;
        ensure!(
            path.is_absolute()
                && !text.chars().any(char::is_control)
                && text.chars().count() <= 4096,
            "Use an absolute path of at most 4096 printable characters"
        );
        if let Self::Archive {
            member, containers, ..
        } = self
        {
            fn check_member(name: &str) -> Result<()> {
                ensure!(
                    !name.is_empty()
                        && name.chars().count() <= 256
                        && !name
                            .chars()
                            .any(|c| c.is_control() || matches!(c, '/' | '\\' | ':'))
                        && name != "."
                        && name != "..",
                    "Use a MIX member filename without a directory"
                );
                Ok(())
            }
            check_member(member)?;
            ensure!(
                containers.len() <= 8,
                "At most eight nested MIX containers are supported"
            );
            for name in containers {
                check_member(name)?;
            }
        }
        Ok(())
    }
}

fn read(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let file = File::open(path).with_context(|| path.display().to_string())?;
    ensure!(
        file.metadata()?.is_file(),
        "Input must be a regular file: {}",
        path.display()
    );
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= limit,
        "Input exceeds {limit} bytes: {}",
        path.display()
    );
    Ok(bytes)
}
fn optional_read(path: &Path, limit: usize) -> Result<Option<Vec<u8>>> {
    match read(path, limit) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error)
            if error
                .downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) =>
        {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}
fn file_sha(path: &Path, cancelled: &dyn Fn() -> bool) -> Result<Option<String>> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    ensure!(
        file.metadata()?.is_file(),
        "Target must be a regular file: {}",
        path.display()
    );
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 65536];
    loop {
        ensure!(!cancelled(), "Map source read cancelled");
        let len = file.read(&mut buffer)?;
        if len == 0 {
            break;
        }
        hash.update(&buffer[..len]);
    }
    Ok(Some(digest_hex(hash.finalize())))
}

pub(crate) fn resource_config_bytes(input: &Input) -> Result<Option<Vec<u8>>> {
    match input {
        Input::Disk { path } => optional_read(&MapResources::sidecar(path), 65536),
        Input::Archive { .. } => Ok(None),
    }
}
pub(crate) fn source_bytes(
    input: &Input,
    cancelled: &dyn Fn() -> bool,
) -> Result<(Vec<u8>, Value)> {
    ensure!(!cancelled(), "Map source read cancelled");
    match input {
        Input::Disk { path } => Ok((
            read(path, 32 * 1024 * 1024)?,
            json!({"kind":"disk","path":path}),
        )),
        Input::Archive {
            path,
            member,
            containers,
        } => {
            let archive_sha256 = file_sha(path, cancelled)?.context("Archive does not exist")?;
            let mut archive = MixArchive::load(path)?;
            let mut chain = Vec::new();
            for name in containers {
                ensure!(!cancelled(), "Map source read cancelled");
                let bytes = archive
                    .get_by_name(name)
                    .with_context(|| format!("MIX container not found: {name}"))?;
                ensure!(
                    bytes.len() <= 256 * 1024 * 1024,
                    "Nested MIX exceeds 256 MiB"
                );
                chain.push(
                    json!({"member":name,"sha256":sha256_hex(bytes),"byte_length":bytes.len()}),
                );
                archive = MixArchive::from_bytes(bytes.to_vec())?;
            }
            let bytes = archive
                .get_by_name(member)
                .with_context(|| format!("MIX map member not found: {member}"))?;
            ensure!(bytes.len() <= 32 * 1024 * 1024, "Map exceeds 32 MiB");
            let bytes = bytes.to_vec();
            ensure!(
                file_sha(path, cancelled)?.as_deref() == Some(&archive_sha256),
                "Archive changed during validation"
            );
            Ok((
                bytes,
                json!({"kind":"archive","path":path,"archive_sha256":archive_sha256,"containers":chain,"member":member}),
            ))
        }
    }
}
