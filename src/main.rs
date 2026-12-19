#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use std::path::PathBuf;
#[cfg(feature = "smoke-test")]
use std::sync::{Arc, Mutex};

#[cfg(feature = "smoke-test")]
use anyhow::bail;
use anyhow::{Context, Result, ensure};
use clap::{CommandFactory, FromArgMatches};
#[cfg(feature = "smoke-test")]
use ra2_map_app::app::SmokeOutcome;
use ra2_map_app::app::{EditorApp, LaunchOptions};
use ra2_map_document::new_map::{
    MAX_MAP_DIMENSION, MAX_MAP_SPAN, MAX_PLAYERS, MIN_MAP_DIMENSION, NewMapOptions,
};
use ra2_map_i18n::tr;
use ra2_map_io::cli::Headless;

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
    let cli = match Cli::read(std::env::args_os()) {
        Ok(cli) => cli,
        Err(error) => {
            // The batch contract reserves exit code 2 for per-map failures.
            error.print()?;
            if error.use_stderr() {
                std::process::exit(1);
            }
            return Ok(());
        }
    };
    if let Some(lock_path) = cli.wait_for_parent_lock {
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
    if let Some(command) = cli.command {
        std::process::exit(command.run()?);
    }
    let options = cli.window.launch()?;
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
            .with_title(tr!(common.editor_title))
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
    .map_err(|error| anyhow::anyhow!(tr!(workspace.editor_start_failed, error = error)))?;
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

#[derive(clap::Parser, Debug)]
#[command(
    name = "ra2-map-editor",
    display_name = "YR Map Editor",
    version,
    about = "Open the map editor or run a headless command."
)]
struct Cli {
    #[arg(long, hide = true, global = true)]
    wait_for_parent_lock: Option<PathBuf>,
    #[command(flatten)]
    window: WindowArgs,
    #[command(subcommand)]
    command: Option<Headless>,
}

impl Cli {
    fn read(args: impl IntoIterator<Item = std::ffi::OsString>) -> clap::error::Result<Self> {
        let mut command = Self::command();
        let mut matches = command.try_get_matches_from_mut(args)?;
        if matches.subcommand_name().is_some() && matches.contains_id("WindowArgs") {
            return Err(command.error(
                clap::error::ErrorKind::ArgumentConflict,
                "Place batch options after the command. Window options apply only to the GUI.",
            ));
        }
        // A profile sets both paths at its position on the command line.
        let profile = matches.index_of("profile");
        for path in ["game_dir", "playtest_exe"] {
            if matches.index_of(path) < profile {
                matches.remove_one::<PathBuf>(path);
            }
        }
        Self::from_arg_matches_mut(&mut matches)
    }
}

#[derive(clap::Args, Debug)]
struct WindowArgs {
    /// Game resources (or RA2_DIR, otherwise the folder picker).
    #[arg(long, value_name = "PATH", overrides_with = "game_dir")]
    game_dir: Option<PathBuf>,
    /// Mod profile JSON (resources, schema and executable).
    #[arg(long, value_name = "FILE", overrides_with = "profile")]
    profile: Option<PathBuf>,
    /// Open a disk file or MIX resource.
    #[arg(
        long,
        value_name = "PATH_OR_NAME",
        conflicts_with = "new_map",
        overrides_with = "map"
    )]
    map: Option<String>,
    #[arg(
        long, overrides_with = "new_map", value_name = "WxH", value_parser = parse_size,
        help = format!("Create a map ({MIN_MAP_DIMENSION}..{MAX_MAP_DIMENSION} per dimension, W+H <= {MAX_MAP_SPAN})")
    )]
    new_map: Option<NewMapOptions>,
    /// TEMPERATE, SNOW, URBAN, NEWURBAN, DESERT or LUNAR.
    #[arg(
        long,
        requires = "new_map",
        value_name = "NAME",
        overrides_with = "theater"
    )]
    theater: Option<String>,
    #[arg(
        long, overrides_with = "players", requires = "new_map", value_name = "N",
        help = format!("Player starts for --new-map (2..{MAX_PLAYERS}, default 2)")
    )]
    players: Option<u8>,
    /// VERA20k executable for isolated playtests.
    #[arg(long, value_name = "PATH", overrides_with = "playtest_exe")]
    playtest_exe: Option<PathBuf>,
    /// TMP resource (default clear01.tem).
    #[arg(long, value_name = "NAME", overrides_with = "tmp")]
    tmp: Option<String>,
    /// TMP sub-tile (default 0).
    #[arg(long, value_name = "INDEX", overrides_with = "sub_tile")]
    sub_tile: Option<usize>,
    /// Unit-palette SHP resource (default gi.shp).
    #[arg(long, value_name = "NAME", overrides_with = "shp")]
    shp: Option<String>,
    /// SHP frame (default 0).
    #[arg(long, value_name = "INDEX", overrides_with = "frame")]
    frame: Option<usize>,
    /// CJK font override.
    #[arg(long, value_name = "PATH", overrides_with = "font")]
    font: Option<PathBuf>,
    /// Verify assets or the map specified by --map.
    #[arg(long, hide = !cfg!(feature = "smoke-test"), overrides_with = "smoke_test")]
    smoke_test: bool,
    /// Exercise editing, undo/redo, recovery, save, reopen and capture.
    #[arg(long, hide = !cfg!(feature = "smoke-test"), overrides_with = "p2_smoke_test")]
    p2_smoke_test: bool,
    /// Directory for smoke test artifacts.
    #[arg(long, value_name = "PATH", hide = !cfg!(feature = "smoke-test"), overrides_with = "smoke_output")]
    smoke_output: Option<PathBuf>,
}

