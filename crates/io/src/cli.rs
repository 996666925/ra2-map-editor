//! Stable, display-free batch validation and publication. No egui context/device.
use anyhow::{Context, Result, ensure};
use ra2_map_assets::{
    assets::Install,
    profile::{Profile, Revision},
};
use ra2_map_document::{
    document::MapDocument,
    mission::{self, Severity},
};
use ra2_map_scene::{map, visual::ViewOptions};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Commands that run without starting a window or GPU.
#[derive(clap::Parser, Debug)]
pub enum Headless {
    /// Validate maps and their dependencies.
    Validate(BatchOptions),
    /// Run an authored mission or Battle in the engine and print its JSON report.
    ScenarioCheck(ScenarioOptions),
    /// Export full-map PNG images.
    Export(BatchOptions),
    /// Publish maps with PreviewPack and version sidecars.
    Publish(BatchOptions),
    #[command(flatten)]
    Wasm(crate::wasm_mission::WasmCommand),
}

#[derive(clap::Args, Debug)]
pub struct ScenarioOptions {
    /// Resource installation (defaults to RA2_DIR).
    #[arg(long)]
    game_dir: Option<PathBuf>,
    /// Use a standalone mod instead of the editor's map resource sidecar.
    #[arg(long)]
    mod_dir: Option<PathBuf>,
    /// Run Battle with one normal AI instead of a fresh campaign mission.
    #[arg(long, conflicts_with = "difficulty")]
    battle: bool,
    /// Campaign difficulty, from 0 (easy) through 2 (hard). Defaults to 1.
    #[arg(long, value_parser = clap::value_parser!(i32).range(0..=2))]
    difficulty: Option<i32>,
    /// Maximum simulation steps after accepting the default dropship loadout.
    #[arg(long, default_value = "300")]
    frames: std::num::NonZeroU32,
    /// Loose map path or archive entry.
    map: String,
}

impl ScenarioOptions {
    fn run(self) -> Result<i32> {
        use vera20k_core::{
            GameAssetManager,
            assets::{
                asset_manager::{MediaArchiveMode, mod_resources},
                mod_definition::ModDefinition,
            },
            util::mod_package::ModFolder,
        };
        let game = self
            .game_dir
            .or_else(|| std::env::var_os("RA2_DIR").map(PathBuf::from))
            .context("--game-dir or RA2_DIR is required")?;
        let mut assets = if let Some(path) = self.mod_dir {
            let folder = ModFolder::open(&path, None)?;
            let definition = ModDefinition::read(&folder).map_err(anyhow::Error::msg)?;
            let config = mod_resources(&folder, &definition, &Default::default())
                .map_err(anyhow::Error::msg)?;
            let mut manager = GameAssetManager::with_mod_and_ares(
                &game,
                Some(&folder),
                MediaArchiveMode::STOCK_DIGITAL,
                config
                    .effective_ares(Default::default())
                    .map_err(anyhow::Error::msg)?,
                &config.archives,
            )?
            .with_resource_config(&config)?;
            manager.set_phobos_setting(
                config
                    .effective_phobos(Default::default())
                    .map_err(anyhow::Error::msg)?,
            );
            manager.set_kratos_setting(
                config
                    .effective_kratos(Default::default())
                    .map_err(anyhow::Error::msg)?,
            );
            manager
        } else {
            let resources =
                ra2_map_assets::map_resources::MapResources::read(Path::new(&self.map))?;
            ra2_map_assets::assets::open_manager(&game, resources.as_ref())?
        };
        assets.open_for_play();
        let difficulty = (!self.battle).then_some(self.difficulty.unwrap_or(1));
        let report = vera20k_core::headless_scenario::check_selected(
            &mut assets,
            &self.map,
            difficulty,
            self.frames,
        )?;
        println!("{}", serde_json::to_string_pretty(&report)?);
        Ok(0)
    }
}

