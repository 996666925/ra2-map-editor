//! Portable mission projects, dependency resolution and atomic directory export.
use anyhow::{Context, Result, ensure};
use ra2_map_assets::assets::Install;
use ra2_map_document::{
    campaign::{Project, destination, filename},
    document::{Baseline, MapDocument},
    mission::{self, Kind},
    raw_ini::RawIni,
};
use ra2_map_i18n::tr;
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};
use vera20k_core::{
    assets::csf_file::CsfFile,
    rules::{
        ini_parser::IniFile,
        sound_ini::{EvaRegistry, SoundRegistry},
    },
};
#[cfg(test)]
mod tests;

#[derive(Clone, Debug, Serialize)]
pub struct Dependency {
    pub owner: String,
    pub kind: String,
    pub name: String,
    pub source: String,
    pub resolved: bool,
}
#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub passed: bool,
    pub entry: String,
    pub shell_campaign: String,
    pub dependencies: Vec<Dependency>,
    pub warnings: Vec<Warning>,
    pub files: Vec<String>,
}

/// VERA lets an Ogg Opus file override either a sound sample or a WAV music
/// track. Keep the override first so the audit reports the same source the
/// engine will play, while retaining the legacy loose-file and audio-bag
/// fallbacks.
fn audio_candidates(file: &str, audio_bag_sample: bool) -> Vec<String> {
    let mut candidates = vec![vera20k_core::assets::opus_file::override_name(file)];
    if audio_bag_sample {
        candidates.extend([
            file.to_owned(),
            format!("{file}.wav"),
            format!("{file}.aud"),
        ]);
    } else {
        candidates.push(file.to_owned());
    }
    candidates.dedup_by(|left, right| left.eq_ignore_ascii_case(right));
    candidates
}

#[cfg(test)]
fn first_audio_file(
    file: &str,
    audio_bag_sample: bool,
    mut exists: impl FnMut(&str) -> bool,
) -> Option<String> {
    audio_candidates(file, audio_bag_sample)
        .into_iter()
        .find(|candidate| exists(candidate))
}

fn valid_audio_dependency(file: &str, bytes: &[u8]) -> bool {
    if file.to_ascii_lowercase().ends_with(".wav") {
        vera20k_core::assets::wav_file::WavFile::parse(bytes).is_some()
    } else if file.to_ascii_lowercase().ends_with(".opus") {
        vera20k_core::assets::opus_file::duration_seconds(bytes).is_some()
    } else {
        true
    }
}

fn first_valid_audio_file(
    file: &str,
    audio_bag_sample: bool,
    mut valid: impl FnMut(&str) -> bool,
) -> Option<String> {
    audio_candidates(file, audio_bag_sample)
        .into_iter()
        .find(|candidate| valid(candidate))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Warning {
    OneTimeOnly {
        file: String,
    },
    NumericParameter {
        file: String,
        id: String,
        action: String,
    },
    UnknownAction {
        file: String,
        id: String,
        action: String,
    },
    InvalidActions {
        file: String,
        id: String,
        reason: String,
    },
    InvalidScript {
        file: String,
        id: String,
        key: String,
    },
    MoviePresence,
}

impl Warning {
    pub fn message(&self) -> String {
        match self {
            Self::OneTimeOnly { file } => {
                tr!(campaign.file_one_time_returns_main_menu, file = file)
            }
            Self::NumericParameter { file, id, action } => tr!(
                campaign.file_actions_id_action_action_uses,
                file = file,
                id = id,
                action = action
            ),
            Self::UnknownAction { file, id, action } => tr!(
                campaign.file_actions_id_unnamed_action_action,
                file = file,
                id = id,
                action = action
            ),
            Self::InvalidActions { file, id, reason } => {
                format!("{file}/Actions/{id}: {}", ra2_map_i18n::text(reason))
            }
            Self::InvalidScript { file, id, key } => tr!(
                campaign.file_id_key_cannot_parse_script,
                file = file,
                id = id,
                key = key
            ),
            Self::MoviePresence => tr!(campaign.movie_dependency_checks_verify_catalog).into(),
        }
    }
}

// Keep the dependency report on disk independent of the editor's current language.
impl Serialize for Warning {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let _language = ra2_map_i18n::enter(ra2_map_i18n::Language::Chinese);
        serializer.serialize_str(&self.message())
    }
}

