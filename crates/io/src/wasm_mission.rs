//! Editor transactions and CLI for embedded simulation and client Wasm modules.
use crate::editor_io::{Stamp, replace_map_with_resources};
use anyhow::{Context, Result, anyhow, ensure};
use ra2_map_assets::map_resources::MapResources;
use ra2_map_document::document::{MapDocument, PreparedReplacement, Snapshot};
use std::{
    ffi::OsString,
    fs,
    io::{Read, Write},
    path::Path,
};
use vera20k_core::{
    map::ext_module_pack as pack,
    rules::ini_parser::IniFile,
    util::{ini_writer, version},
};
use vera20k_wasm_ext::{ClientModule, Limits, SimModule};

// One shared version record survives until the last embedded module is removed.
const VERSION_ADDED: &str = "EditorWasmMinVersion";
const VERSION_LEGACY: &str = "EditorRulesMinVersion";
const VERSION_PREVIOUS: &str = "EditorPreviousMinVersion";
const MIN_VERSION: &str = "VeraMinVersion";

/// 引擎支持的地图扩展类型；逻辑与本机界面分别使用独立 ABI。
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModuleKind {
    #[default]
    Rules,
    Ui,
}

impl ModuleKind {
    pub fn file_name(self) -> &'static str {
        match self {
            Self::Rules => "rules.wasm",
            Self::Ui => "ui.wasm",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rules => "rules",
            Self::Ui => "ui",
        }
    }

    fn section(self) -> &'static str {
        match self {
            Self::Rules => pack::RULES_PACK,
            Self::Ui => pack::UI_PACK,
        }
    }

    fn size_key(self) -> &'static str {
        match self {
            Self::Rules => pack::RULES_SIZE,
            Self::Ui => pack::UI_SIZE,
        }
    }

    fn other(self) -> Self {
        match self {
            Self::Rules => Self::Ui,
            Self::Ui => Self::Rules,
        }
    }

    fn extract(self, ini: &IniFile) -> Result<Option<Vec<u8>>> {
        match self {
            Self::Rules => pack::rules_module(ini),
            Self::Ui => pack::ui_module(ini),
        }
        .map_err(anyhow::Error::msg)
    }
}

pub const HELP: &str = "Wasm extensions:\n  wasm-build <extension-project>\n  wasm-check [--kind rules|ui] <module.wasm | map>\n  wasm-embed [--kind rules|ui] <map> <module.wasm> <out-map>\n  wasm-extract [--kind rules|ui] <map> <out.wasm>\n  wasm-remove [--kind rules|ui] <map> <out-map>\n\nModule kind defaults to rules; wasm-build uses the project configuration.";

pub fn read_module(path: &Path) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take((pack::MAX_MODULE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= pack::MAX_MODULE_BYTES,
        "Wasm module exceeds 8 MiB"
    );
    Ok(bytes)
}

pub fn verify(module: &[u8]) -> Result<()> {
    verify_kind(ModuleKind::Rules, module)
}

/// 按模块类型使用引擎实际沙箱校验 ABI、内存与地图模块限制。
pub fn verify_kind(kind: ModuleKind, module: &[u8]) -> Result<()> {
    ensure!(
        module.len() <= pack::MAX_MODULE_BYTES,
        "{} exceeds 8 MiB",
        kind.file_name()
    );
    match kind {
        ModuleKind::Rules => SimModule::load(module, Limits::MAP).map(|_| ()),
        ModuleKind::Ui => ClientModule::load(
            module,
            Limits::MAP,
            vera20k_wasm_ext::client::CLIENT_MAP_FRAME_BUDGET,
        )
        .map(|_| ()),
    }
    .map_err(|error| anyhow!("invalid {}: {error}", kind.file_name()))
}

pub fn extract(bytes: &[u8]) -> Result<Option<Vec<u8>>> {
    extract_kind(ModuleKind::Rules, bytes)
}

pub fn extract_kind(kind: ModuleKind, bytes: &[u8]) -> Result<Option<Vec<u8>>> {
    kind.extract(&IniFile::from_bytes(bytes)?)
}

pub fn embed(bytes: &[u8], module: &[u8]) -> Result<Vec<u8>> {
    embed_kind(ModuleKind::Rules, bytes, module)
}

