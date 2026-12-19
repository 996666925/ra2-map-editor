//! Memory and work bounds for the locked Ares ART inheritance readers.
use super::{ART_ENTRIES_MAX, ART_SECTIONS_MAX, Budget, add, check, mul};
use anyhow::{Result, ensure};
use ra2_map_i18n::tr;
use std::collections::{BTreeMap, BTreeSet};
use vera20k_core::{
    assets::mix_hash::crc_engine, rules::ini_parser::IniSection,
    util::native_string::narrow_widened,
};

// Editor work units cover entry-list scans, comparisons and string copies.
const MAX_COPY_WORK: usize = 128 << 20;

// Before returning source bytes to the core, also reserve traversal state for
// any extra include-list entries that header inheritance can introduce.
pub(super) const INCLUDE_ENTRY_RESERVE: usize =
    4 * (65 * (512 + size_of::<String>()) + 1024) + 4096;

#[derive(Default)]
struct KeySize {
    key: usize,
    value: usize,
    iterator: bool,
}

#[derive(Default)]
pub(super) struct HeaderInheritanceBudget {
    keys: BTreeMap<u32, KeySize>,
    exact_keys: BTreeMap<String, KeySize>,
    iterator_count: usize,
    iterator_value_max: usize,
    source_count: usize,
    core_loaded_bytes: usize,
    copy_headers: usize,
    merge_headers: usize,
    include_copy_headers: usize,
}

impl HeaderInheritanceBudget {
    pub(super) fn observe_source(&mut self, bytes: &[u8]) -> Result<()> {
        // load_fresh receives widened complete lines. load_into charges the
        // raw byte length, including the last unterminated line.
        let loaded = if self.source_count == 0 {
            let complete = bytes
                .iter()
                .rposition(|&byte| byte == b'\n')
                .map_or(&[][..], |end| &bytes[..=end]);
            add(
                complete.len(),
                complete.iter().filter(|&&byte| byte >= 0x80).count(),
            )?
        } else {
            bytes.len()
        };
        self.core_loaded_bytes = add(self.core_loaded_bytes, loaded)?;
        self.source_count = add(self.source_count, 1)?;
        Ok(())
    }

    pub(super) fn observe_header(&mut self) -> Result<()> {
        if self.source_count > 1 {
            self.merge_headers = add(self.merge_headers, 1)?;
        }
        Ok(())
    }

    pub(super) fn observe_copy(&mut self, include_destination: bool) -> Result<()> {
        self.copy_headers = add(self.copy_headers, 1)?;
        if include_destination {
            self.include_copy_headers = add(self.include_copy_headers, 1)?;
        }
        Ok(())
    }

    pub(super) fn observe_entry(
        &mut self,
        key: &str,
        crc: u32,
        value_bytes: usize,
        inherits_crc: u32,
    ) -> Result<()> {
        if key == "+" {
            // Authored '+' entries upper-bound the number of contiguous
            // iterator ordinals. An earlier skipped line can shift the real
            // ordinal assignment, so every generated key can carry the largest
            // iterator value seen anywhere in this prefix.
            let generated = format!("var_{}", self.iterator_count);
            let crc = crc_engine(generated.as_bytes());
            ensure!(
                crc != inherits_crc,
                "Ares iterator key can trigger $Inherits"
            );
            let key_bytes = generated.len();
            for size in [
                self.keys.entry(crc).or_default(),
                self.exact_keys.entry(generated).or_default(),
            ] {
                size.key = size.key.max(key_bytes);
                size.iterator = true;
            }
            self.iterator_value_max = self.iterator_value_max.max(value_bytes);
            self.iterator_count = add(self.iterator_count, 1)?;
        } else {
            let exact = self.exact_keys.entry(key.to_owned()).or_default();
            for size in [self.keys.entry(crc).or_default(), exact] {
                size.key = size.key.max(key.len());
                size.value = size.value.max(value_bytes);
            }
        }
        Ok(())
    }