#[derive(clap::Args, Debug)]
#[command(
    after_help = "Use -- before map names beginning with a dash.\nExit codes: 0 success, 1 setup or arguments, 2 per-map failure."
)]
pub struct BatchOptions {
    /// Resource installation (defaults to RA2_DIR).
    #[arg(long, value_name = "PATH", overrides_with = "game_dir")]
    game_dir: Option<PathBuf>,
    /// Version 1 Mod profile.
    #[arg(long, value_name = "FILE", overrides_with = "profile")]
    profile: Option<PathBuf>,
    /// Version 1 JSON preset. Explicit options override it.
    #[arg(long, value_name = "FILE")]
    preset: Option<PathBuf>,
    /// Write a JSON batch report in addition to stdout.
    #[arg(long, value_name = "FILE", overrides_with = "report")]
    report: Option<PathBuf>,
    /// Destination directory required for export and publish.
    #[arg(long, value_name = "DIR", overrides_with = "output")]
    output: Option<PathBuf>,
    /// PNG edge limit (0 for native size, default 4096).
    #[arg(long, value_name = "N", overrides_with = "max_edge")]
    max_edge: Option<u32>,
    /// Fail validation on warnings.
    #[arg(long, overrides_with = "strict")]
    strict: bool,
    /// Skip known mission and media dependencies.
    #[arg(long, overrides_with = "no_dependencies")]
    no_dependencies: bool,
    /// Replace existing output artifacts. Inputs remain protected.
    #[arg(long, overrides_with = "overwrite")]
    overwrite: bool,
    #[arg(required = true, value_name = "MAP")]
    maps: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Preset {
    pub version: u32,
    pub game_dir: Option<PathBuf>,
    pub profile: Option<PathBuf>,
    pub output: Option<PathBuf>,
    pub max_edge: u32,
    pub strict: bool,
    pub dependencies: bool,
}
impl Default for Preset {
    fn default() -> Self {
        Self {
            version: 1,
            game_dir: None,
            profile: None,
            output: None,
            max_edge: 4096,
            strict: false,
            dependencies: true,
        }
    }
}
impl Preset {
    /// CLI and editor publication parse the same frozen preset representation.
    pub fn from_bytes(path: &Path, bytes: &[u8]) -> Result<Self> {
        ensure!(bytes.len() <= 65536, "preset too large");
        let mut preset: Self = serde_json::from_slice(bytes)?;
        ensure!(preset.version == 1, "unsupported preset version");
        ensure!(preset.max_edge <= 16384, "max edge must be 0..16384");
        let parent = path.parent().context("preset directory")?;
        for value in [
            &mut preset.game_dir,
            &mut preset.profile,
            &mut preset.output,
        ]
        .into_iter()
        .flatten()
        {
            if value.is_relative() {
                *value = parent.join(&*value);
            }
        }
        Ok(preset)
    }
}
struct Args {
    command: String,
    preset: Preset,
    report: Option<PathBuf>,
    overwrite: bool,
    maps: Vec<String>,
    preset_file: Option<PathBuf>,
}

impl BatchOptions {
    fn resolve(self, command: &'static str) -> Result<Args> {
        let mut preset = if let Some(path) = &self.preset {
            use std::io::Read;
            let mut bytes = Vec::new();
            std::fs::File::open(path)?
                .take(65537)
                .read_to_end(&mut bytes)?;
            Preset::from_bytes(path, &bytes)?
        } else {
            Preset::default()
        };
        preset.game_dir = self.game_dir.or(preset.game_dir);
        preset.profile = self.profile.or(preset.profile);
        preset.output = self.output.or(preset.output);
        preset.max_edge = self.max_edge.unwrap_or(preset.max_edge);
        preset.strict |= self.strict;
        preset.dependencies &= !self.no_dependencies;
        let mut out = Args {
            command: command.to_owned(),
            preset,
            report: self.report,
            overwrite: self.overwrite,
            maps: self.maps,
            preset_file: self.preset,
        };
        ensure!(out.preset.max_edge <= 16384, "max edge must be 0..16384");
        if let Some(path) = &out.preset.profile {
            let p = Profile::read(path)?;
            ensure!(
                out.preset
                    .game_dir
                    .as_ref()
                    .is_none_or(|d| std::fs::canonicalize(d).ok()
                        == std::fs::canonicalize(&p.game_dir).ok()),
                "--profile and --game-dir conflict"
            );
            out.preset.game_dir = Some(p.game_dir);
        }
        if out.preset.game_dir.is_none() {
            out.preset.game_dir = std::env::var_os("RA2_DIR").map(PathBuf::from);
        }
        ensure!(
            out.preset.game_dir.is_some(),
            "--game-dir, --profile or RA2_DIR is required"
        );
        ensure!(
            out.command == "validate" || out.preset.output.is_some(),
            "--output is required"
        );
        Ok(out)
    }
}

fn output_path(args: &Args, name: &str) -> Result<PathBuf> {
    Ok(args
        .preset
        .output
        .as_ref()
        .context("output directory")?
        .join(Path::new(name).file_name().context("output name")?)
        .with_extension(if args.command == "export" {
            "png"
        } else {
            "map"
        }))
}
// Resolve aliases even when the destination or its parents do not exist yet.
pub(crate) fn path_identity(path: &Path) -> Result<String> {
    let absolute = std::path::absolute(path)?;
    let mut normalized = PathBuf::new();
    for part in absolute.components() {
        match part {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                normalized.pop();
            }
            _ => normalized.push(part.as_os_str()),
        }
    }
    let mut ancestor = normalized.as_path();
    let mut tail = Vec::new();
    while !ancestor.exists() {
        tail.push(ancestor.file_name().context("destination file name")?);
        ancestor = ancestor.parent().context("destination parent")?;
    }
    let mut resolved = std::fs::canonicalize(ancestor)?;
    for part in tail.into_iter().rev() {
        resolved.push(part);
    }
    let key = resolved.to_string_lossy().into_owned();
    Ok(if cfg!(windows) {
        key.to_lowercase()
    } else {
        key
    })
}
fn check_paths(args: &Args) -> Result<()> {
    let mut inputs = Vec::new();
    for name in &args.maps {
        inputs.push(path_identity(Path::new(name))?);
        inputs.push(path_identity(
            &ra2_map_assets::map_resources::MapResources::sidecar(Path::new(name)),
        )?);
        if Path::new(name).components().count() == 1 {
            inputs.push(path_identity(
                &args.preset.game_dir.as_ref().unwrap().join(name),
            )?);
        }
    }
    for path in [&args.preset_file, &args.preset.profile]
        .into_iter()
        .flatten()
    {
        inputs.push(path_identity(path)?);
    }
    let mut writes = std::collections::BTreeSet::new();
    let mut check = |path: &Path| -> Result<()> {
        let id = path_identity(path)?;
        ensure!(
            !inputs.contains(&id),
            "destination cannot overwrite input/profile/preset: {}",
            path.display()
        );
        ensure!(
            writes.insert(id),
            "destinations collide: {}",
            path.display()
        );
        Ok(())
    };
    if args.command != "validate" {
        for name in &args.maps {
            let path = output_path(args, name)?;
            check(&path)?;
            check(&crate::provenance::sidecar(&path))?;
            if args.command == "publish" {
                check(&ra2_map_assets::map_resources::MapResources::sidecar(&path))?;
            }
        }
    }
    if let Some(report) = &args.report {
        check(report)?;
    }
    Ok(())
}