fn parse_size(text: &str) -> Result<NewMapOptions> {
    let (width, height) = text
        .split_once(['x', 'X'])
        .context(tr!(workspace.new_map_size))?;
    Ok(NewMapOptions {
        width: width.parse().context(tr!(workspace.invalid_map_width))?,
        height: height.parse().context(tr!(workspace.invalid_map_height))?,
        ..Default::default()
    })
}

impl WindowArgs {
    fn launch(self) -> Result<LaunchOptions> {
        #[cfg(not(feature = "smoke-test"))]
        ensure!(
            !self.smoke_test && !self.p2_smoke_test && self.smoke_output.is_none(),
            "窗口烟测未编入当前二进制，请使用 cargo run --features smoke-test -- ..."
        );
        let profile = self
            .profile
            .as_deref()
            .map(ra2_map_assets::profile::Profile::read)
            .transpose()?;
        let mut new_map = self.new_map;
        if let Some(new) = &mut new_map {
            if let Some(theater) = self.theater {
                new.theater = theater.to_ascii_uppercase();
            }
            if let Some(players) = self.players {
                new.players = players;
            }
            new.validate()?;
        }
        let options = LaunchOptions {
            game_dir: self
                .game_dir
                .or_else(|| profile.as_ref().map(|p| p.game_dir.clone())),
            playtest_exe: self
                .playtest_exe
                .or_else(|| profile.and_then(|p| p.playtest_exe)),
            map: self.map.map(cli_map_argument).transpose()?,
            new_map,
            tmp: self.tmp,
            sub_tile: self.sub_tile,
            shp: self.shp,
            frame: self.frame,
            font: self.font,
            #[cfg(feature = "smoke-test")]
            p2_smoke: self.p2_smoke_test,
            #[cfg(feature = "smoke-test")]
            smoke_output: None,
        };
        #[cfg(feature = "smoke-test")]
        let mut options = options;
        #[cfg(feature = "smoke-test")]
        if self.smoke_test || self.p2_smoke_test {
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
            options.smoke_output = Some(self.smoke_output.unwrap_or_else(|| {
                PathBuf::from(if options.p2_smoke {
                    "target/p2-smoke"
                } else if options.map.is_some() {
                    "target/p1-smoke"
                } else {
                    "target/p0-smoke"
                })
            }));
        }
        Ok(options)
    }
}

