//! Read-only discovery for a disk map. Never mount the map's parent: doing so
//! would make other scenarios (and saves of this map) part of its resource revision.
use crate::{
    map_resources::{AresMode, INI_ENTRIES, MapResources},
    resource_view::resource_file,
};
use anyhow::{Result, ensure};
use ra2_map_i18n::tr;
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};
use vera20k_core::{assets::asset_manager::MASTER_ARCHIVES, rules::theater::THEATER_DEFS};

const MAX_ENTRIES: usize = 16_384;
const MAX_CANDIDATES: usize = 2_048;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssetKind {
    Loose,
    Mix,
    /// The canonical root key from INI_ENTRIES, e.g. "rules".
    Ini(&'static str),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub path: PathBuf,
    pub kind: AssetKind,
    pub size: u64,
    pub modified: Option<SystemTime>,
    /// Generic media files are available for manual selection only.
    pub strong: bool,
}

impl Candidate {
    /// Metadata only. The importer separately verifies membership in the scan
    /// and checks the bytes when staging a selected source.
    pub fn matches_source(&self) -> bool {
        fs::symlink_metadata(&self.path).is_ok_and(|meta| {
            meta.is_file()
                && !linked(&meta)
                && self.size == meta.len()
                && self.modified == meta.modified().ok()
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkipReason {
    Game,
    Mod,
    Linked,
    AlreadyMounted,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Discovery {
    pub candidates: Vec<Candidate>,
    pub skipped: Option<SkipReason>,
    pub truncated: bool,
    /// Selecting a source would activate an installed ares.mix under Auto.
    pub enables_ares: bool,
}

impl Discovery {
    fn skip(reason: SkipReason) -> Self {
        Self {
            skipped: Some(reason),
            ..Self::default()
        }
    }

    fn incomplete() -> Self {
        Self {
            truncated: true,
            ..Self::default()
        }
    }

    pub fn should_prompt(&self) -> bool {
        self.candidates.iter().any(|item| item.strong)
    }
}

fn linked(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // FILE_ATTRIBUTE_REPARSE_POINT also covers directory junctions.
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.is_symlink()
    }
}

fn reserved_mix(name: &str, stem: &str) -> bool {
    // Keep native installation slots and Ares out of the additional MIX layer.
    // Authors may still select custom MIXes and numbered expansion archives.
    const SYSTEM: &[&str] = &[
        "ares",
        "langmd",
        "language",
        "cache",
        "cachemd",
        "local",
        "localmd",
        "conquer",
        "conqmd",
        "generic",
        "genermd",
        "neutral",
        "ntrlmd",
        "cameo",
        "cameos",
        "cameomd",
        "load",
        "loadmd",
        "multi",
        "multimd",
        "theme",
        "thememd",
        "audio",
        "audiomd",
        "isogen",
        "isogenmd",
        "isotem",
        "temperatmd",
        "urbanmd",
        "urbannmd",
        "desertmd",
        "lunarmd",
        "maps",
        "mapsmd",
        "movies",
        "moviesmd",
        "movmd",
        "sidec",
        "sidenc",
        "sidec01md",
        "sidec02md",
        "sidec03md",
    ];
    MASTER_ARCHIVES.contains(&name)
        || THEATER_DEFS
            .iter()
            .any(|(_, def)| def.mix_archives.contains(&name))
        || SYSTEM.contains(&stem.trim_end_matches(|c: char| c.is_ascii_digit()))
}

fn classify(name: &str) -> Option<(AssetKind, bool)> {
    const GAME_EXTENSIONS: &[&str] = &[
        "shp", "vxl", "hva", "vpl", "pal", "csf", "tem", "sno", "urb", "ubn", "des", "lun", "vqa",
        "aud", "pkt",
    ];
    if name.starts_with('.') || name.contains(['\\', ':']) || name.chars().any(char::is_control) {
        return None;
    }
    let (stem, ext) = name.rsplit_once('.')?;
    match ext {
        "ini" => INI_ENTRIES
            .iter()
            .find(|(_, file)| file.eq_ignore_ascii_case(name))
            .map(|(key, _)| (AssetKind::Ini(key), true)),
        "mix" => (!reserved_mix(name, stem)).then_some((AssetKind::Mix, true)),
        "txt" | "tmp" => None,
        _ if resource_file(Path::new(name)) => {
            Some((AssetKind::Loose, GAME_EXTENSIONS.contains(&ext)))
        }
        _ => None,
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    a == b || (cfg!(windows) && a.as_os_str().eq_ignore_ascii_case(b.as_os_str()))
}

fn installed_ares(game: &Path, cancelled: &dyn Fn() -> bool) -> Result<bool> {
    // On Windows a direct lookup is case-insensitive. Avoid a second catalog
    // scan for every map opened on a large installation.
    if cfg!(windows) {
        return Ok(game.join("ares.mix").is_file());
    }
    for entry in fs::read_dir(game)? {
        ensure!(!cancelled(), tr!(workspace.loading_canceled));
        let entry = entry?;
        if entry.file_name().eq_ignore_ascii_case("ares.mix") && entry.path().is_file() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Inspect only regular files directly beside a map, without opening archives
/// or decoding images. The caller decides when to show or apply the suggestions.
pub fn discover(
    map: &Path,
    game: &Path,
    resources: Option<&MapResources>,
    cancelled: &dyn Fn() -> bool,
) -> Result<Discovery> {
    ensure!(!cancelled(), tr!(workspace.loading_canceled));
    let parent = map
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let map_meta = fs::symlink_metadata(map)?;
    if linked(&map_meta) || linked(&fs::symlink_metadata(parent)?) {
        return Ok(Discovery::skip(SkipReason::Linked));
    }
    ensure!(map_meta.is_file(), tr!(files.map_file_unavailable));
    let parent = parent.canonicalize()?;
    let game = game.canonicalize()?;
    if same_path(&parent, &game) {
        return Ok(Discovery::skip(SkipReason::Game));
    }
    let default = MapResources::default();
    let config = resources.unwrap_or(&default);
    let paths = config.for_map(map)?.paths(&game)?;
    if paths
        .directories()
        .any(|(_, path)| same_path(path, &parent))
    {
        return Ok(Discovery::skip(SkipReason::AlreadyMounted));
    }
    // A mounted copy belongs to the user, who may have edited it since
    // importing. Only suggest new names when reopening the selection dialog.
    let mut imported = HashSet::new();
    let mut name = map.file_name().unwrap().to_owned();
    name.push(".assets");
    let assets = parent.join(name);
    let local = assets.join("local");
    if paths.directories().any(|(_, path)| same_path(path, &local)) {
        if linked(&fs::symlink_metadata(&assets)?) || linked(&fs::symlink_metadata(&local)?) {
            return Ok(Discovery::skip(SkipReason::Linked));
        }
        for (count, entry) in fs::read_dir(&local)?.enumerate() {
            ensure!(!cancelled(), tr!(workspace.loading_canceled));
            if count >= MAX_ENTRIES {
                return Ok(Discovery::incomplete());
            }
            let entry = entry?;
            if let Some(name) = entry.file_name().to_str()
                && entry.file_type()?.is_file()
            {
                imported.insert(name.to_ascii_lowercase());
            }
        }
    }
    let mut selected = BTreeMap::new();
    let mut truncated = false;
    let mut has_mod = false;
    let mut masters = [false; MASTER_ARCHIVES.len()];
    for (count, entry) in fs::read_dir(&parent)?.enumerate() {
        ensure!(!cancelled(), tr!(workspace.loading_canceled));
        if count >= MAX_ENTRIES {
            // An unexamined entry could identify the folder as a mod or game.
            return Ok(Discovery::incomplete());
        }
        let entry = entry?;
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        let name = name.to_ascii_lowercase();
        if let Some(index) = MASTER_ARCHIVES.iter().position(|&file| file == name) {
            if !entry.file_type()?.is_file() {
                continue;
            }
            masters[index] = true;
            if masters.iter().all(|&present| present) {
                return Ok(Discovery::skip(SkipReason::Game));
            }
            continue;
        }
        if name == "mod.ini" {
            has_mod |= entry.file_type()?.is_file();
            continue;
        }
        if has_mod || map.file_name() == Some(&file_name) {
            continue;
        }
        let Some((kind, strong)) = classify(&name) else {
            continue;
        };
        let path = entry.path();
        let already_imported = match kind {
            AssetKind::Mix => paths.mixes.iter().any(|p| same_path(p, &path)),
            AssetKind::Loose | AssetKind::Ini(_) => imported.contains(&name),
        };
        if already_imported {
            continue;
        }
        let meta = entry.metadata()?;
        if !meta.is_file() || linked(&meta) {
            continue;
        }
        // Strong signals first, then by name. Keep a deterministic bounded set
        // even on filesystems that return an arbitrary enumeration order.
        let candidate = Candidate {
            path,
            kind,
            size: meta.len(),
            modified: meta.modified().ok(),
            strong,
        };
        ensure!(
            selected
                .insert((!strong, name.clone()), candidate)
                .is_none(),
            tr!(assets.asset_filenames_differ_case_name, name = name)
        );
        if selected.len() > MAX_CANDIDATES {
            selected.pop_last();
            truncated = true;
        }
    }
    if has_mod {
        return Ok(Discovery::skip(SkipReason::Mod));
    }
    let candidates: Vec<_> = selected.into_values().collect();
    let enables_ares = !candidates.is_empty()
        && config.ares == AresMode::Auto
        && paths.high.is_empty()
        && paths.extra.is_empty()
        && paths.mixes.is_empty()
        && installed_ares(&game, cancelled)?;
    Ok(Discovery {
        candidates,
        truncated,
        enables_ares,
        skipped: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map_resources::ResourcePath;

    fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let map = root.path().join("maps/任务.yrm");
        let game = root.path().join("game");
        fs::create_dir(map.parent().unwrap()).unwrap();
        fs::create_dir(&game).unwrap();
        fs::write(&map, b"[Map]").unwrap();
        (root, map, game)
    }

    #[test]
    fn finds_only_immediate_candidates_and_classifies_without_reading_contents() {
        let (_root, map, game) = fixture();
        let dir = map.parent().unwrap();
        fs::create_dir(dir.join("assets")).unwrap();
        for name in [
            "assets/other.shp",
            "sibling.mpr",
            "other.yrm",
            "preview.map",
            "RA2.MIX",
            "expandmd81.mix",
            "langmd.mix",
            "isotemp.mix",
            "ares.mix",
            "moviesmd03.mix",
            "localmd.mix",
            "spawn.ini",
            "other.ini",
            "notes.txt",
            "plugin.dll",
            "image.png",
            "foo.tmp",
            ".hidden.shp",
            "RuLeSmD.InI",
            "TANK.VXL",
            "tank.hva",
            "x.shp",
        ] {
            fs::write(dir.join(name), b"test").unwrap();
        }
        let found = discover(&map, &game, None, &|| false).unwrap();
        assert!(found.should_prompt());
        let files: Vec<_> = found
            .candidates
            .iter()
            .map(|c| {
                assert_eq!(c.size, 4);
                assert!(c.matches_source());
                (
                    c.path.file_name().unwrap().to_str().unwrap(),
                    c.kind,
                    c.strong,
                )
            })
            .collect();
        assert_eq!(
            files,
            [
                ("expandmd81.mix", AssetKind::Mix, true),
                ("RuLeSmD.InI", AssetKind::Ini("rules"), true),
                ("tank.hva", AssetKind::Loose, true),
                ("TANK.VXL", AssetKind::Loose, true),
                ("x.shp", AssetKind::Loose, true),
                ("image.png", AssetKind::Loose, false),
            ]
        );
        fs::write(dir.join("x.shp"), b"changed").unwrap();
        assert!(!found.candidates[4].matches_source());
        assert!(!MapResources::sidecar(&map).exists());
    }

    #[test]
    fn skips_game_mod_and_already_mounted_folders() {
        let (_root, map, game) = fixture();
        let dir = map.parent().unwrap();
        fs::write(dir.join("house.shp"), b"asset").unwrap();
        assert_eq!(
            discover(&map, dir, None, &|| false).unwrap().skipped,
            Some(SkipReason::Game)
        );
        let config = MapResources {
            directories: vec![ResourcePath::map(".")],
            ..Default::default()
        };
        assert_eq!(
            discover(&map, &game, Some(&config), &|| false)
                .unwrap()
                .skipped,
            Some(SkipReason::AlreadyMounted)
        );
        fs::write(dir.join("MoD.InI"), b"[Mod]").unwrap();
        assert_eq!(
            discover(&map, &game, None, &|| false).unwrap().skipped,
            Some(SkipReason::Mod)
        );
        fs::write(dir.join("RA2md.mix"), b"").unwrap();
        fs::write(dir.join("ra2.MIX"), b"").unwrap();
        let found = discover(&map, &game, None, &|| false).unwrap();
        assert_eq!(found.skipped, Some(SkipReason::Game));
        assert!(!found.should_prompt());
        assert!(found.candidates.is_empty());
    }

    #[test]
    fn media_does_not_prompt_and_existing_mix_is_not_suggested_twice() {
        let (_root, map, game) = fixture();
        let dir = map.parent().unwrap();
        fs::write(dir.join("picture.png"), b"").unwrap();
        fs::write(dir.join("music.ogg"), b"").unwrap();
        fs::write(game.join("ARES.MIX"), b"").unwrap();
        let found = discover(&map, &game, None, &|| false).unwrap();
        assert_eq!(found.candidates.len(), 2);
        assert!(!found.should_prompt());
        assert!(found.enables_ares);
        let mut settings = MapResources {
            ares: AresMode::Off,
            ..Default::default()
        };
        assert!(
            !discover(&map, &game, Some(&settings), &|| false)
                .unwrap()
                .enables_ares
        );
        fs::write(dir.join("custom.mix"), b"").unwrap();
        settings.ares = AresMode::Auto;
        settings.archives.push(ResourcePath::map("custom.mix"));
        let found = discover(&map, &game, Some(&settings), &|| false).unwrap();
        assert_eq!(found.candidates.len(), 2);
        assert!(!found.should_prompt());
        assert!(!found.enables_ares);
    }

    #[test]
    fn skips_edited_loose_and_ini_copies_only_when_local_is_mounted() {
        let (_root, map, game) = fixture();
        let dir = map.parent().unwrap();
        let local = dir.join("任务.yrm.assets/local");
        fs::create_dir_all(&local).unwrap();
        for name in ["TANK.VXL", "RulesMD.ini"] {
            fs::write(dir.join(name), b"source").unwrap();
            fs::write(local.join(name.to_ascii_lowercase()), b"edited").unwrap();
        }
        fs::write(dir.join("new.shp"), b"new").unwrap();
        let found = discover(&map, &game, None, &|| false).unwrap();
        assert_eq!(found.candidates.len(), 3);
        let config = MapResources {
            directories: vec![ResourcePath::map("任务.yrm.assets/local")],
            ..Default::default()
        };
        let found = discover(&map, &game, Some(&config), &|| false).unwrap();
        assert_eq!(found.candidates.len(), 1);
        assert_eq!(
            found.candidates[0].path,
            dir.canonicalize().unwrap().join("new.shp")
        );
    }

    #[test]
    fn scan_honors_cancellation_while_enumerating() {
        let (_root, map, game) = fixture();
        let count = std::cell::Cell::new(0);
        for i in 0..6 {
            fs::write(map.with_file_name(format!("unit{i}.shp")), b"").unwrap();
        }
        assert!(
            discover(&map, &game, None, &|| {
                count.set(count.get() + 1);
                count.get() >= 3
            })
            .is_err()
        );
        assert_eq!(count.get(), 3);
    }

    #[cfg(unix)]
    #[test]
    fn skips_symlinks_and_case_aliases_are_rejected() {
        use std::os::unix::fs::symlink;
        let (root, map, game) = fixture();
        let dir = map.parent().unwrap();
        symlink(&map, dir.join("other.shp")).unwrap();
        assert!(
            discover(&map, &game, None, &|| false)
                .unwrap()
                .candidates
                .is_empty()
        );
        symlink(dir, root.path().join("linked")).unwrap();
        let other = root.path().join("linked/任务.yrm");
        assert_eq!(
            discover(&other, &game, None, &|| false).unwrap().skipped,
            Some(SkipReason::Linked)
        );
        fs::write(dir.join("tank.vxl"), b"").unwrap();
        if !dir.join("TANK.VXL").exists() {
            fs::write(dir.join("TANK.VXL"), b"").unwrap();
            assert!(discover(&map, &game, None, &|| false).is_err());
        }
    }

    #[cfg(windows)]
    #[test]
    fn does_not_follow_a_junction_to_the_map_folder() {
        use std::os::windows::process::CommandExt;
        let (root, map, game) = fixture();
        fs::write(map.with_file_name("tank.shp"), b"asset").unwrap();
        let link = root.path().join("linked");
        let result = std::process::Command::new("cmd.exe")
            .args(["/c", "mklink", "/J"])
            .arg(&link)
            .arg(map.parent().unwrap())
            .creation_flags(0x08000000)
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        let linked = link.join(map.file_name().unwrap());
        let scan = discover(&linked, &game, None, &|| false).unwrap();
        assert_eq!(scan.skipped, Some(SkipReason::Linked));
        assert!(scan.candidates.is_empty());
        fs::remove_dir(link).unwrap();
        assert!(map.is_file());
    }
}