#[derive(Serialize)]
pub(crate) struct Issue {
    pub(crate) severity: &'static str,
    pub(crate) code: String,
    pub(crate) location: String,
    pub(crate) message: String,
}
#[derive(Serialize)]
pub(crate) struct MapReport {
    pub(crate) input: String,
    pub(crate) passed: bool,
    pub(crate) issues: Vec<Issue>,
    pub(crate) dependencies: Option<crate::campaign::Report>,
    pub(crate) output: Option<PathBuf>,
    pub(crate) elapsed_ms: f64,
}
#[derive(Serialize)]
struct BatchReport {
    schema_version: u32,
    command: String,
    editor_version: &'static str,
    profile: Option<Revision>,
    preset: Preset,
    passed: bool,
    error: Option<String>,
    maps: Vec<MapReport>,
}
// Shared by validation and output commands, including --no-dependencies.
fn wasm_issue(bytes: &[u8]) -> Option<Issue> {
    vera20k_core::rules::ini_parser::IniFile::from_bytes(bytes)
        .map_err(anyhow::Error::from)
        .and_then(|ini| crate::wasm_mission::verify_map(&ini))
        .err()
        .map(|error| Issue {
            severity: "error",
            code: "WASM_MODULE".into(),
            location: "VeraWasm".into(),
            message: format!("{error:#}"),
        })
}

