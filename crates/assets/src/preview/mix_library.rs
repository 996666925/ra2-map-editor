//! Physical MIX contents are separate from the virtual filesystem's winning names.
use super::*;
use std::borrow::Cow;
use vera20k_core::assets::{asset_manager::PinnedNames, format_sniff::detect_format, xcc_database};

type MixRows = BTreeMap<Arc<str>, Vec<CatalogEntry>>;

fn extension(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(b"RIFF") {
        return match data.get(8..12) {
            Some(b"WEBP") => Some("webp"),
            Some(b"WAVE") => Some("wav"),
            _ => None,
        };
    }
    match data {
        [137, 80, 78, 71, 13, 10, 26, 10, ..] => Some("png"),
        [b'g', b'l', b'T', b'F', ..] => Some("glb"),
        [b'B', b'I', b'K', ..] => Some("bik"),
        [0x1a, 0x45, 0xdf, 0xa3, ..] => Some("webm"),
        _ => detect_format(data),
    }
}

impl CatalogBuilder<'_> {
    pub(super) fn index_mixes(
        &mut self,
        file: Option<&Path>,
        cancelled: &dyn Fn() -> bool,
        notes: &mut Vec<ra2_map_i18n::Message>,
    ) -> Result<(MixRows, ArchiveMap)> {
        let mut archives = ArchiveMap::new();
        self.manager.visit_archives(|name, mix| {
            archives.insert(name.into(), mix.clone());
        });
        // Standalone master archives have no game manager to name their children.
        for (_, def) in THEATER_DEFS {
            for name in def.mix_archives {
                self.mix_hint(name);
            }
        }
        for stem in [
            "audio",
            "audiomd",
            "cache",
            "cachemd",
            "cameo",
            "cameomd",
            "cameos",
            "conquer",
            "conqmd",
            "generic",
            "genermd",
            "isogen",
            "isogenmd",
            "isotem",
            "local",
            "localmd",
            "load",
            "loadmd",
            "neutral",
            "ntrlmd",
            "sidec01",
            "sidec01md",
            "sidec02",
            "sidec02md",
            "sidenc01",
            "sidenc02",
            "snowmd",
        ] {
            self.mix_hint(&format!("{stem}.mix"));
        }
        for source in archives.keys() {
            if let Some((_, leaf)) = source.rsplit_once(" -> ") {
                self.mix_hint(leaf);
            }
        }
        // An ordinary directory can also contain unregistered mod archives.
        // Do not mount these into the game's normal search path.
        const MAX_EXTRA_ARCHIVES: usize = 1024;
        let mut extra_count = 0;
        let mut extra_entries = 0;
        for path in &self.disk_mixes {
            if extra_count >= MAX_EXTRA_ARCHIVES || extra_entries >= self.limits.max_scan_entries {
                self.truncated = true;
                break;
            }
            check(cancelled)?;
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if archives.keys().any(|key| key.eq_ignore_ascii_case(name))
                || Some(path.as_path()) == file
            {
                continue;
            }
            extra_count += 1;
            match MixArchive::load(path) {
                Ok(mix) => {
                    extra_entries += mix.entry_count();
                    archives.insert(name.into(), mix);
                }
                Err(error) => notes.push(deferred!(
                    preview.cannot_list_path_error,
                    path = path.display(),
                    error = error
                )),
            }
        }
        let mut pending = archives
            .keys()
            .cloned()
            .map(|name| (name, 0))
            .collect::<Vec<_>>();
        if let Some(path) = file {
            let name: Arc<str> = path.to_string_lossy().into();
            let mix = MixArchive::load(path)
                .with_context(|| tr!(preview.cannot_open_mix, path = path.display()))?;
            archives.insert(name.clone(), mix);
            pending.push((name, 0));
        }
        let xcc = std::env::var_os(xcc_database::XCC_DATABASE_PATH_ENV)
            .map(PathBuf::from)
            .unwrap_or_else(|| xcc_database::DEFAULT_XCC_DATABASE_PATH.into());
        if xcc
            .metadata()
            .is_ok_and(|meta| meta.len() <= self.limits.max_file_bytes.min(4 << 20) as u64)
            && let Ok(db) = xcc_database::XccDatabase::load_from_disk()
        {
            for entry in db.entries().iter().take(self.limits.max_scan_entries) {
                check(cancelled)?;
                self.mix_hint(&entry.filename);
            }
        }
        let mut rows = MixRows::new();
        let mut scanned = 0;
        let mut total = 0;
        while let Some((source, depth)) = pending.pop() {
            check(cancelled)?;
            let mix = &archives[&source];
            if !mix.is_decrypted()
                && let Some(db) = mix.get_by_name("local mix database.dat")
                && db.len() <= self.limits.max_file_bytes
            {
                for token in db
                    .split(|byte| *byte == 0)
                    .take(self.limits.max_scan_entries)
                {
                    check(cancelled)?;
                    if let Ok(name) = std::str::from_utf8(token) {
                        self.mix_hint(name);
                    }
                }
            }
            let mut children = Vec::new();
            let mut entries = Vec::new();
            for entry in mix.entries() {
                check(cancelled)?;
                if scanned >= self.limits.max_scan_entries
                    || total >= self.limits.max_catalog_entries
                {
                    self.truncated = true;
                    break;
                }
                scanned += 1;
                let id = entry.id;
                let name = if let Some(name) = self.hints.get(&id)
                    && !name.ends_with(".mix")
                {
                    name.clone()
                } else {
                    // A mapped entry is a borrowed slice. Never read all payloads
                    // from an archive whose backend allocates on first access.
                    if mix.is_decrypted() {
                        continue;
                    }
                    let Some(bytes) = mix.entry_bytes(entry) else {
                        continue;
                    };
                    if let Some(ext) = extension(bytes) {
                        format!("#{:08x}.{ext}", id as u32)
                    } else {
                        if depth >= 4 || !MixArchive::looks_like_mix(bytes) {
                            continue;
                        }
                        let leaf = self
                            .hints
                            .get(&id)
                            .cloned()
                            .unwrap_or_else(|| format!("#{:08x}.mix", id as u32));
                        let key: Arc<str> = format!("{source} -> {leaf}").into();
                        if archives.contains_key(&key) {
                            continue;
                        }
                        if extra_count >= MAX_EXTRA_ARCHIVES
                            || extra_entries >= self.limits.max_scan_entries
                        {
                            self.truncated = true;
                            continue;
                        }
                        if let Ok(Some(child)) = mix.nested_archive_by_id(id)
                            && child.entry_count() > 0
                        {
                            extra_count += 1;
                            extra_entries += child.entry_count();
                            children.push((key, child));
                        }
                        continue;
                    }
                };
                let Some(kind) = AssetKind::from_name(&name) else {
                    continue;
                };
                entries.push(CatalogEntry {
                    name,
                    kind,
                    source: CatalogSource::Mix(source.clone()),
                });
                total += 1;
            }
            entries.sort_by(|a, b| {
                (a.name.starts_with('#'), &a.name).cmp(&(b.name.starts_with('#'), &b.name))
            });
            entries.dedup_by(|a, b| a.name == b.name);
            if !entries.is_empty()
                || file.is_some_and(|path| path.to_string_lossy() == source.as_ref())
            {
                rows.insert(source, entries);
            }
            if self.limits.max_scan_entries <= scanned || self.limits.max_catalog_entries <= total {
                self.truncated |= !pending.is_empty() || !children.is_empty();
                break;
            }
            for (key, child) in children {
                pending.push((key.clone(), depth + 1));
                archives.insert(key, child);
            }
        }
        // Master archives such as ra2.mix contain child MIXes rather than
        // standalone images. Keep the leaf source on each row for exact reads.
        let mut grouped = MixRows::new();
        for (source, entries) in &rows {
            if let Some((root, _)) = source.split_once(" -> ")
                && archives.contains_key(root)
            {
                grouped
                    .entry(root.into())
                    .or_default()
                    .extend_from_slice(entries);
            }
        }
        for (root, children) in grouped {
            let entries = rows.entry(root).or_default();
            entries.extend(children);
            entries.sort_by(|a, b| {
                (a.name.starts_with('#'), &a.name).cmp(&(b.name.starts_with('#'), &b.name))
            });
        }
        Ok((rows, archives))
    }

    fn mix_hint(&mut self, name: &str) {
        if self.hints.len() >= self.limits.max_scan_entries || validate_name(name).is_err() {
            return;
        }
        let name = name.to_ascii_lowercase();
        if AssetKind::from_name(&name).is_some() || name.ends_with(".mix") {
            self.hints.insert(mix_hash(&name), name);
        }
    }
}