/// Match `movie_media::movie_installed`: native builds admit a same-stem
/// WebM, wasm only BIK. Use catalog presence, never `open_movie` or a payload
/// read: static dependency checks cannot establish whether a movie decodes.
/// Keep every installed candidate so a clean install retains the BIK fallback
/// used by `open_movie` when a replacement fails to parse/decode its first frame.
fn movie_dependency_files(file: &str, mut contains: impl FnMut(&str) -> bool) -> Vec<String> {
    let mut files = Vec::new();
    #[cfg(not(target_arch = "wasm32"))]
    {
        let replacement = vera20k_core::assets::webm_file::replacement_name(file);
        if contains(&replacement) {
            files.push(replacement);
        }
    }
    if contains(file) || files.is_empty() {
        // With neither candidate installed, retain the requested BIK as the
        // missing dependency. An absent fallback alone must not reject WebM.
        files.push(file.to_owned());
    }
    files
}

fn audio_dependency_resolved(
    audio_bag_sample: bool,
    has_audio_index: bool,
    has_loose_file: bool,
    indexed: bool,
) -> bool {
    if audio_bag_sample && has_audio_index {
        indexed
    } else {
        has_loose_file || indexed
    }
}
pub fn read_project(path: &Path) -> Result<Project> {
    ensure!(
        fs::metadata(path)?.len() < 4 * 1024 * 1024,
        tr!(campaign.project_file_too_large)
    );
    let project: Project = serde_json::from_slice(&fs::read(path)?)?;
    project.validate()?;
    Ok(project)
}
pub fn save_project(path: &Path, project: &Project) -> Result<()> {
    save_project_checked(path, project, crate::editor_io::Stamp::file(path)?)
}
/// Publish the captured project only if the observed destination still matches.
/// A new target uses hard-link publication so a competing writer cannot be replaced.
pub fn save_project_checked(
    path: &Path,
    project: &Project,
    expected: Option<crate::editor_io::Stamp>,
) -> Result<()> {
    project.validate()?;
    let bytes = serde_json::to_vec_pretty(project)?;
    ensure!(
        bytes.len() < 4 * 1024 * 1024,
        tr!(campaign.project_file_too_large)
    );
    ensure!(
        crate::editor_io::Stamp::file(path)? == expected,
        tr!(campaign.target_project_file_changed_reload_before)
    );
    let temp = path.with_extension(format!(
        "{}-{}.tmp",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    let result = (|| -> Result<()> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        use std::io::Write;
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
        ensure!(
            crate::editor_io::Stamp::file(path)? == expected,
            tr!(campaign.target_project_file_changed_reload_before)
        );
        if expected.is_none() {
            fs::hard_link(&temp, path)?;
        } else {
            fs::rename(&temp, path)?;
        }
        Ok(())
    })();
    let _ = fs::remove_file(&temp);
    result
}

pub fn patch_ini(bytes: &[u8], values: &[(String, String, String)]) -> Result<Vec<u8>> {
    let raw = RawIni::parse(bytes.to_vec().into())?;
    let mut changes = BTreeMap::new();
    let mut append: BTreeMap<String, Vec<(String, Vec<u8>)>> = BTreeMap::new();
    for (s, k, value) in values {
        ensure!(
            !value.contains(['\r', '\n', ';']),
            tr!(campaign.ini_value_contains_control_characters)
        );
        let rows: Vec<_> = raw
            .entries(s)
            .filter(|(_, l)| l.key.as_deref() == Some(k))
            .collect();
        ensure!(
            rows.len() <= 1,
            tr!(campaign.duplicate_metadata_field_k, s = s, k = k)
        );
        if let Some((line, _)) = rows.first() {
            changes.insert(*line, Some(value.as_bytes().to_vec()));
        } else {
            append
                .entry(s.clone())
                .or_default()
                .push((k.clone(), value.as_bytes().to_vec()));
        }
    }
    Ok(raw.patch(&changes, &BTreeMap::new(), &append, false))
}
/// Preserve every base CSF record including WRTS extra data; append overrides.
pub fn merge_csf(base: &[u8], strings: &BTreeMap<String, String>) -> Result<Vec<u8>> {
    let empty: Vec<u8> = [0x43534620u32, 3, 0, 0, 0, 9]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    if base != empty {
        CsfFile::from_bytes(base)?;
    }
    let mut cursor = 24usize;
    fn word(bytes: &[u8], at: &mut usize) -> Result<u32> {
        let v = u32::from_le_bytes(
            bytes
                .get(*at..*at + 4)
                .context(tr!(campaign.csf_file_truncated))?
                .try_into()?,
        );
        *at += 4;
        Ok(v)
    }
    while cursor < base.len() {
        if base[cursor..].iter().all(|b| *b == 0) {
            break;
        }
        ensure!(
            word(base, &mut cursor)? == 0x4c424c20,
            tr!(campaign.invalid_csf_record_marker)
        );
        let pairs = word(base, &mut cursor)?;
        let len = word(base, &mut cursor)? as usize;
        cursor = cursor
            .checked_add(len)
            .filter(|n| *n <= base.len())
            .context(tr!(campaign.truncated_csf_label))?;
        for _ in 0..pairs {
            let magic = word(base, &mut cursor)?;
            ensure!(
                matches!(magic, 0x53545220 | 0x53545257),
                tr!(campaign.invalid_csf_string_marker)
            );
            let len = word(base, &mut cursor)? as usize;
            cursor = cursor
                .checked_add(
                    len.checked_mul(2)
                        .context(tr!(campaign.csf_length_overflow))?,
                )
                .filter(|n| *n <= base.len())
                .context(tr!(campaign.truncated_csf_text))?;
            if magic == 0x53545257 {
                let len = word(base, &mut cursor)? as usize;
                cursor = cursor
                    .checked_add(len)
                    .filter(|n| *n <= base.len())
                    .context(tr!(campaign.truncated_csf_extension))?;
            }
        }
    }
    let mut out = base[..cursor].to_vec();
    for (key, text) in strings {
        ensure!(
            !key.is_empty()
                && key.len() <= 31
                && key.is_ascii()
                && !key.contains('\0')
                && !text.contains('\0'),
            tr!(campaign.invalid_csf_label_text)
        );
        let units: Vec<_> = text.encode_utf16().collect();
        for n in [0x4c424c20, 1, key.len() as u32] {
            out.extend(n.to_le_bytes());
        }
        out.extend(key.as_bytes());
        for n in [0x53545220, units.len() as u32] {
            out.extend(n.to_le_bytes());
        }
        for u in units {
            out.extend((!u).to_le_bytes());
        }
    }
    for at in [8, 12] {
        let n = u32::from_le_bytes(base[at..at + 4].try_into()?)
            .checked_add(strings.len().try_into()?)
            .context(tr!(campaign.csf_count_overflow))?;
        out[at..at + 4].copy_from_slice(&n.to_le_bytes());
    }
    let parsed = CsfFile::from_bytes(&out)?;
    for (key, text) in strings {
        ensure!(
            parsed.get(key) == Some(text.as_str()),
            tr!(campaign.csf_readback_failed)
        );
    }
    Ok(out)
}

pub struct Prepared {
    pub payload: BTreeMap<String, Vec<u8>>,
    pub report: Report,
}
pub(crate) fn read_bounded(path: &Path) -> Result<Vec<u8>> {
    ensure!(
        fs::metadata(path)?.len() <= 256 * 1024 * 1024,
        tr!(campaign.asset_exceeds_256_mib_path, path = path.display())
    );
    Ok(fs::read(path)?)
}
pub fn prepare(
    project: &Project,
    root: &Path,
    directory: &Path,
    current: Option<(&str, &[u8])>,
) -> Result<Prepared> {
    let overrides = current
        .into_iter()
        .map(|(name, bytes)| (name.to_ascii_lowercase(), bytes.to_vec()))
        .collect();
    prepare_with_maps(project, root, directory, &overrides)
}

pub(crate) fn prepare_with_maps(
    project: &Project,
    root: &Path,
    directory: &Path,
    overrides: &BTreeMap<String, Vec<u8>>,
) -> Result<Prepared> {
    project.validate()?;
    // A new campaign starts at MAPSEL stage zero, regardless of UI list order.
    let mut ordered = project.clone();
    let entry = ordered
        .missions
        .iter()
        .position(|m| m.file.eq_ignore_ascii_case(&ordered.entry))
        .unwrap();
    let first = ordered.missions.remove(entry);
    ordered.missions.insert(0, first);
    let project = &ordered;
    let install = Install::open(directory)?;
    let reads_ares = install.manager.ships_ares();
    let _dialect = vera20k_core::rules::ares_switch::read_ares_way(reads_ares);
    let mut payload = BTreeMap::new();
    for a in &project.assets {
        payload.insert(
            a.name.to_ascii_lowercase(),
            read_bounded(&root.join(&a.source))?,
        );
    }
    let stock = |name: &str| install.manager.get_ref(name).unwrap_or_default();
    let mut mission_values = Vec::new();
    let declared_strings = project.strings.clone();
    let mut maps = Vec::new();
    for m in &project.missions {
        let bytes = if let Some(bytes) = overrides.get(&m.file.to_ascii_lowercase()) {
            bytes.to_vec()
        } else {
            read_bounded(&root.join(&m.source))?
        };
        let map = crate::editor_io::validate(&bytes)?;
        crate::wasm_mission::verify_map(&map.ini).with_context(|| m.file.clone())?;
        ensure!(
            !map.ini
                .section_or_empty("Basic")
                .read_bool("MultiplayerOnly", false),
            tr!(campaign.file_still_marked_multiplayer_map, file = m.file)
        );
        let roster = vera20k_core::map::houses::parse_house_roster(&map.ini, &[], None);
        let player = map
            .ini
            .section_or_empty("Basic")
            .read_string("Player", "", 64);
        ensure!(
            roster.houses.iter().any(|h| h.name == player),
            tr!(campaign.player_not_registered_file, file = m.file)
        );
        for (key, value) in [
            ("UIName", &m.ui_name),
            ("Briefing", &m.briefing),
            ("LSLoadMessage", &m.load_message),
            ("LSLoadBriefing", &m.load_briefing),
            ("LS640BkgdName", &m.background_640),
            ("LS800BkgdName", &m.background_800),
            ("LS800BkgdPal", &m.background_palette),
        ] {
            // Empty project values must clear metadata inherited from stock maps.
            mission_values.push((m.file.to_ascii_uppercase(), key.into(), value.clone()));
        }
        payload.insert(m.file.to_ascii_lowercase(), bytes);
        maps.push(map);
    }
    if !declared_strings.is_empty() {
        let empty: Vec<u8> = [0x43534620u32, 3, 0, 0, 0, 9]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect();
        payload.insert(
            "ra2md.csf".into(),
            merge_csf(
                install.manager.get_ref("ra2md.csf").unwrap_or(&empty),
                &declared_strings,
            )?,
        );
    }
    let shell_campaign = if project
        .missions
        .iter()
        .find(|m| m.file.eq_ignore_ascii_case(&project.entry))
        .unwrap()
        .side
        == "GDI"
    {
        "all1"
    } else {
        "sov1"
    };
    let mut battle = format!(
        "[Battles]\n0={}\n[{}]\nScenario={}\nCD=-1\n",
        project.id,
        project.id,
        project.entry.to_ascii_uppercase()
    );
    if !project.id.eq_ignore_ascii_case(shell_campaign) {
        battle.push_str(&format!(
            "[{shell_campaign}]\nScenario={}\nCD=-1\n",
            project.entry.to_ascii_uppercase()
        ));
        battle = battle.replacen(
            "[Battles]\n",
            &format!("[Battles]\n1={shell_campaign}\n"),
            1,
        );
    }
    payload.insert("battlemd.ini".into(), battle.into_bytes());
    payload.insert(
        "missionmd.ini".into(),
        patch_ini(stock("missionmd.ini"), &mission_values)?,
    );
    let mut mapsel = String::new();
    for side in ["GDI", "Nod", "ThirdSide"] {
        mapsel.push_str(&format!("[{side}]\n"));
        for (i, _) in project.missions.iter().enumerate() {
            mapsel.push_str(&format!("{}=EDSTAGE{i}\n", i + 1));
        }
    }
    let mut warnings = Vec::new();
    for (i, (m, map)) in project.missions.iter().zip(maps.iter()).enumerate() {
        mapsel.push_str(&format!(
            "[EDSTAGE{i}]\nScenario={}\n",
            m.file.to_ascii_uppercase()
        ));
        let terminal = map.basic.end_of_game == Some(true) || map.basic.one_time_only == Some(true);
        if !terminal {
            ensure!(
                map.basic.skip_map_select == Some(true),
                tr!(campaign.enable_skip_map_select_file_continue, file = m.file)
            );
            let mut edges = BTreeSet::new();
            for branch in [false, true] {
                let next = destination(&map.basic, branch)
                    .filter(|s| !s.is_empty())
                    .with_context(|| {
                        tr!(
                            campaign.file_missing_field,
                            file = m.file,
                            field = if branch {
                                "AltNextScenario"
                            } else {
                                "NextScenario"
                            }
                        )
                    })?;
                let index = project
                    .missions
                    .iter()
                    .position(|m| m.file.eq_ignore_ascii_case(next))
                    .with_context(|| {
                        tr!(
                            campaign.mission_file_references_next_which_not,
                            file = m.file,
                            next = next
                        )
                    })?;
                if edges.insert(index) {
                    mapsel.push_str(&format!("{}=EDSTAGE{index}\n", edges.len() - 1));
                }
            }
        }
        if map.basic.one_time_only == Some(true) {
            warnings.push(Warning::OneTimeOnly {
                file: m.file.clone(),
            });
        }
    }
    payload.insert("mapselmd.ini".into(), mapsel.into_bytes());
    let mut report = audit_resources(project, &maps, &payload, &install)?;
    report.warnings.splice(0..0, warnings);
    report.shell_campaign = shell_campaign.into();
    Ok(Prepared { payload, report })
}

/// Shared dependency audit for CLI and package publishing. No export or rewrite.
pub fn audit_resources(
    project: &Project,
    maps: &[vera20k_core::map::map_file::MapFile],
    payload: &BTreeMap<String, Vec<u8>>,
    install: &Install,
) -> Result<Report> {
    let mut warnings = Vec::new();
    let lookup = |name: &str| {
        payload
            .get(&name.to_ascii_lowercase())
            .map(Vec::as_slice)
            .or_else(|| install.manager.get_ref(name))
    };
    let contains = |name: &str| {
        payload.contains_key(&name.to_ascii_lowercase()) || install.manager.contains(name)
    };
    let table = CsfFile::load_active(install.manager.ships_ares(), lookup)?.0;
    let sounds = SoundRegistry::from_ini(&IniFile::from_bytes(
        lookup(install.manager.ini_roots().sound()).unwrap_or_default(),
    )?);
    let eva = EvaRegistry::from_ini(&IniFile::from_bytes(
        lookup(install.manager.ini_roots().eva()).unwrap_or_default(),
    )?);
    let mut themes = vera20k_core::rules::theme_ini::catalog_from_ini(&IniFile::from_bytes(
        lookup(install.manager.ini_roots().theme()).unwrap_or_default(),
    )?);
    for entry in vera20k_core::rules::theme_ini::catalog_from_ini(&IniFile::from_bytes(
        lookup("theme.ini").unwrap_or_default(),
    )?) {
        if entry.normal
            && first_valid_audio_file(&format!("{}.wav", entry.sound), false, |file| {
                lookup(file).is_some_and(|bytes| valid_audio_dependency(file, bytes))
            })
            .is_some()
            && !themes
                .iter()
                .any(|t| t.key.eq_ignore_ascii_case(&entry.key))
        {
            themes.push(entry);
        }
    }
    let art = IniFile::from_bytes(
        lookup(install.manager.ini_roots().art()).context(tr!(campaign.missing_artmd_ini))?,
    )?;
    let movies: Vec<_> = art
        .section("Movies")
        .map(|s| s.raw_entries().map(|(_, v)| v.to_string()).collect())
        .unwrap_or_default();
    let custom_audio = payload.contains_key("audio.idx") || payload.contains_key("audio.bag");
    let audio = if custom_audio {
        Some(
            vera20k_core::assets::audio_bag::AudioIndex::from_idx_bag(
                lookup("audio.idx").context(tr!(campaign.missing_audio_idx))?,
                lookup("audio.bag")
                    .context(tr!(campaign.missing_audio_bag))?
                    .to_vec(),
            )
            .context(tr!(campaign.invalid_custom_audio_index))?,
        )
    } else {
        install.manager.load_audio_index()?.map(|a| a.index)
    };
    let mut dependencies = Vec::new();
    let mut invalid_parameters = false;
    let ordinal_name = |kind: &str, value: Option<i32>| {
        let name = value.and_then(|index| match kind {
            "Sound" => sounds.entry_by_index(index).map(|e| e.id.clone()),
            "Eva" => eva.entry_by_index(index).map(|e| e.name.clone()),
            "Theme" => usize::try_from(index)
                .ok()
                .and_then(|i| themes.get(i))
                .map(|e| e.key.clone()),
            "Movie" => usize::try_from(index)
                .ok()
                .and_then(|i| movies.get(i))
                .cloned(),
            _ => None,
        });
        name.unwrap_or_else(|| format!("<invalid ordinal {value:?}>"))
    };
    let mut dep = |owner: &str, kind: &str, name: &str, resolved: bool, source: String| {
        dependencies.push(Dependency {
            owner: owner.into(),
            kind: kind.into(),
            name: name.into(),
            resolved,
            source,
        });
    };
    for (m, map) in project.missions.iter().zip(maps.iter()) {
        let mut refs: Vec<(String, String)> = Vec::new();
        for key in [
            "Intro",
            "Brief",
            "Action",
            "Win",
            "Lose",
            "PostScore",
            "PreMapSelect",
        ] {
            let s = map.ini.section_or_empty("Basic").read_string(key, "", 128);
            if !s.is_empty() && !s.eq_ignore_ascii_case("<none>") {
                refs.push(("Movie".into(), s));
            }
        }
        if let Some(s) = map
            .basic
            .theme
            .as_ref()
            .filter(|s| !s.eq_ignore_ascii_case("<none>"))
        {
            refs.push(("Theme".into(), s.clone()));
        }
        for house in vera20k_core::map::houses::parse_house_roster(&map.ini, &[], None).houses {
            if let Some(label) = house.ui_name {
                refs.push(("Csf".into(), label));
            }
        }
        for key in [
            "UnderParTitle",
            "UnderParMessage",
            "OverParTitle",
            "OverParMessage",
        ] {
            // Match the engine's 0x1f-byte reader; audit explicit map fields
            // without making the native fallback labels new dependencies.
            let value = map
                .ini
                .section_or_empty("Ranking")
                .read_string(key, "", 0x1f);
            if !value.is_empty() {
                refs.push(("Csf".into(), value));
            }
        }
        for key in [&m.ui_name, &m.briefing, &m.load_message, &m.load_briefing] {
            if !key.is_empty() {
                refs.push(("Csf".into(), key.clone()));
            }
        }
        for name in [&m.background_640, &m.background_800, &m.background_palette] {
            if !name.is_empty() {
                refs.push(("File".into(), name.clone()));
            }
        }
        let doc = MapDocument::new(Baseline::parse(
            payload
                .get(&m.file.to_ascii_lowercase())
                .with_context(|| {
                    tr!(
                        campaign.missing_map_snapshot_dependency_check_file,
                        file = m.file
                    )
                })?
                .clone()
                .into(),
            map,
        )?);
        for id in mission::ids(&doc, Kind::Trigger) {
            // decode_list returns editor-owned diagnostic keys. Keep their original
            // wording for export and translate them when rendering the report.
            let actions = {
                let _language = ra2_map_i18n::enter(ra2_map_i18n::Language::Chinese);
                mission::decode_list(&doc.ini_text("Actions", &id), false)
            };
            match actions {
                Ok(rows) => {
                    for row in rows {
                        let kind = match row[1].as_str() {
                            "4" => Some("Csf"),
                            "6" => Some("Eva"),
                            "7" => Some("Sound"),
                            "8" => Some("Theme"),
                            _ => None,
                        };
                        if let Some(kind) = kind {
                            refs.push((kind.into(), row[2].clone()));
                        }
                        let consumed = match row[0].as_str() {
                            "19" | "98" | "99" => Some("Sound"),
                            "20" => Some("Theme"),
                            "21" => Some("Eva"),
                            "10" | "100" | "117" => Some("Movie"),
                            _ => None,
                        };
                        if let Some(consumed) = consumed.filter(|k| Some(*k) != kind) {
                            let entry = vera20k_core::map::actions::ActionEntry {
                                kind: row[0].parse().unwrap_or(-1),
                                params: row[1..].to_vec(),
                                waypoint_index: None,
                            };
                            let value = match row[1].as_str() {
                                "6" => eva.index_of(&row[2]),
                                "7" => sounds.index_of(&row[2]),
                                "8" => themes
                                    .iter()
                                    .position(|t| t.key.eq_ignore_ascii_case(&row[2]))
                                    .map(|i| i as i32),
                                _ => entry.literal_value(),
                            };
                            let literal = match row[1].as_str() {
                                "0" | "11" => Some(&row[2]),
                                "5" | "9" => Some(&row[7]),
                                _ => None,
                            };
                            if literal.is_some_and(|v| v.parse::<i32>().is_err()) {
                                invalid_parameters = true;
                                warnings.push(Warning::NumericParameter {
                                    file: m.file.clone(),
                                    id: id.clone(),
                                    action: row[0].clone(),
                                });
                            }
                            refs.push((consumed.into(), ordinal_name(consumed, value)));
                        }
                        if mission::schema::opcode(false, row[0].parse().unwrap_or(-1)).is_none() {
                            warnings.push(Warning::UnknownAction {
                                file: m.file.clone(),
                                id: id.clone(),
                                action: row[0].clone(),
                            });
                        }
                    }
                }
                Err(e) => warnings.push(Warning::InvalidActions {
                    file: m.file.clone(),
                    id,
                    reason: e.to_string(),
                }),
            }
        }
        for id in mission::ids(&doc, Kind::Script) {
            for (key, value) in mission::fields(&doc, Kind::Script, &id) {
                if key.parse::<usize>().is_err() {
                    continue;
                }
                let row = mission::csv(&String::from_utf8_lossy(&value));
                if row.len() != 2 {
                    warnings.push(Warning::InvalidScript {
                        file: m.file.clone(),
                        id: id.clone(),
                        key,
                    });
                    continue;
                }
                let kind = match row[0].as_str() {
                    "25" => Some("Sound"),
                    "26" => Some("Movie"),
                    "27" => Some("Theme"),
                    _ => None,
                };
                if let Some(kind) = kind {
                    refs.push((kind.into(), ordinal_name(kind, row[1].parse().ok())));
                }
            }
        }
        refs.sort();
        refs.dedup();
        for (kind, name) in refs {
            let mut files = Vec::new();
            let found = match kind.as_str() {
                "Csf" => table.get(&name).is_some(),
                "Sound" => {
                    let entry = sounds.get(&name);
                    if let Some(entry) = entry {
                        files.extend(entry.sounds.iter().map(|s| (s.clone(), true)));
                    }
                    entry.is_some_and(|entry| {
                        !entry.sounds.is_empty()
                            && audio.as_ref().is_none_or(|a| {
                                entry
                                    .sounds
                                    .iter()
                                    .all(|sample| a.find_sample_index(sample).is_some())
                            })
                    })
                }
                "Eva" => {
                    let entry = eva.entry(&name);
                    if let Some(entry) = entry {
                        files.extend(
                            [&entry.allied, &entry.russian, &entry.yuri]
                                .into_iter()
                                .filter_map(|s| s.as_ref().map(|s| (s.clone(), true))),
                        );
                    }
                    entry.is_some()
                }
                "Theme" => {
                    let entry = themes.iter().find(|t| t.key.eq_ignore_ascii_case(&name));
                    if let Some(entry) = entry {
                        files.push((format!("{}.wav", entry.sound), false));
                    }
                    entry.is_some()
                }
                "Movie" => {
                    let movie = movies.iter().find(|m| m.eq_ignore_ascii_case(&name));
                    if let Some(movie) = movie {
                        files.extend(
                            movie_dependency_files(&format!("{movie}.bik"), contains)
                                .into_iter()
                                .map(|file| (file, false)),
                        );
                        if !warnings.contains(&Warning::MoviePresence) {
                            warnings.push(Warning::MoviePresence);
                        }
                    }
                    movie.is_some()
                }
                _ => {
                    files.push((name.clone(), false));
                    true
                }
            };
            dep(
                &m.file,
                &kind,
                &name,
                found,
                if kind == "Csf" && payload.contains_key("ra2md.csf") {
                    "package:ra2md.csf".into()
                } else {
                    "effective catalog".into()
                },
            );
            for (file, bag) in files {
                let path = if bag || kind == "Theme" {
                    first_valid_audio_file(&file, bag, |candidate| {
                        lookup(candidate)
                            .is_some_and(|bytes| valid_audio_dependency(candidate, bytes))
                    })
                } else if kind == "Movie" {
                    contains(&file).then(|| file.clone())
                } else {
                    lookup(&file).is_some().then(|| file.clone())
                };
                let indexed = bag && audio.as_ref().is_some_and(|a| a.get(&file).is_some());
                let source = path
                    .as_deref()
                    .map(|s| {
                        if payload.contains_key(&s.to_ascii_lowercase()) {
                            format!("package:{s}")
                        } else if kind == "Movie" {
                            // Source byte lookup would load the whole video.
                            "base installation (catalog presence)".into()
                        } else {
                            install
                                .manager
                                .get_with_source_ref(s)
                                .map_or("base installation".into(), |(_, src)| src.into())
                        }
                    })
                    .unwrap_or_else(|| {
                        if indexed {
                            if custom_audio {
                                "package audio.idx/audio.bag".into()
                            } else {
                                "base audio.idx/audio.bag".into()
                            }
                        } else {
                            "missing".into()
                        }
                    });
                dep(
                    &m.file,
                    "File",
                    path.as_deref().map_or(file.as_str(), |s| s),
                    audio_dependency_resolved(bag, audio.is_some(), path.is_some(), indexed),
                    source,
                );
            }
        }
    }
    Ok(Report {
        passed: !invalid_parameters && dependencies.iter().all(|d| d.resolved),
        entry: project.entry.clone(),
        shell_campaign: String::new(),
        dependencies,
        warnings,
        files: payload.keys().cloned().collect(),
    })
}

pub fn audit_map(bytes: &[u8], name: &str, install: &Install) -> Result<Report> {
    let map = crate::editor_io::validate(bytes)?;
    let ini = IniFile::from_bytes(install.manager.get_ref("missionmd.ini").unwrap_or_default())?;
    let meta = ini.section_or_empty(name);
    let mission = ra2_map_document::campaign::Mission {
        file: name.into(),
        ui_name: meta.read_string("UIName", "", 128),
        briefing: meta.read_string("Briefing", "", 128),
        load_message: meta.read_string("LSLoadMessage", "", 128),
        load_briefing: meta.read_string("LSLoadBriefing", "", 128),
        background_640: meta.read_string("LS640BkgdName", "", 128),
        background_800: meta.read_string("LS800BkgdName", "", 128),
        background_palette: meta.read_string("LS800BkgdPal", "", 128),
        ..Default::default()
    };
    let project = Project {
        version: 1,
        entry: name.into(),
        missions: vec![mission],
        ..Default::default()
    };
    audit_resources(
        &project,
        &[map],
        &BTreeMap::from([(name.to_ascii_lowercase(), bytes.to_vec())]),
        install,
    )
}

/// Install into a new directory against an explicit base installation. Only
/// base archives, selected process roots and declared file dependencies enter it.
pub fn install_clean(package: &Path, base: &Path, output: &Path) -> Result<()> {
    ensure!(
        !output.exists(),
        tr!(campaign.test_installation_folder_exists)
    );
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(package.join("manifest.json"))?)?;
    let files = manifest["files_sha256"]
        .as_object()
        .context(tr!(campaign.invalid_publication_manifest))?;
    let report: serde_json::Value =
        serde_json::from_slice(&fs::read(package.join("dependencies.json"))?)?;
    ensure!(
        report["passed"] == true,
        tr!(campaign.package_dependency_checks_failed)
    );
    let mut checked = Vec::new();
    for (name, hash) in files {
        filename(name)?;
        let bytes = read_bounded(&package.join(name))?;
        ensure!(
            Some(vera20k_core::util::sha256::sha256_hex(&bytes).as_str()) == hash.as_str(),
            tr!(
                campaign.published_file_verification_failed_name,
                name = name
            )
        );
        checked.push((name.clone(), bytes));
    }
    fs::create_dir(output)?;
    // Only this newly-created directory is removed on a failed install.
    let result = (|| {
        let mut names: BTreeSet<String> = [
            "rulesmd.ini",
            "artmd.ini",
            "aimd.ini",
            "soundmd.ini",
            "evamd.ini",
            "thememd.ini",
            "theme.ini",
            "ra2md.csf",
            "game.fnt",
            "audio.idx",
            "audio.bag",
            "temperatmd.ini",
            "snowmd.ini",
            "urbanmd.ini",
            "urbannmd.ini",
            "desertmd.ini",
            "lunarmd.ini",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        for d in report["dependencies"]
            .as_array()
            .context(tr!(campaign.invalid_dependency_table))?
        {
            if d["kind"] == "File"
                && let Some(name) = d["name"].as_str()
            {
                filename(name)?;
                names.insert(name.to_ascii_lowercase());
            }
        }
        for e in fs::read_dir(base)? {
            let e = e?;
            if !e.file_type()?.is_file() {
                continue;
            }
            let name = e.file_name().to_string_lossy().to_ascii_lowercase();
            if (name.ends_with(".mix") || names.contains(&name)) && !files.contains_key(&name) {
                fs::hard_link(e.path(), output.join(&name))
                    .or_else(|_| fs::copy(e.path(), output.join(&name)).map(|_| ()))?;
            }
        }
        for (name, bytes) in checked {
            fs::write(output.join(name), bytes)?;
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(output);
    }
    result
}
/// Destination must be new; no user's installation is modified by export.
pub fn export(prepared: Prepared, output: &Path) -> Result<Report> {
    ensure!(
        prepared.report.passed,
        tr!(campaign.missing_resources_review_dependency_report)
    );
    ensure!(
        !output.exists(),
        tr!(campaign.publication_folder_exists_choose_new_folder)
    );
    let parent = output
        .parent()
        .context(tr!(campaign.publication_folder_no_parent_directory))?;
    fs::create_dir_all(parent)?;
    let stage = parent.join(format!(
        ".yr-package-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    fs::create_dir(&stage)?;
    let result = (|| {
        let mut hashes = BTreeMap::new();
        for (name, bytes) in &prepared.payload {
            filename(name)?;
            fs::write(stage.join(name), bytes)?;
            hashes.insert(name, vera20k_core::util::sha256::sha256_hex(bytes));
        }
        fs::write(
            stage.join("dependencies.json"),
            serde_json::to_vec_pretty(&prepared.report)?,
        )?;
        fs::write(
            stage.join("manifest.json"),
            serde_json::to_vec_pretty(
                &serde_json::json!({"version":1,"engine":"VERA20k (pinned Git dependency)","files_sha256":hashes,"scope":"campaign maps and declared mission resources; stock assets supplied by recipient"}),
            )?,
        )?;
        fs::write(
            stage.join("INSTALL.txt"),
            "将本目录数据文件复制到单独的 YR/VERA20k 游戏目录。保留依赖报告，使用配套引擎；BATTLEMD/MISSIONMD/MAPSELMD 与 RA2MD.CSF 是进程资源，安装后重启游戏。此包不含游戏本体或原版 MIX。\r\n",
        )?;
        fs::rename(&stage, output)?;
        Ok(prepared.report.clone())
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&stage);
    }
    result
}