fn cli_map_argument(name: String) -> Result<String> {
    let path = std::path::Path::new(&name);
    if path.is_file() {
        // CLI accepts both disk paths and archive member names. Preserve bare
        // relative disk files before the loader classifies the input syntax.
        path.canonicalize()
            .with_context(|| tr!(workspace.resolve_map_path_failed, name = name))?
            .into_os_string()
            .into_string()
            .map_err(|_| anyhow::anyhow!(tr!(workspace.invalid_map_path)))
    } else {
        Ok(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(args: &[&str]) -> clap::error::Result<Cli> {
        Cli::read(
            std::iter::once("editor")
                .chain(args.iter().copied())
                .map(Into::into),
        )
    }

    #[test]
    fn window_options_validate_combinations_and_types() {
        assert!(read(&[]).unwrap().command.is_none());
        for args in [
            &["--players", "3"][..],
            &["--theater", "snow"],
            &["--map", "a", "--new-map", "80x80"],
            &["--frame", "bad"],
            &["--map", "--players"],
            &["--game-dir", ".", "validate", "a.map"],
        ] {
            assert!(read(args).is_err(), "{args:?}");
        }
        let options = read(&["--players", "8", "--new-map", "80X60", "--theater", "snow"])
            .unwrap()
            .window
            .launch()
            .unwrap();
        let map = options.new_map.unwrap();
        assert_eq!(
            (map.width, map.height, map.players, map.theater.as_str()),
            (80, 60, 8, "SNOW")
        );
        assert!(
            read(&["--new-map", "1x1"])
                .unwrap()
                .window
                .launch()
                .is_err()
        );
    }

    #[test]
    fn restart_option_respects_end_of_options_and_command_position() {
        let cli = read(&["validate", "--", "--wait-for-parent-lock", "map.map"]).unwrap();
        assert!(cli.wait_for_parent_lock.is_none());
        assert!(matches!(cli.command, Some(Headless::Validate(_))));
        for args in [
            ["--wait-for-parent-lock", "lock", "validate", "a.map"],
            ["validate", "--wait-for-parent-lock", "lock", "a.map"],
        ] {
            assert_eq!(
                read(&args).unwrap().wait_for_parent_lock,
                Some("lock".into())
            );
        }
        assert!(read(&["--wait-for-parent-lock"]).is_err());
        let cli = read(&["wasm-check", "--", "--wait-for-parent-lock"]).unwrap();
        assert!(cli.wait_for_parent_lock.is_none());
    }

    #[test]
    fn repeated_window_options_do_not_relax_subcommand_constraints() {
        assert_eq!(
            read(&["--frame", "1", "--frame", "2"])
                .unwrap()
                .window
                .frame,
            Some(2)
        );
        for args in [
            &["wasm-check", "--kind", "rules", "--kind", "ui", "map"][..],
            &["validate", "--preset", "a", "--preset", "b", "map"],
        ] {
            assert_eq!(
                read(args).unwrap_err().kind(),
                clap::error::ErrorKind::ArgumentConflict
            );
        }
    }

    #[test]
    fn profile_sets_only_paths_not_overridden_later() {
        let cli = read(&[
            "--game-dir",
            "before",
            "--profile",
            "p.json",
            "--playtest-exe",
            "after",
        ])
        .unwrap();
        assert!(cli.window.game_dir.is_none());
        assert_eq!(cli.window.playtest_exe, Some("after".into()));
        let cli = read(&[
            "--playtest-exe",
            "before",
            "--profile",
            "p.json",
            "--game-dir",
            "after",
        ])
        .unwrap();
        assert!(cli.window.playtest_exe.is_none());
        assert_eq!(cli.window.game_dir, Some("after".into()));
    }

    #[test]
    fn smoke_options_require_the_feature_and_support_p2() {
        let args = read(&[
            "--game-dir",
            ".",
            "--new-map",
            "80x80",
            "--p2-smoke-test",
            "--smoke-output",
            "artifacts",
        ])
        .unwrap();
        let opts = args.window.launch();
        #[cfg(feature = "smoke-test")]
        {
            let opts = opts.unwrap();
            assert!(opts.p2_smoke);
            assert_eq!(opts.smoke_output, Some("artifacts".into()));
        }
        #[cfg(not(feature = "smoke-test"))]
        assert!(
            opts.err()
                .unwrap()
                .to_string()
                .contains("--features smoke-test")
        );
    }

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
        let options = read(&["--map", &name]).unwrap().window.launch().unwrap();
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
            let options = read(&["--map", &name]).unwrap().window.launch().unwrap();
            assert_eq!(options.map, Some(name));
        }
    }
}
