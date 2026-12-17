#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use std::path::PathBuf;
#[cfg(feature = "smoke-test")]
use std::sync::{Arc, Mutex};

#[cfg(feature = "smoke-test")]
use anyhow::bail;
use anyhow::{Context, Result, ensure};
#[cfg(feature = "smoke-test")]
use ra2_map_app::app::SmokeOutcome;
use ra2_map_app::app::{EditorApp, LaunchOptions};
use ra2_map_document::new_map::{MAX_MAP_DIMENSION, MAX_MAP_SPAN, MAX_PLAYERS, MIN_MAP_DIMENSION};

fn main() -> Result<()> {
    // The isolated worker blocks on its first framed request before opening any
    // resources. Keep this before normal logging, argument parsing and GUI setup.
    if std::env::args_os().nth(1).as_deref()
        == Some(std::ffi::OsStr::new(
            ra2_map_assets::building_activity_worker::CLI_FLAG,
        ))
    {
        ensure!(
            std::env::args_os().count() == 2,
            "Unexpected preview worker arguments"
        );
        return ra2_map_assets::building_activity_worker::run_stdio();
    }
    if std::env::args_os().nth(1).as_deref()
        == Some(std::ffi::OsStr::new(
            ra2_map_assets::preview::picture_worker::CLI_FLAG,
        ))
    {
        ensure!(
            std::env::args_os().count() == 2,
            "Unexpected Picture worker arguments"
        );
        return ra2_map_assets::preview::picture_worker::run_stdio();
    }
    env_logger::Builder::from_env(
        env_logger::Env::default()
            .default_filter_or("ra2_map_app=info,ra2_map_assets=info,ra2_map_scene=info,ra2_map_render=info,ra2_map_io=info,vera20k_core=warn,wgpu=warn"),
    )
    .init();
    let mut args = std::env::args_os().skip(1).collect::<Vec<_>>();
    if let Some(index) = args.iter().position(|arg| arg == "--wait-for-parent-lock") {
        ensure!(index + 1 < args.len(), "Missing restart handoff lock path");
        let lock_path = PathBuf::from(args.remove(index + 1));
        args.remove(index);
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&lock_path)
            .with_context(|| format!("Could not open restart handoff {}", lock_path.display()))?;
        lock.lock()
            .context("Could not wait for the previous editor to exit")?;
        lock.unlock()
            .context("Could not release the restart handoff lock")?;
        drop(lock);
        let _ = std::fs::remove_file(lock_path);
    }
    let restart_root = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(ra2_map_io::editor_io::data_root)
        .join("ra2-map-editor")
        .join("restart-locks");
    std::fs::create_dir_all(&restart_root)?;
    let restart_lock_path = restart_root.join(format!("{}.lock", std::process::id()));
    let restart_lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&restart_lock_path)?;
    restart_lock
        .lock()
        .context("Could not acquire editor lifecycle lock")?;
    if let Some(code) = ra2_map_io::cli::run(args.clone().into_iter())? {
        std::process::exit(code);
    }
    let Some(options) = arguments(args)? else {
        return Ok(());
    };
    #[cfg(feature = "smoke-test")]
    if let Some(output) = &options.smoke_output {
        std::fs::create_dir_all(output)?;
        std::fs::write(
            output.join("report.json"),
            b"{\"passed\":false,\"status\":\"starting\"}\n",
        )?;
    }
    #[cfg(feature = "smoke-test")]
    let outcome: SmokeOutcome = Arc::new(Mutex::new(None));
    #[cfg(feature = "smoke-test")]
    let result_handle = outcome.clone();
    #[cfg(feature = "smoke-test")]
    let smoke = options.smoke_output.is_some();
    #[cfg(not(feature = "smoke-test"))]
    let smoke = false;
    #[cfg(feature = "smoke-test")]
    let persistence_path = options
        .smoke_output
        .as_ref()
        .map(|p| p.join("window-state.ron"));
    #[cfg(not(feature = "smoke-test"))]
    let persistence_path = None;
    let native = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        system_font_fallback: true,
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("尤里的复仇地图编辑器")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([900.0, 600.0]),
        multisampling: 0,
        persist_window: !smoke,
        persistence_path,
        ..Default::default()
    };
    eframe::run_native(
        "YR Map Editor",
        native,
        Box::new(move |cc| {
            #[cfg(feature = "smoke-test")]
            let app = EditorApp::new(cc, options, outcome);
            #[cfg(not(feature = "smoke-test"))]
            let app = EditorApp::new(cc, options);
            app.map(|app| Box::new(app) as Box<dyn eframe::App>)
                .map_err(Into::into)
        }),
    )
    .map_err(|error| anyhow::anyhow!("编辑器启动失败：{error}"))?;
    #[cfg(feature = "smoke-test")]
    if smoke {
        match result_handle.lock().expect("smoke outcome").take() {
            Some(Ok(())) => (),
            Some(Err(error)) => bail!(error),
            None => bail!("烟测在完成前退出"),
        }
    }
    Ok(())
}