pub(crate) fn validate_scene(
    scene: &map::MapScene,
    install: &Install,
    name: &str,
    strict: bool,
    dependencies_enabled: bool,
) -> Result<(Vec<Issue>, Option<crate::campaign::Report>, bool)> {
    let base = scene
        .source
        .edit_base
        .as_ref()
        .map_err(|e| anyhow::anyhow!(e.clone()))?;
    let mut doc = MapDocument::new(base.clone());
    doc.resource_profile = Some(scene.revision.id());
    let mut issues: Vec<_> = mission::diagnostics(&doc, Some(&scene.mission_definitions))
        .into_iter()
        .map(|d| Issue {
            severity: match d.severity {
                Severity::Error => "error",
                Severity::Warning => "warning",
                Severity::Capability => "capability",
            },
            code: "MISSION".into(),
            location: format!("{:?}/{}/{}", d.issue.kind, d.issue.id, d.field),
            message: d.issue.message,
        })
        .collect();
    issues.extend(wasm_issue(scene.source.bytes()));
    for d in &scene.diagnostics {
        issues.push(Issue {
            severity: match d.code {
                "EDITOR_PREVIEW" => "capability",
                "MISSING_TILE"
                | "INVALID_TILE_ID"
                | "NO_RENDERABLE_TERRAIN"
                | "UNSUPPORTED_THEATER" => "error",
                _ => "warning",
            },
            code: d.code.into(),
            location: format!("{:?}", d.cell),
            message: d.message.clone(),
        });
    }
    let file = Path::new(name)
        .file_name()
        .context("map file name")?
        .to_string_lossy();
    let dependencies = if dependencies_enabled {
        Some(crate::campaign::audit_map(
            scene.source.bytes(),
            &file,
            install,
        )?)
    } else {
        None
    };
    let passed = !issues
        .iter()
        .any(|d| d.severity == "error" || (strict && d.severity == "warning"))
        && dependencies
            .as_ref()
            .is_none_or(|r| r.passed && (!strict || r.warnings.is_empty()));
    if !passed {
        issues.push(Issue {
            severity: "error",
            code: "VALIDATION_FAILED".into(),
            location: String::new(),
            message: "Inspect diagnostics and unresolved dependencies; no output was generated."
                .into(),
        });
    }
    Ok((issues, dependencies, passed))
}

fn run_map(args: &Args, install: &mut Install, name: &str) -> Result<MapReport> {
    let started = std::time::Instant::now();
    let scene = map::load_scene(install, name)?;
    let (issues, dependencies, mut passed) = validate_scene(
        &scene,
        install,
        name,
        args.preset.strict,
        args.preset.dependencies,
    )?;
    let mut output = None;
    if passed && args.command != "validate" {
        ensure!(!scene.images.is_empty(), "no renderable terrain");
        let path = output_path(args, name)?;
        ensure!(
            args.overwrite
                || (!path.exists()
                    && !crate::provenance::sidecar(&path).exists()
                    && (args.command != "publish"
                        || !ra2_map_assets::map_resources::MapResources::sidecar(&path).exists())),
            "output already exists: {}",
            path.display()
        );
        ensure!(
            std::fs::canonicalize(name)
                .ok()
                .is_none_or(|input| std::fs::canonicalize(&path).ok().as_ref() != Some(&input)),
            "output cannot overwrite input map"
        );
        let sidecar = crate::provenance::sidecar(&path);
        let provenance = if args.command == "export" {
            let staged =
                crate::provenance::stage(&sidecar, scene.source.bytes(), &scene.revision, None)?;
            crate::publication::scene_png(
                &scene,
                &path,
                args.preset.max_edge,
                ViewOptions::default(),
                args.overwrite,
            )?;
            staged
        } else {
            let bytes = crate::publication::embed_scene_preview(&scene)?;
            let map = crate::editor_io::validate(&bytes)?;
            crate::wasm_mission::verify_map(&map.ini)?;
            let staged = crate::provenance::stage(&sidecar, &bytes, &scene.revision, None)?;
            crate::editor_io::publish_map_with_resources(
                &path,
                &bytes,
                install.map_resources(),
                args.overwrite,
            )?;
            staged
        };
        provenance.publish(args.overwrite)?;
        output = Some(path);
    }
    // Keep the branch explicit for consumers: capability notes alone never fail.
    passed &= !issues.iter().any(|i| i.severity == "error");
    Ok(MapReport {
        input: name.into(),
        passed,
        issues,
        dependencies,
        output,
        elapsed_ms: started.elapsed().as_secs_f64() * 1000.,
    })
}