impl Backend {
    pub(in crate::preview) fn select_member(
        &mut self,
        member: Option<&(Arc<str>, String)>,
    ) -> Result<()> {
        if self.mix.member.as_ref() == member {
            return Ok(());
        }
        let pins = member.map(|target| self.member_pins(target)).transpose()?;
        self.release_picture_decoders();
        // The manager still owns loose file snapshots, so keep their budget.
        // Reinstall the theater pins when returning to normal ICE lookup.
        if member.is_none() && self.source.bundled_ice {
            let view = self
                .view
                .as_ref()
                .context(tr!(preview.cannot_mount_vera_ice_assets_map))?;
            self.manager = open_manager(&self.source, view, &self.root)?;
            self.retained.clear();
        } else {
            self.manager.pin_names(pins);
        }
        self.mix.member = member.cloned();
        Ok(())
    }

    pub(super) fn member_pins(&self, (source, name): &(Arc<str>, String)) -> Result<PinnedNames> {
        validate_name(name)?;
        let missing = || tr!(preview.mix_member_missing, name = name, archive = source);
        let archive = self.archives.get(source).with_context(missing)?;
        let mut names = vec![name.clone()];
        let mut sources = Vec::new();
        if !archive.contains_id(mix_hash(name)) {
            // The engine resolves by filename. Give a recognized, nameless
            // entry a private single-file alias without extracting to disk.
            let id = name
                .split_once('.')
                .and_then(|(stem, _)| stem.strip_prefix('#'))
                .filter(|hex| hex.len() == 8)
                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                .with_context(missing)? as i32;
            ensure!(
                self.catalog
                    .mixes
                    .get(source)
                    .is_some_and(|entries| entries.iter().any(|entry| entry.name == *name)),
                missing()
            );
            let entry = archive
                .entries()
                .iter()
                .find(|entry| entry.id == id)
                .with_context(missing)?;
            let limit = self
                .limits
                .max_file_bytes
                .min(self.limits.max_cached_bytes / 2);
            ensure!(
                entry.size as usize <= limit,
                tr!(
                    preview.image_size_size_bytes_exceeds_limit,
                    size = entry.size,
                    cap = limit
                )
            );
            let data = archive.entry_bytes(entry).with_context(missing)?;
            let size = entry.size.to_le_bytes();
            let mut bytes = Vec::with_capacity(18 + data.len());
            bytes.extend(1u16.to_le_bytes());
            bytes.extend(size);
            bytes.extend(mix_hash(name).to_le_bytes());
            bytes.extend(0u32.to_le_bytes());
            bytes.extend(size);
            bytes.extend(data);
            sources.push((
                source.to_string(),
                Cow::Owned(MixArchive::from_bytes(bytes)?),
            ));
        }
        // Dependencies available in this archive take priority. Others
        // (notably theater palettes) still come from the applied game.
        if let Some((stem, _)) = name.rsplit_once('.') {
            for suffix in ["hva", "bag", "idx", "mask.png", "mask.webp"] {
                let dependency = format!("{stem}.{suffix}");
                if archive.contains_id(mix_hash(&dependency)) {
                    names.push(dependency);
                }
            }
        }
        if let Some(entries) = self.catalog.mixes.get(source) {
            names.extend(
                entries
                    .iter()
                    .filter(|e| e.kind == AssetKind::Palette && !e.name.starts_with('#'))
                    .map(|e| e.name.clone()),
            );
        }
        sources.push((source.to_string(), Cow::Borrowed(archive)));
        Ok(PinnedNames::new(names.iter().map(String::as_str), sources))
    }
}