fn arguments(arguments: Vec<std::ffi::OsString>) -> Result<Option<LaunchOptions>> {
    let mut options = LaunchOptions::default();
    #[cfg(feature = "smoke-test")]
    let mut smoke = false;
    #[cfg(feature = "smoke-test")]
    let mut smoke_output = None;
    let mut new_players = None;
    let mut new_theater = None;
    let mut args = arguments.into_iter();
    while let Some(arg) = args.next() {
        let arg = arg.to_str().context("参数名不是有效 Unicode")?;
        #[cfg(not(feature = "smoke-test"))]
        ensure!(
            !matches!(arg, "--smoke-test" | "--p2-smoke-test" | "--smoke-output"),
            "窗口烟测未编入当前二进制，请使用 `cargo run --features smoke-test -- ...`"
        );
        if matches!(arg, "--version" | "-V") {
            println!("YR Map Editor {}", env!("CARGO_PKG_VERSION"));
            return Ok(None);
        }
        if matches!(arg, "--help" | "-h") {
            #[cfg(not(feature = "smoke-test"))]
            println!("Window smoke options below require `--features smoke-test`.");
            println!(
                "YR Map Editor — P2 basic editing\n\nUsage: ra2-map-editor [OPTIONS]\n  --version, -V        Display the editor version\n  --game-dir PATH      YR game resources (or RA2_DIR; otherwise use the folder picker)\n  --profile FILE       Mod profile JSON (resources, schema, executable)\n  --map PATH_OR_NAME   Open a map file or MIX resource\n  --new-map WxH       Create map ({MIN_MAP_DIMENSION}..{MAX_MAP_DIMENSION} per dimension, W+H <= {MAX_MAP_SPAN})\n  --theater NAME      TEMPERATE, SNOW, URBAN, NEWURBAN, DESERT or LUNAR\n  --players N         Player starts for --new-map (2..{MAX_PLAYERS}; default: 2)\n  --playtest-exe PATH  VERA20k executable for isolated -SPAWN playtests\n  --tmp NAME           TMP resource (default: clear01.tem)\n  --sub-tile INDEX     TMP sub-tile (default: 0)\n  --shp NAME           Unit-palette SHP resource (default: gi.shp)\n  --frame INDEX        SHP frame (default: 0)\n  --font PATH          CJK font override\n  --smoke-test         Verify P1 map when --map is set; otherwise verify P0 assets\n  --p2-smoke-test      Edit, undo/redo, recover, save, reopen, capture; needs --map or --new-map\n                      With --playtest-exe: also run the snapshot in VERA20k for 8s\n  --smoke-output PATH  Artifact directory (default: target/p0-smoke, p1-smoke or p2-smoke)"
            );
            println!("{}", ra2_map_io::cli::HELP);
            println!("{}", ra2_map_io::wasm_mission::HELP);
            return Ok(None);
        }
        #[cfg(feature = "smoke-test")]
        {
            if arg == "--p2-smoke-test" {
                smoke = true;
                options.p2_smoke = true;
                continue;
            }
            if arg == "--smoke-test" {
                smoke = true;
                continue;
            }
        }
        ensure!(
            matches!(
                arg,
                "--game-dir"
                    | "--profile"
                    | "--map"
                    | "--new-map"
                    | "--players"
                    | "--theater"
                    | "--tmp"
                    | "--sub-tile"
                    | "--shp"
                    | "--frame"
                    | "--font"
                    | "--playtest-exe"
                    | "--smoke-output"
            ),
            "未知参数：{arg}"
        );
        let value = args.next().with_context(|| format!("{arg} 缺少参数值"))?;
        match arg {
            "--profile" => {
                let p = ra2_map_assets::profile::Profile::read(&PathBuf::from(value))?;
                options.game_dir = Some(p.game_dir);
                options.playtest_exe = p.playtest_exe;
            }
            "--new-map" => {
                let text = value.to_str().context("尺寸无效")?;
                let (width, height) = text
                    .split_once(['x', 'X'])
                    .context("--new-map 使用 WIDTHxHEIGHT，例如 80x80")?;
                let new = ra2_map_document::new_map::NewMapOptions {
                    width: width.parse().context("地图宽度无效")?,
                    height: height.parse().context("地图高度无效")?,
                    ..Default::default()
                };
                new.validate()?;
                options.new_map = Some(new);
            }
            "--game-dir" => options.game_dir = Some(value.into()),
            "--players" => {
                new_players = Some(
                    value
                        .to_str()
                        .context("玩家数量无效")?
                        .parse::<u8>()
                        .with_context(|| format!("玩家数量须为 2～{MAX_PLAYERS} 的整数"))?,
                );
            }
            "--theater" => {
                new_theater = Some(value.to_str().context("环境名称无效")?.to_ascii_uppercase())
            }
            "--map" => options.map = Some(cli_map_argument(value)?),
            "--font" => options.font = Some(value.into()),
            "--playtest-exe" => options.playtest_exe = Some(value.into()),
            #[cfg(feature = "smoke-test")]
            "--smoke-output" => smoke_output = Some(PathBuf::from(value)),
            "--tmp" => {
                options.tmp = Some(
                    value
                        .into_string()
                        .map_err(|_| anyhow::anyhow!("TMP 名称无效"))?,
                )
            }
            "--shp" => {
                options.shp = Some(
                    value
                        .into_string()
                        .map_err(|_| anyhow::anyhow!("SHP 名称无效"))?,
                )
            }
            "--sub-tile" => {
                options.sub_tile = Some(
                    value
                        .to_str()
                        .context("子块索引无效")?
                        .parse()
                        .context("子块索引应为非负整数")?,
                )
            }
            "--frame" => {
                options.frame = Some(
                    value
                        .to_str()
                        .context("帧索引无效")?
                        .parse()
                        .context("帧索引应为非负整数")?,
                )
            }
            _ => unreachable!(),
        }
    }
    if let Some(theater) = new_theater {
        let new = options
            .new_map
            .as_mut()
            .context("--theater 需要与 --new-map 一起使用")?;
        new.theater = theater;
        new.validate()?;
    }
    if let Some(players) = new_players {
        let new = options
            .new_map
            .as_mut()
            .context("--players 需要与 --new-map 一起使用")?;
        new.players = players;
        new.validate()?;
    }
    ensure!(
        options.map.is_none() || options.new_map.is_none(),
        "--map 与 --new-map 不能同时使用"
    );
    #[cfg(feature = "smoke-test")]
    if smoke {
        ensure!(
            !options.p2_smoke || options.map.is_some() || options.new_map.is_some(),
            "P2 烟测需要 --map 或 --new-map"
        );
        ensure!(
            options.new_map.is_none() || options.p2_smoke,
            "新建地图烟测请使用 --p2-smoke-test"
        );
        if options.game_dir.is_none() {
            options.game_dir = std::env::var_os("RA2_DIR").map(PathBuf::from);
        }
        ensure!(
            options.game_dir.is_some(),
            "烟测需要 --game-dir PATH 或 RA2_DIR"
        );
        options.smoke_output = Some(smoke_output.unwrap_or_else(|| {
            PathBuf::from(if options.p2_smoke {
                "target/p2-smoke"
            } else if options.map.is_some() {
                "target/p1-smoke"
            } else {
                "target/p0-smoke"
            })
        }));
    }
    Ok(Some(options))
}

