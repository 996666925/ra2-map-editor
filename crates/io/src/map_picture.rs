//! Run VERA's tactical map-picture renderer on an isolated authoring snapshot.
use crate::editor_io::SessionResources;
use anyhow::{Context, Result, ensure};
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
    let exe = fs::canonicalize(exe)
        .context("VERA20k 可执行文件不存在；请在试玩设置中选择支持 --map-picture 的版本")?;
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
        enable_hd_art_capture(&mut command, &game_dir.directory);
        command
            .stdin(Stdio::null())
            .stdout(fs::File::create(folder.join("stdout.log"))?)
            .stderr(fs::File::create(folder.join("stderr.log"))?);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        let mut child = command.spawn().context("启动 VERA20k 高清预览失败")?;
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
                    result.context("等待 VERA20k 高清预览失败")?;
                    anyhow::bail!("VERA20k 高清预览超时");
                }
            }
        };
        ensure!(
            status.success(),
            "VERA20k 高清预览失败（{status}），请确认引擎支持 --map-picture；日志：{}",
            folder.display()
        );
        let image = image::open(&output)
            .context("VERA20k 未生成有效的高清预览 PNG")?
            .to_rgba8();
        ensure!(
            image.width() > 0
                && image.height() > 0
                && image.width() <= 4096
                && image.height() <= 4096,
            "VERA20k 高清预览尺寸无效"
        );
        Ok(image)
    })();
    // Failed runs retain their engine logs. Only our own successful session is removed.
    if result.is_ok() {
        let _ = fs::remove_dir_all(&folder);
    }
    result
}

/// The engine's map-picture capture has no mouse-wheel input. When the staged
/// game resources contain a VERA HD art pack, explicitly enable the same 200%
/// HD presentation used by the live battlefield. Explicit process overrides
/// remain authoritative for reproducible captures.
fn enable_hd_art_capture(command: &mut Command, game_dir: &Path) {
    if std::env::var_os("VERA20K_HD_ART_PACK").is_none()
        && let Some(pack) = hd_art_pack(game_dir)
    {
        command.env("VERA20K_HD_ART_PACK", pack);
        if std::env::var_os("VERA20K_HD_ART").is_none() {
            command.env("VERA20K_HD_ART", "1");
        }
        if std::env::var_os("VERA20K_HD_CAPTURE_ZOOM").is_none() {
            command.env("VERA20K_HD_CAPTURE_ZOOM", "200");
        }
    }
}

fn hd_art_pack(game_dir: &Path) -> Option<std::path::PathBuf> {
    let pack = game_dir.join("hd_art/pack");
    let reference = fs::metadata(pack.join("reference.pal")).ok()?;
    (reference.len() >= 768).then_some(pack)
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
        assert_eq!(hd_art_pack(game.path()), Some(pack));
    }
}