    pub(super) fn prefix_reserve(
        &self,
        authored_sections: usize,
        authored_entries: usize,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<usize> {
        if self.copy_headers == 0 {
            return Ok(0);
        }
        let headers = self.copy_headers;
        let keys = self.keys.len();
        let mut key_bytes = 0;
        let mut text_bytes = 0;
        for size in self.keys.values() {
            check(cancelled)?;
            key_bytes = add(key_bytes, size.key)?;
            let value = if size.iterator {
                size.value.max(self.iterator_value_max)
            } else {
                size.value
            };
            text_bytes = add(text_bytes, add(size.key, value)?)?;
        }

        // The Ares fresh and merge arms both replace by CRC. A copy can
        // create a section and the same fresh header can still link its
        // authored body later. Count those physical sections independently.
        let sections = add(authored_sections, headers)?;
        let copied_entries = mul(headers, keys)?;
        let retained_entries = add(authored_entries, copied_entries)?.min(mul(sections, keys)?);
        ensure!(
            sections <= ART_SECTIONS_MAX && retained_entries <= ART_ENTRIES_MAX,
            "Ares [Child]:[Base] expanded section/entry limit (2048/32768)"
        );

        // Core's CopyBudget only logs and skips a copy that crosses this cap.
        // Qualify each prefix before the core can consume it, including the
        // root. Charge all earlier copy transitions at the newest upper bound.
        let copied_text = mul(headers, text_bytes)?;
        let core_limit = mul(self.core_loaded_bytes, 64)?.clamp(1 << 20, 32 << 20);
        ensure!(
            copied_text <= core_limit,
            "Ares [Child]:[Base] copy text bound {copied_text} exceeds locked core limit {core_limit}"
        );

        // replace_entry may scan and compare every stored key on each
        // replacement. The native sort can have quadratic comparison cost.
        // Count copied transitions, authored writes into possibly expanded
        // sections, and reindexing those sections on later source loads.
        let list_scan = add(key_bytes, keys)?;
        let entry_sort = mul(2, mul(keys, keys)?)?;
        let section_sort = mul(2, mul(sections, sections)?)?;
        let copy_work = mul(headers, add(text_bytes, mul(keys, list_scan)?)?)?;
        // A copied header and an authored merge header can each append a
        // section, forcing a later lookup to sort the enlarged index.
        let section_index_work = mul(add(headers, self.merge_headers)?, section_sort)?;
        let authored_work = mul(authored_entries, list_scan)?;
        let reindex_work = mul(mul(self.source_count, headers)?, entry_sort)?;
        let work = add(
            add(copy_work, section_index_work)?,
            add(authored_work, reindex_work)?,
        )?;
        ensure!(
            work <= MAX_COPY_WORK,
            "Ares [Child]:[Base] copy work limit exceeded ({work} units)"
        );

        // Existing source reserve covers authored INI records and parser
        // scratch. Count added retained records, map/vector growth, the
        // largest cloned parent and the extra per-load WrittenSections maps
        // together. The maps can clone copied keys in each touched section.
        let record_bytes = 4
            * (
                2 * size_of::<(String, String)>() // entries and the cloned parent
            + size_of::<String>() // key order
            + size_of::<(i32, usize, usize)>() // fresh entry index
            + size_of::<(i32, String)>() // WrittenSections
            + 16
                // table control bytes and small allocations
            );
        let copied_storage = add(
            mul(add(copied_entries, keys)?, record_bytes)?,
            mul(add(copied_text, text_bytes)?, 8)?,
        )?;
        let created_sections = mul(
            headers,
            8 * size_of::<vera20k_core::rules::ini_parser::IniSection>() + 4096,
        )?;
        let include_entries = mul(self.include_copy_headers, keys)?;
        let include_traversal = mul(include_entries, INCLUDE_ENTRY_RESERVE)?;
        add(add(copied_storage, created_sections)?, include_traversal)
    }
}

#[derive(Default)]
struct InheritanceSection {
    // The index resolves a section by CRC. Core cycle detection and its
    // completed set use the exact names from headers and parent tokens.
    names: BTreeSet<String>,
    parents: BTreeMap<u32, usize>,
}

#[derive(Default)]
pub(super) struct DirectiveInheritanceBudget {
    sections: BTreeMap<u32, InheritanceSection>,
    edges: usize,
    longest_name: usize,
    work: usize,
    graph_bytes: usize,
}

impl DirectiveInheritanceBudget {
    pub(super) fn graph_bytes(&self) -> usize {
        self.graph_bytes
    }

    fn charge_graph(&mut self, budget: &mut Budget, bytes: usize) -> Result<()> {
        budget.charge(bytes, tr!(model.budget_game_inherits_graph))?;
        self.graph_bytes = add(self.graph_bytes, bytes)?;
        Ok(())
    }

    fn charge_work(&mut self, work: usize) -> Result<()> {
        self.work = add(self.work, work)?;
        ensure!(
            self.work <= MAX_COPY_WORK,
            "Ares $Inherits preflight work limit exceeded"
        );
        Ok(())
    }

