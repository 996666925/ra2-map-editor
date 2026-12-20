//! Collect only the scenario's overrides. A materialized view may be the
//! entire game folder, and generated MIXes may contain installation data.
use super::*;
use crate::assets::Install;
use ra2_map_i18n::tr;
use std::collections::HashSet;
use vera20k_core::map::map_file::MapFile;

impl Install {
    /// Keep the installation (including its cache lease) and scratch directory
    /// alive until the ZIP writer has consumed all the paths.
    pub fn package_files(
        &self,
        map: &MapFile,
        scratch: &Path,
    ) -> Result<BTreeMap<String, PathBuf>> {
        let view = self
            .view
            .as_ref()
            .context(tr!(common.map_resources_not_loaded))?;
        let theater = &map.header.theater;
        let mut files = BTreeMap::new();
        ensure!(
            !view
                .paths
                .directories()
                .any(|(_, dir)| view.directory.starts_with(dir)),
            tr!(assets.put_additional_assets_separate_directory)
        );
        let root = view.materialize(theater, &|| false)?;
        if root != view.directory {
            // Exclude other scenarios and synthesized langmd/expandmd99 MIXes.
            collect_tree(
                &root,
                Path::new(""),
                &mut files,
                false,
                &mut Vec::new(),
                &|| false,
            )?;
        }
        // Rebuild only the terrain that the view compacted. The cached
        // expansion can also contain entries from the game installation.
        let mut authored = BTreeMap::new();
        for dir in view.paths.high.iter().chain(&view.paths.extra) {
            collect_tree(
                dir,
                Path::new(""),
                &mut authored,
                false,
                &mut Vec::new(),
                &|| false,
            )?;
        }
        let terrain: Vec<_> = authored
            .iter()
            .filter(|(name, _)| {
                name.ends_with(".tem")
                    && !name.contains('/')
                    && !name.starts_with('.')
                    && !files.contains_key(*name)
            })
            .map(|(name, path)| (name.clone(), path.clone()))
            .collect();
        if !terrain.is_empty() || !view.paths.mixes.is_empty() {
            // Both the launcher and VERA recognize ECACHE*.MIX at the ZIP root.
            let name = "ecache-map-assets.mix";
            let target = scratch.join(name);
            if view.paths.mixes.is_empty() {
                write_mix_files(fs::File::create(&target)?, &terrain, &|| false)?;
            } else {
                let mut archives = Vec::new();
                if !terrain.is_empty() {
                    let tiles = scratch.join("terrain.mix");
                    write_mix_files(fs::File::create(&tiles)?, &terrain, &|| false)?;
                    archives.push(MixArchive::load(&tiles)?);
                }
                for path in &view.paths.mixes {
                    archives.push(MixArchive::load(path)?);
                }
                write_mix(&target, &archives.iter().collect::<Vec<_>>(), &|| false)?;
            }
            files.insert(name.into(), target);
        }
        // Map imports use the standard INI names. Keep just one copy of
        // each configured entry so the launcher won't flag its source alias.
        for &(key, default) in INI_ENTRIES {
            let Some((_, source)) = view
                .config
                .ini
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(key))
            else {
                continue;
            };
            let selected =
                if let Some((_, _, control)) = THEATERS.iter().find(|(_, k, _)| *k == key) {
                    format!("{control}editorres.ini")
                } else if view.config.is_incremental_ini(key) {
                    default.to_owned()
                } else {
                    source.clone()
                };
            let data = self.manager.get_ref(&selected).with_context(|| {
                tr!(
                    assets.required_ini_publishing_not_found_selected,
                    selected = selected
                )
            })?;
            let target = scratch.join(default);
            fs::write(&target, data)?;
            if !INI_ENTRIES
                .iter()
                .any(|(_, name)| name.eq_ignore_ascii_case(source))
            {
                files.remove(&source.to_ascii_lowercase());
            }
            files.insert(default.to_ascii_lowercase(), target);
        }
        if view.ini_config().theater_suffix.is_some() {
            for (_, _, control) in THEATERS {
                files.remove(&format!("{control}editorres.ini"));
            }
        }
        if theater.eq_ignore_ascii_case("DESERT") {
            // Only automatic bridge art is pruned. Keep the damaged siblings
            // even if the initial cells are all intact.
            let lookup = &self.theater.lookup;
            let mut used = HashSet::new();
            for id in map
                .cells
                .iter()
                .map(|cell| cell.tile_index)
                .collect::<HashSet<_>>()
            {
                if let Some(name) = lookup.filename(id) {
                    used.insert(name.to_ascii_lowercase());
                    if let Ok(id) = u16::try_from(id) {
                        used.extend(
                            lookup
                                .variant_filenames(id)
                                .iter()
                                .map(|n| n.to_ascii_lowercase()),
                        );
                    }
                }
            }
            files.retain(|name, _| {
                !crate::desert_bridge::is_bridge_base(name)
                    || authored.contains_key(name)
                    || used.contains(name)
            });
        }
        files.retain(|name, _| {
            !name
                .split('/')
                .any(|part| part.starts_with('.') || part.eq_ignore_ascii_case("mod.ini"))
        });
        Ok(files)
    }
}