fn cli_map_argument(value: std::ffi::OsString) -> Result<String> {
    let name = value
        .into_string()
        .map_err(|_| anyhow::anyhow!("地图路径无效"))?;
    let path = std::path::Path::new(&name);
    if path.is_file() {
        // CLI accepts both disk paths and archive member names. Preserve bare
        // relative disk files before the loader classifies the input syntax.
        path.canonicalize()
            .with_context(|| format!("无法解析地图路径：{name}"))?
            .into_os_string()
            .into_string()
            .map_err(|_| anyhow::anyhow!("地图路径无效"))
    } else {
        Ok(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_argument_normalizes_an_existing_bare_disk_file() {
        struct FileCleanup(PathBuf);
        impl Drop for FileCleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.0);
            }
        }
        let name = format!(
            "cli-map-{}-{}.map",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let path = std::env::current_dir().unwrap().join(&name);
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        let _cleanup = FileCleanup(path.clone());
        let options = arguments(vec!["--map".into(), name.into()])
            .unwrap()
            .unwrap();
        assert_eq!(
            options.map,
            Some(path.canonicalize().unwrap().to_str().unwrap().to_owned())
        );
    }

    #[test]
    fn map_argument_keeps_missing_archive_names_and_explicit_disk_paths() {
        let absent = format!("absent-cli-map-{}.map", std::process::id());
        assert!(!std::path::Path::new(&absent).exists());
        for name in [absent.clone(), format!("./{absent}")] {
            let options = arguments(vec!["--map".into(), name.clone().into()])
                .unwrap()
                .unwrap();
            assert_eq!(options.map, Some(name));
        }
    }
}