pub fn embed_kind(kind: ModuleKind, bytes: &[u8], module: &[u8]) -> Result<Vec<u8>> {
    verify_kind(kind, module)?;
    let ini = IniFile::from_bytes(bytes)?;
    // Api is shared: never rewrite an unsupported API underneath another module.
    if ini.section(kind.other().section()).is_some() {
        let api = ini
            .section_or_empty(pack::SECTION)
            .read_string("Api", "", 32);
        pack::check_api(&api)
            .map_err(anyhow::Error::msg)
            .with_context(|| format!("embedded {} API", kind.other().file_name()))?;
    }
    let current = ini
        .section_or_empty("Basic")
        .read_string(MIN_VERSION, "", 32);
    let raise_minimum = current.is_empty()
        || (current != version::GAME_VERSION
            && version::version_serves(version::GAME_VERSION, &current));
    if !raise_minimum && kind.extract(&ini).ok().flatten().as_deref() == Some(module) {
        return Ok(bytes.to_vec());
    }
    let api = format!("{}.{}", pack::API.0, pack::API.1);
    let size = module.len().to_string();
    let packed = pack::pack_lines(module);
    let values: Vec<_> = packed
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let bytes = ini_writer::replace_ini_section(bytes, kind.section(), &values);
    let mut bytes = ini_writer::set_ini_values(
        &bytes,
        pack::SECTION,
        &[("Api", &api), (kind.size_key(), &size)],
    );
    if raise_minimum {
        let meta = ini.section_or_empty(pack::SECTION);
        let mut added = meta.read_string(VERSION_ADDED, "", 32);
        if added.is_empty() {
            added = meta.read_string(VERSION_LEGACY, "", 32);
        }
        let saved_previous = meta.read_string(VERSION_PREVIOUS, "", 32);
        // An engine upgrade may raise our own old minimum again. Preserve the
        // original baseline, but honor a minimum the user changed since then.
        let previous = if !current.is_empty() && added == current && !saved_previous.is_empty() {
            saved_previous.as_str()
        } else if current.is_empty() {
            "none"
        } else {
            &current
        };
        bytes = ini_writer::remove_ini_keys(&bytes, pack::SECTION, &[VERSION_LEGACY]);
        bytes = ini_writer::set_ini_values(
            &bytes,
            pack::SECTION,
            &[
                (VERSION_ADDED, version::GAME_VERSION),
                (VERSION_PREVIOUS, previous),
            ],
        );
        bytes =
            ini_writer::set_ini_values(&bytes, "Basic", &[(MIN_VERSION, version::GAME_VERSION)]);
    }
    ensure!(
        extract_kind(kind, &bytes)?.as_deref() == Some(module),
        "embedded {} failed readback",
        kind.file_name()
    );
    Ok(bytes)
}

pub fn remove(bytes: &[u8]) -> Result<Vec<u8>> {
    remove_kind(ModuleKind::Rules, bytes)
}

pub fn remove_kind(kind: ModuleKind, bytes: &[u8]) -> Result<Vec<u8>> {
    let ini = IniFile::from_bytes(bytes)?;
    let meta = ini.section_or_empty(pack::SECTION);
    let mut added = meta.read_string(VERSION_ADDED, "", 32);
    if added.is_empty() {
        added = meta.read_string(VERSION_LEGACY, "", 32);
    }
    let previous = meta.read_string(VERSION_PREVIOUS, "", 32);
    let current = ini
        .section_or_empty("Basic")
        .read_string(MIN_VERSION, "", 32);
    let other_present = ini.section(kind.other().section()).is_some();
    let mut bytes =
        ini_writer::remove_ini_sections(bytes, |name| name.eq_ignore_ascii_case(kind.section()));
    let mut keys = vec![kind.size_key()];
    if !other_present {
        keys.extend(["Api", VERSION_ADDED, VERSION_LEGACY, VERSION_PREVIOUS]);
    }
    bytes = ini_writer::remove_ini_keys(&bytes, pack::SECTION, &keys);
    if !other_present && !added.is_empty() && added == current {
        bytes = ini_writer::remove_ini_keys(&bytes, "Basic", &[MIN_VERSION]);
        if !previous.is_empty() && previous != "none" {
            bytes = ini_writer::set_ini_values(&bytes, "Basic", &[(MIN_VERSION, &previous)]);
        }
    }
    Ok(bytes)
}

pub(crate) fn verify_map(ini: &IniFile) -> Result<()> {
    for kind in [ModuleKind::Rules, ModuleKind::Ui] {
        if let Some(module) = kind.extract(ini)? {
            verify_kind(kind, &module)?;
        }
    }
    Ok(())
}

pub fn prepare(
    snapshot: Snapshot,
    revision: u64,
    module: Option<&[u8]>,
) -> Result<PreparedReplacement> {
    prepare_kind(ModuleKind::Rules, snapshot, revision, module)
}

pub fn prepare_kind(
    kind: ModuleKind,
    snapshot: Snapshot,
    revision: u64,
    module: Option<&[u8]>,
) -> Result<PreparedReplacement> {
    prepare_modules(snapshot, revision, &[(kind, module)])
}

