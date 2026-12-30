//! Run VERA's tactical map-picture renderer on an isolated authoring snapshot.
use crate::editor_io::SessionResources;
use anyhow::{Context, Result, ensure};
use ra2_map_i18n::tr;
use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub fn export(
    bytes: &[u8],
    exe: &Path,
    directory: &Path,
    root: &Path,
    path: &Path,
) -> Result<[u32; 2]> {
    let resources = SessionResources::read(directory, None, None)?;
    export_with_resources(bytes, exe, &resources, root, path)
}

pub(crate) fn export_with_resources(
    bytes: &[u8],
    exe: &Path,
    resources: &SessionResources,
    root: &Path,
    path: &Path,
) -> Result<[u32; 2]> {
    let image = render_with_resources(bytes, exe, resources, root)?;
    let size = [image.width(), image.height()];
    crate::publication::write_png(&image, path)?;
    Ok(size)
}

pub(crate) fn render_with_resources(
    bytes: &[u8],
    exe: &Path,
    resources: &SessionResources,
    root: &Path,
) -> Result<image::RgbaImage> {
    let exe =
        fs::canonicalize(exe).context(tr!(files.vera20k_executable_not_found_select_version))?;
    let folder = root.join("map-pictures").join(crate::editor_io::unique());
    fs::create_dir_all(&folder)?;
    let folder = fs::canonicalize(folder)?;
    let result = (|| {
        let game_dir = resources.prepare(bytes, &folder, &Default::default())?;
        let map = folder.join("snapshot.map");
        let output = folder.join("picture.png");
        fs::write(&map, bytes)?;
        let mut command = Command::new(&exe);
        command
            .arg("--map-picture")
            .arg(&map)
            .arg("--sha256")
            .arg(vera20k_core::util::sha256::sha256_hex(bytes))
            .arg("--output")
            .arg(&output)
            .arg("--area")
            .arg("view")
            .arg("--max-size")
            .arg("4096x4096")
            .current_dir(&folder)
            .env("RA2_DIR", &game_dir.directory);
        enable_hd_art_capture(&mut command, &folder, &game_dir.directory);
        command
            .stdin(Stdio::null())
            .stdout(fs::File::create(folder.join("stdout.log"))?)
            .stderr(fs::File::create(folder.join("stderr.log"))?);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        let mut child = command
            .spawn()
            .context(tr!(files.failed_start_vera20k_hd_preview))?;
        let started = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if started.elapsed() < Duration::from_secs(180) => {
                    std::thread::sleep(Duration::from_millis(100));
                }
                result => {
                    let _ = child.kill();
                    let _ = child.wait();
                    result.context(tr!(files.failed_waiting_vera20k_hd_preview))?;
                    anyhow::bail!(tr!(files.vera20k_hd_preview_timed_out));
                }
            }
        };
        ensure!(
            status.success(),
            tr!(
                files.vera20k_hd_preview_failed_status_check,
                path = folder.display(),
                status = status
            )
        );
        let image = image::open(&output)
            .context(tr!(files.vera20k_did_not_generate_valid_hd))?
            .to_rgba8();
        ensure!(
            image.width() > 0
                && image.height() > 0
                && image.width() <= 4096
                && image.height() <= 4096,
            tr!(files.invalid_vera20k_hd_preview_dimensions)
        );
        Ok(image)
    })();
    // Failed runs retain their engine logs. Only our own successful session is removed.
    if result.is_ok() {
        let _ = fs::remove_dir_all(&folder);
    }
    result
}

/// The editor may stage loose mod art in the asset root or a distinct mod
/// folder. Prefer the selected mod, just as the game does.
pub(crate) fn session_hd_pack(folder: &Path, game_dir: &Path) -> Option<std::path::PathBuf> {
    hd_art_pack(&folder.join("settings/Mods/MapResources")).or_else(|| hd_art_pack(game_dir))
}

fn enable_hd_art_capture(command: &mut Command, folder: &Path, game_dir: &Path) {
    if std::env::var_os("VERA20K_HD_ART_PACK").is_none() {
        let Some(pack) = session_hd_pack(folder, game_dir) else {
            return;
        };
        command.env("VERA20K_HD_ART_PACK", pack);
    }
    // Windowless captures need the HD switch even when the user supplied
    // the pack path. Respect explicit render and capture zoom overrides.
    if std::env::var_os("VERA20K_HD_ART").is_none() {
        command.env("VERA20K_HD_ART", "1");
    }
    if std::env::var_os("VERA20K_HD_CAPTURE_ZOOM").is_none() {
        command.env("VERA20K_HD_CAPTURE_ZOOM", "200");
    }
}

fn hd_art_pack(game_dir: &Path) -> Option<std::path::PathBuf> {
    let pack = game_dir.join("hd_art/pack");
    // Only indexed sprite replacements need the reference palette. The
    // engine loads the other HD layers independently from their directories.
    let sprites = fs::metadata(pack.join("reference.pal"))
        .is_ok_and(|file| file.is_file() && (768..=65536).contains(&file.len()));
    let layers = ["ground", "terrain", "objects", "voxels", "sidebar"];
    (sprites || layers.iter().any(|layer| pack.join(layer).is_dir())).then_some(pack)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_only_valid_hd_art_pack_roots_in_the_prepared_game_directory() {
        let game = tempfile::tempdir().unwrap();
        assert!(hd_art_pack(game.path()).is_none());

        let pack = game.path().join("hd_art/pack");
        fs::create_dir_all(&pack).unwrap();
        fs::write(pack.join("reference.pal"), [0; 767]).unwrap();
        assert!(hd_art_pack(game.path()).is_none());

        fs::write(pack.join("reference.pal"), [0; 768]).unwrap();
        let session = tempfile::tempdir().unwrap();
        assert_eq!(session_hd_pack(session.path(), game.path()), Some(pack));
        let selected = session
            .path()
            .join("settings/Mods/MapResources/hd_art/pack");
        fs::create_dir_all(&selected).unwrap();
        fs::create_dir(selected.join("ground")).unwrap();
        assert_eq!(
            session_hd_pack(session.path(), game.path()),
            Some(selected.clone())
        );
        fs::write(selected.join("reference.pal"), [0; 768]).unwrap();
        assert_eq!(session_hd_pack(session.path(), game.path()), Some(selected));
    }
}