impl Headless {
    pub fn run(self) -> Result<i32> {
        let args = match self {
            Self::Wasm(cmd) => {
                cmd.run()?;
                return Ok(0);
            }
            Self::ScenarioCheck(opts) => {
                // Scenario bootstrap needs the game's larger stack on Windows.
                return std::thread::Builder::new()
                    .stack_size(vera20k_core::util::GAME_STACK_BYTES)
                    .spawn(move || opts.run())?
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
            }
            Self::Validate(opts) => opts.resolve("validate")?,
            Self::Export(opts) => opts.resolve("export")?,
            Self::Publish(opts) => opts.resolve("publish")?,
        };
        run_batch(args)
    }
}

fn run_batch(args: Args) -> Result<i32> {
    check_paths(&args)?;
    let mut report = BatchReport {
        schema_version: 1,
        command: args.command.clone(),
        editor_version: env!("CARGO_PKG_VERSION"),
        profile: None,
        preset: args.preset.clone(),
        passed: false,
        error: None,
        maps: Vec::new(),
    };
    let result = (|| -> Result<()> {
        if let Some(output) = &args.preset.output {
            std::fs::create_dir_all(output)?;
        }
        let mut names = std::collections::BTreeSet::new();
        for name in &args.maps {
            let stem = Path::new(name)
                .file_stem()
                .context("map name")?
                .to_string_lossy()
                .to_lowercase();
            ensure!(
                args.command == "validate" || names.insert(stem),
                "duplicate output map name"
            );
        }
        let mut install = Install::open(args.preset.game_dir.as_ref().unwrap())?;
        report.profile = Some((*install.revision).clone());
        for name in &args.maps {
            let result = (|| {
                use ra2_map_assets::map_resources::MapResources;
                if let Some(resources) = MapResources::read(Path::new(name))? {
                    let mut scoped = Install::open_with_resources(
                        args.preset.game_dir.as_ref().unwrap(),
                        Some(resources),
                        &|| false,
                    )?;
                    run_map(&args, &mut scoped, name)
                } else {
                    run_map(&args, &mut install, name)
                }
            })();
            report.maps.push(match result {
                Ok(map) => map,
                Err(e) => MapReport {
                    input: name.clone(),
                    passed: false,
                    issues: vec![Issue {
                        severity: "error",
                        code: "LOAD_OR_IO".into(),
                        location: String::new(),
                        message: format!("{e:#}"),
                    }],
                    dependencies: None,
                    output: None,
                    elapsed_ms: 0.,
                },
            });
        }
        report.passed = report.maps.iter().all(|m| m.passed);
        Ok(())
    })();
    if let Err(e) = result {
        report.error = Some(format!("{e:#}"));
    }
    let text = serde_json::to_string_pretty(&report)?;
    if let Some(path) = &args.report {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        crate::file_output::StagedFile::write(path, text.as_bytes())?.publish(true)?;
    }
    println!("{text}");
    Ok(if report.error.is_some() {
        1
    } else if report.passed {
        0
    } else {
        2
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    fn parse(input: &str) -> Result<Args> {
        let cmd =
            Headless::try_parse_from(std::iter::once("editor").chain(input.split_whitespace()))?;
        match cmd {
            Headless::Validate(o) => o.resolve("validate"),
            Headless::Export(o) => o.resolve("export"),
            Headless::Publish(o) => o.resolve("publish"),
            Headless::Wasm(_) | Headless::ScenarioCheck(_) => unreachable!(),
        }
    }

    #[test]
    fn scenario_check_validates_step_budget_and_distinguishes_battle_from_mission() {
        let parse = |args: &[&str]| {
            Headless::try_parse_from(
                ["editor", "scenario-check", "test.map"]
                    .into_iter()
                    .chain(args.iter().copied()),
            )
        };
        let Headless::ScenarioCheck(opts) = parse(&["--battle", "--frames", "7"]).unwrap() else {
            panic!()
        };
        assert!(opts.battle);
        assert_eq!(opts.frames.get(), 7);
        assert!(parse(&["--frames", "0"]).is_err());
        assert!(parse(&["--difficulty", "3"]).is_err());
        assert!(parse(&["--difficulty", "1", "--battle"]).is_err());
        assert!(parse(&["--difficulty", "0", "--mod-dir", "mod"]).is_ok());
    }

    #[test]
    fn preset_is_applied_before_flags_and_separator_stops_option_parsing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("测试 preset.json");
        std::fs::write(&path, r#"{"game_dir":".","max_edge":256,"output":"out"}"#).unwrap();
        let file = path.to_str().unwrap();
        let Headless::Export(options) = Headless::try_parse_from([
            "editor",
            "export",
            "--max-edge",
            "512",
            "--preset",
            file,
            "--no-dependencies",
            "--",
            "--preset",
            "--wait-for-parent-lock",
            "--help",
        ])
        .unwrap() else {
            panic!("expected export")
        };
        let args = options.resolve("export").unwrap();
        assert_eq!(args.preset.max_edge, 512);
        assert_eq!(args.preset.output, Some(dir.path().join("out")));
        assert!(!args.preset.dependencies);
        assert_eq!(args.maps, ["--preset", "--wait-for-parent-lock", "--help"]);
        assert!(
            Headless::try_parse_from([
                "editor", "validate", "--preset", file, "--preset", file, "map"
            ])
            .is_err()
        );
        let args = parse("validate --game-dir . --max-edge 128 --max-edge 256 map").unwrap();
        assert_eq!(args.preset.max_edge, 256);
    }

    #[test]
    fn batch_validation_reports_invalid_rules_and_ui_modules() {
        use crate::wasm_mission::{self, ModuleKind};
        use vera20k_core::util::ini_writer::set_ini_values;

        let base = b"[Basic]\nName=Wasm validation\n";
        assert!(wasm_issue(base).is_none());
        for kind in [ModuleKind::Rules, ModuleKind::Ui] {
            let valid = wasm_mission::embed_kind(kind, base, b"\0asm\x01\0\0\0").unwrap();
            assert!(wasm_issue(&valid).is_none());
            let unsupported = set_ini_values(&valid, "VeraWasm", &[("Api", "2.0")]);
            let issue = wasm_issue(&unsupported).unwrap();
            assert_eq!(issue.severity, "error");
            assert_eq!(issue.code, "WASM_MODULE");
            assert!(issue.message.contains("2.0"));

            let mut corrupt = valid;
            let pack = match kind {
                ModuleKind::Rules => "VeraWasmRulesPack",
                ModuleKind::Ui => "VeraWasmUIPack",
            };
            corrupt = set_ini_values(&corrupt, pack, &[("1", "broken")]);
            assert!(wasm_issue(&corrupt).is_some());
        }
    }

    #[test]
    fn paths_protect_sources_reports_presets_and_output_aliases() {
        let parse_str = |s: &str| parse(s).unwrap();
        for command in [
            "validate --game-dir . --report source.map source.map",
            "publish --game-dir . --overwrite --output . source.map",
            "export --game-dir . --output out --report out/source.png source.map",
            "export --game-dir . --output out --report out/source.png.yr-editor.json source.map",
            "publish --game-dir . --output out a/source.map b/source.map",
        ] {
            assert!(check_paths(&parse_str(command)).is_err(), "{command}");
        }
        assert!(
            check_paths(&parse_str(
                "export --game-dir . --output out --report report.json source.map"
            ))
            .is_ok()
        );
        assert!(
            check_paths(&parse_str(
                "export --game-dir . --output out --report out/source.png.tmp source.map"
            ))
            .is_ok()
        );
    }
    #[test]
    fn parser_rejects_unknown_flags_and_requires_input_and_output() {
        assert!(parse("validate --game-dir . --mistake map.map").is_err());
        assert!(parse("export --game-dir . map.map").is_err());
        assert!(parse("validate --game-dir .").is_err());
        let a = parse("validate --game-dir . --strict -- --map.map").unwrap();
        assert!(a.preset.strict);
        assert_eq!(a.maps, ["--map.map"]);
    }
}