/// 将多个模块准备成同一地图事务；任一校验失败均不修改地图。
pub fn prepare_modules(
    snapshot: Snapshot,
    revision: u64,
    modules: &[(ModuleKind, Option<&[u8]>)],
) -> Result<PreparedReplacement> {
    ensure!(!modules.is_empty(), "No extension modules to update");
    let mut bytes = snapshot.bytes()?;
    for (index, (kind, module)) in modules.iter().enumerate() {
        ensure!(
            !modules[..index]
                .iter()
                .any(|(previous, _)| previous == kind),
            "Duplicate extension module kind"
        );
        bytes = match module {
            Some(module) => embed_kind(*kind, &bytes, module)?,
            None => remove_kind(*kind, &bytes)?,
        };
    }
    PreparedReplacement::prepare(snapshot, revision, bytes)
}

pub fn apply(doc: &mut MapDocument, module: Option<&[u8]>) -> Result<bool> {
    apply_kind(ModuleKind::Rules, doc, module)
}

pub fn apply_kind(kind: ModuleKind, doc: &mut MapDocument, module: Option<&[u8]>) -> Result<bool> {
    let prepared = prepare_kind(kind, doc.snapshot(), doc.edit_revision(), module)?;
    doc.replace_prepared(prepared, "Wasm extension")
}

fn write_map(input: &Path, output: &Path, bytes: &[u8], expected: Option<Stamp>) -> Result<()> {
    let resources = MapResources::read(input)?;
    replace_map_with_resources(output, bytes, expected, resources.as_ref(), true)?;
    Ok(())
}

fn cli_arguments(args: &[OsString]) -> Result<(Option<ModuleKind>, Vec<OsString>)> {
    let mut kind = None;
    let mut positional = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--" {
            positional.extend(args.cloned());
            break;
        }
        let value = if arg == "--kind" {
            Some(
                args.next()
                    .and_then(|value| value.to_str())
                    .context("--kind requires rules or ui")?,
            )
        } else {
            arg.to_str().and_then(|arg| arg.strip_prefix("--kind="))
        };
        if let Some(value) = value {
            ensure!(kind.is_none(), "--kind must be specified only once");
            kind = Some(match value {
                "rules" => ModuleKind::Rules,
                "ui" => ModuleKind::Ui,
                _ => anyhow::bail!("--kind requires rules or ui"),
            });
        } else {
            ensure!(
                !arg.to_str().is_some_and(|arg| arg.starts_with("--")),
                "unknown option: {}",
                arg.to_string_lossy()
            );
            positional.push(arg.clone());
        }
    }
    Ok((kind, positional))
}

pub(crate) fn run_cli(args: &[OsString]) -> Result<Option<i32>> {
    let Some(command) = args.first().and_then(|arg| arg.to_str()) else {
        return Ok(None);
    };
    if !matches!(
        command,
        "wasm-build" | "wasm-check" | "wasm-embed" | "wasm-extract" | "wasm-remove"
    ) {
        return Ok(None);
    }
    if args
        .iter()
        .skip(1)
        .take_while(|arg| *arg != "--")
        .any(|arg| arg == "--help" || arg == "-h")
    {
        println!("{HELP}");
        return Ok(Some(0));
    }
    let (explicit_kind, args) = cli_arguments(&args[1..])?;
    let kind = explicit_kind.unwrap_or_default();
    match (command, args.as_slice()) {
        ("wasm-build", [project]) => {
            ensure!(
                explicit_kind.is_none(),
                "wasm-build uses the project configuration; do not pass --kind"
            );
            for built in crate::mission_project::build_modules(Path::new(project))? {
                println!("{}", built.path.display());
            }
        }
        ("wasm-check", [input]) => {
            let bytes = crate::campaign::read_bounded(Path::new(input))?;
            let module = if bytes.starts_with(b"\0asm") {
                bytes
            } else {
                extract_kind(kind, &bytes)?
                    .with_context(|| format!("map has no {}", kind.file_name()))?
            };
            verify_kind(kind, &module)?;
            println!(
                "{}",
                serde_json::json!({"ok": true, "bytes": module.len(), "kind": kind.as_str()})
            );
        }
        ("wasm-embed", [map, module, out]) => {
            let map = Path::new(map);
            let out = Path::new(out);
            // Capture before reading: an external save must never be overwritten.
            let expected = Stamp::file(out)?;
            let input = crate::campaign::read_bounded(map)?;
            let bytes = embed_kind(kind, &input, &read_module(Path::new(module))?)?;
            write_map(map, out, &bytes, expected)?;
        }
        ("wasm-extract", [map, out]) => {
            let input = crate::campaign::read_bounded(Path::new(map))?;
            let module = extract_kind(kind, &input)?
                .with_context(|| format!("map has no {}", kind.file_name()))?;
            fs::File::create_new(out)?.write_all(&module)?;
        }
        ("wasm-remove", [map, out]) => {
            let map = Path::new(map);
            let out = Path::new(out);
            let expected = Stamp::file(out)?;
            let input = crate::campaign::read_bounded(map)?;
            write_map(map, out, &remove_kind(kind, &input)?, expected)?;
        }
        _ => anyhow::bail!("{HELP}"),
    }
    Ok(Some(0))
}

#[cfg(test)]
mod tests;