    pub(super) fn observe_name(&mut self, crc: u32, name: &str, budget: &mut Budget) -> Result<()> {
        if !self
            .sections
            .get(&crc)
            .is_some_and(|section| section.names.contains(name))
        {
            self.charge_graph(budget, add(256, mul(name.len(), 2)?)?)?;
            self.sections
                .entry(crc)
                .or_default()
                .names
                .insert(name.to_owned());
            self.longest_name = self.longest_name.max(name.len());
        }
        Ok(())
    }

    fn record_edge(
        &mut self,
        child: u32,
        parent: u32,
        count: usize,
        budget: &mut Budget,
    ) -> Result<()> {
        if let Some(old) = self
            .sections
            .get_mut(&child)
            .and_then(|section| section.parents.get_mut(&parent))
        {
            *old = (*old).max(count);
        } else {
            self.charge_graph(budget, 128)?;
            self.edges = add(self.edges, 1)?;
            self.sections
                .entry(child)
                .or_default()
                .parents
                .insert(parent, count);
        }
        Ok(())
    }

    pub(super) fn observe_directive(
        &mut self,
        child: u32,
        value: &str,
        budget: &mut Budget,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<()> {
        // A fresh CRC alias can select this same value. The core's reader
        // supplies tokenization and trimming limits for either spelling.
        let mut entry = IniSection::new(String::new());
        entry.set("$Inherits", value);
        let mut parents = BTreeMap::<u32, usize>::new();
        for name in entry.read_list("$Inherits", usize::MAX).unwrap_or_default() {
            check(cancelled)?;
            let name = name.trim();
            let crc = crc_engine(&narrow_widened(name));
            self.observe_name(crc, name, budget)?;
            *parents.entry(crc).or_default() += 1;
        }
        self.charge_work(mul(parents.len(), 32)?)?;
        for (parent, count) in parents {
            self.record_edge(child, parent, count, budget)?;
        }
        Ok(())
    }

    pub(super) fn observe_header_copy(
        &mut self,
        target: u32,
        source: u32,
        budget: &mut Budget,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<()> {
        let count = self
            .sections
            .get(&source)
            .map_or(0, |section| section.parents.len());
        if count == 0 || target == source {
            return Ok(());
        }
        self.charge_work(mul(count, 32)?)?;
        let scratch = mul(count, size_of::<(u32, usize)>())?;
        budget.charge(scratch, tr!(model.budget_game_inherits_header))?;
        // Header copies precede the destination body. Keep the union of all
        // possible lists under each CRC across earlier physical sections and
        // overwrites. The current source prefix fixes the order of copies.
        let parents: Vec<_> = self.sections[&source]
            .parents
            .iter()
            .map(|(&parent, &count)| (parent, count))
            .collect();
        for (parent, count) in parents {
            check(cancelled)?;
            self.record_edge(target, parent, count, budget)?;
        }
        budget.release(scratch);
        Ok(())
    }

    pub(super) fn prefix_reserve(
        &mut self,
        header: &HeaderInheritanceBudget,
        authored_counts: (usize, usize),
        max_depth: usize,
        budget: &mut Budget,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<usize> {
        if self.edges == 0 {
            return Ok(0);
        }
        let (authored_sections, authored_entries) = authored_counts;
        let physical_sections = add(authored_sections, header.copy_headers)?;
        let scratch = mul(self.sections.len(), 192)?;
        budget.charge(scratch, tr!(model.budget_game_inherits_traversal))?;
        let (references, depth, widest) =
            self.reference_bound(max_depth, physical_sections, cancelled)?;
        budget.release(scratch);

        // set() clears a section's fresh CRC index. Its post-write key space
        // includes distinct spellings sharing a CRC. Directive writes cannot
        // create a newly active `$Inherits` list: the literal key is omitted
        // by core, and a copied alias goes into the exact-key store.
        let keys = header.exact_keys.len();
        let mut text = 0;
        for size in header.exact_keys.values() {
            check(cancelled)?;
            let value = if size.iterator {
                size.value.max(header.iterator_value_max)
            } else {
                size.value
            };
            text = add(text, add(size.key, value)?)?;
        }
        let copied_entries = mul(references, keys)?;
        let header_entries = mul(header.copy_headers, header.keys.len())?;
        let expanded_entries = add(add(authored_entries, header_entries)?, copied_entries)?
            .min(mul(physical_sections, keys)?);
        ensure!(
            expanded_entries <= ART_ENTRIES_MAX,
            "Ares $Inherits expanded entry limit (32768)"
        );
        // Count visits even if a candidate parent turns out to be missing or
        // an already-cached name. Each can scan a full parent and stage keys.
        let chain = add(
            mul(add(depth, 2)?, add(self.longest_name, size_of::<String>())?)?,
            1024, // source name, diagnostic message, formatting overhead
        )?;
        let traversal_work = mul(references, add(add(chain, text)?, mul(keys, 8)?)?)?;
        ensure!(
            add(self.work, traversal_work)? <= MAX_COPY_WORK,
            "Ares $Inherits traversal work limit exceeded ({traversal_work} units)"
        );

        // The core text cap is checked after cloning a parent. Cap retained
        // text separately and always reserve a whole candidate clone, along
        // with active parent lists and diagnostics that outlive traversal.
        let retained = copied_entries.min(expanded_entries);
        let retained_text = mul(references, text)?
            .min(32 << 20)
            .min(mul(physical_sections, text)?);
        let store = add(mul(retained, 512)?, mul(retained_text, 8)?)?;
        let candidate = add(mul(keys, 192)?, mul(text, 4)?)?;
        let parent_lists = mul(mul(add(depth, 1)?, widest)?, add(self.longest_name, 96)?)?;
        let diagnostics = mul(references, mul(chain, 4)?)?;
        add(add(store, candidate)?, add(parent_lists, diagnostics)?)
    }

    fn reference_bound(
        &mut self,
        max_depth: usize,
        physical_sections: usize,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(usize, usize, usize)> {
        let ids: Vec<_> = self.sections.keys().copied().collect();
        let mut incoming = vec![0; ids.len()];
        let mut depth = vec![0; ids.len()];
        let mut references = 0;
        let mut widest = 0;
        for section in self.sections.values() {
            check(cancelled)?;
            let mut local = 0;
            for (&parent, &count) in &section.parents {
                incoming[ids.binary_search(&parent).expect("recorded parent")] += 1;
                local = add(local, count)?;
            }
            references = add(references, mul(section.names.len(), local)?)?;
            widest = widest.max(local);
        }
        let mut ready: Vec<_> = incoming
            .iter()
            .enumerate()
            .filter_map(|(i, &n)| (n == 0).then_some(i))
            .collect();
        let mut visited = 0;
        let mut longest = 0;
        while let Some(index) = ready.pop() {
            check(cancelled)?;
            visited += 1;
            longest = longest.max(depth[index]);
            for parent in self.sections[&ids[index]].parents.keys() {
                let p = ids.binary_search(parent).expect("recorded parent");
                depth[p] = depth[p].max(depth[index] + 1);
                incoming[p] -= 1;
                if incoming[p] == 0 {
                    ready.push(p);
                }
            }
        }
        let round_work = mul(add(self.edges, ids.len())?, 32)?;
        self.charge_work(mul(round_work, 2)?)?;
        if visited == ids.len() && longest <= max_depth {
            // All successful exact-name calls memoize. Missing parents only
            // add a diagnostic, so one parent list per possible name suffices.
            return Ok((references, longest, widest));
        }

        // Core retries unfinished branches. An active exact name cannot recur,
        // so even cyclic graphs have at most this many entered levels. This
        // keeps small cyclic/multiple-parent documents affordable while still
        // bounding repeated unfinished branches independently of memoization.
        let names = self
            .sections
            .values()
            .try_fold(0, |total, section| add(total, section.names.len()))?;
        let depth = max_depth.min(names.saturating_sub(1));
        // Each row is the max number of references below one entered section.
        self.charge_work(mul(round_work, add(depth, 1)?)?)?;
        let mut prev: Vec<_> = self
            .sections
            .values()
            .map(|section| section.parents.values().sum::<usize>())
            .collect();
        let mut next = vec![0usize; ids.len()];
        for _ in 0..depth {
            for (index, section) in self.sections.values().enumerate() {
                check(cancelled)?;
                next[index] = section.parents.iter().fold(0usize, |total, (id, weight)| {
                    let p = ids.binary_search(id).expect("recorded parent");
                    total.saturating_add(weight.saturating_mul(prev[p].saturating_add(1)))
                });
            }
            std::mem::swap(&mut prev, &mut next);
        }
        // process_directives visits every physical header, including duplicate
        // names. An unfinished branch is never memoized, so each occurrence
        // can repeat the most expensive bounded traversal.
        let references = physical_sections.saturating_mul(prev.into_iter().max().unwrap_or(0));
        ensure!(
            references <= MAX_COPY_WORK,
            "Ares $Inherits traversal work limit exceeded ({references} references)"
        );
        Ok((references, depth, widest))
    }
}
