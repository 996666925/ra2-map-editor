//! VERA high bridges keep one row per span, independent of the ground OverlayPack.
//! The pinned retail engine predates the optional VERA bridge sections.
use crate::document::{Cell, MapDocument, Record, Target, Value};
use anyhow::{Context, Result, ensure};
use ra2_map_i18n::tr;
use std::collections::BTreeMap;
use vera20k_core::map::bridge_facts::{
    BridgeFlagStamp, BridgeStampSlot, high_bridge_stamp_for_overlay,
};
use vera20k_core::rules::overlay_types::is_bridge_overlay_index;

pub const SPANS: &str = "VERABridgeSpans";
pub const HUTS: &str = "VERABridgeHuts";
pub const SECTIONS: &str = "VERABridgeSections";

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Condition {
    #[default]
    Intact,
    Damaged,
    Missing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub wood: bool,
    pub start: Cell,
    pub end: Cell,
    pub level: u8,
}

impl Span {
    pub fn axis(self) -> usize {
        usize::from(self.start[1] != self.end[1])
    }
    pub fn last(self) -> u16 {
        let axis = self.axis();
        self.end[axis] - self.start[axis]
    }
    pub fn anchor(self, row: u16) -> Cell {
        let mut p = self.start;
        p[self.axis()] += row;
        p
    }
    pub fn bank(self, far: bool) -> Cell {
        let mut p = if far { self.end } else { self.start };
        p[self.axis()] = p[self.axis()].wrapping_add_signed(if far { 1 } else { -1 });
        p
    }
    pub fn near_bank(self, far: bool, at: Cell) -> bool {
        let bank = self.bank(far);
        at[0].abs_diff(bank[0]).max(at[1].abs_diff(bank[1])) <= 16
    }
    pub fn overlay(self) -> u16 {
        (if self.wood { 237 } else { 24 }) + self.axis() as u16
    }
    fn encode(self) -> Vec<u8> {
        let material = if self.wood { "Wood" } else { "Concrete" };
        let axis = if self.axis() == 0 { "X" } else { "Y" };
        format!(
            "{material},{axis},{},{},{},{},{}",
            self.start[0], self.start[1], self.end[0], self.end[1], self.level
        )
        .into_bytes()
    }
    pub fn cells(self, row: u16) -> impl Iterator<Item = Cell> {
        let [x, y] = self.anchor(row);
        BridgeFlagStamp::new((x, y), if self.axis() == 0 { 0 } else { 6 }, true)
            .slots()
            .into_iter()
            .flatten()
            .filter_map(|(slot, p)| {
                if matches!(slot, BridgeStampSlot::Forward3 | BridgeStampSlot::ExtraDir6) {
                    return None;
                }
                let (x, y) = p?;
                Some([x as u16, y as u16])
            })
    }
}

#[derive(Clone, Debug)]
pub struct Binding {
    pub id: u32,
    pub far: bool,
    target: Target,
}

#[derive(Clone, Debug, Default)]
pub struct Layers {
    pub spans: BTreeMap<u32, Span>,
    pub huts: BTreeMap<Cell, Binding>,
    span_keys: BTreeMap<u32, String>,
    changes: BTreeMap<(u32, u16), (String, Condition)>,
}

fn invalid() -> &'static str {
    tr!(landscape.invalid_bridge_layers)
}

fn fields<const N: usize>(bytes: &[u8]) -> Result<[&str; N]> {
    let values: Vec<_> = std::str::from_utf8(bytes)?
        .split(',')
        .map(str::trim)
        .collect();
    values.try_into().map_err(|_| anyhow::anyhow!(invalid()))
}

impl Layers {
    pub fn read(doc: &MapDocument) -> Result<Self> {
        let mut layers = Self::default();
        let mut total = 0usize;
        for (_, key, raw) in doc.physical_ini_entries(SPANS) {
            let id = key.parse()?;
            let [material, axis, x, y, ex, ey, z] = fields(&raw)?;
            let span = Span {
                wood: material.eq_ignore_ascii_case("Wood"),
                start: [x.parse()?, y.parse()?],
                end: [ex.parse()?, ey.parse()?],
                level: z.parse()?,
            };
            let a = span.axis();
            ensure!(
                (span.wood || material.eq_ignore_ascii_case("Concrete"))
                    && axis.eq_ignore_ascii_case(if a == 0 { "X" } else { "Y" })
                    && span.start[a] < span.end[a]
                    && span.start[1 - a] == span.end[1 - a]
                    && (4..=127).contains(&span.level)
                    && doc.contains_cell(span.start)
                    && doc.contains_cell(span.end)
                    && doc.contains_cell(span.bank(false))
                    && doc.contains_cell(span.bank(true))
                    && layers.spans.insert(id, span).is_none(),
                invalid()
            );
            total += usize::from(span.last()) + 1;
            ensure!(total <= 65536, invalid());
            layers.span_keys.insert(id, key);
        }
        for (target, _, raw) in doc.physical_ini_entries(HUTS) {
            let [x, y, id, end] = fields(&raw)?;
            let at = [x.parse()?, y.parse()?];
            let id = id.parse()?;
            let far = end.eq_ignore_ascii_case("End");
            ensure!(
                doc.contains_cell(at)
                    && (far || end.eq_ignore_ascii_case("Start"))
                    && layers.spans.get(&id).is_some_and(|s| s.near_bank(far, at))
                    && layers
                        .huts
                        .insert(at, Binding { id, far, target })
                        .is_none(),
                invalid()
            );
        }
        for (_, key, raw) in doc.physical_ini_entries(SECTIONS) {
            let (id, row) = key.split_once('.').with_context(invalid)?;
            let (id, row) = (id.parse()?, row.parse()?);
            let raw = raw.trim_ascii();
            let condition = if raw.eq_ignore_ascii_case(b"Missing") {
                Condition::Missing
            } else {
                ensure!(raw.eq_ignore_ascii_case(b"Damaged"), invalid());
                Condition::Damaged
            };
            ensure!(
                layers.spans.get(&id).is_some_and(|s| row <= s.last())
                    && layers.changes.insert((id, row), (key, condition)).is_none(),
                invalid()
            );
        }
        Ok(layers)
    }

    pub fn condition(&self, id: u32, row: u16) -> Condition {
        self.changes
            .get(&(id, row))
            .map(|v| v.1)
            .unwrap_or_default()
    }
    // Match the engine's BridgeSpans::frame. Only this span's own rows
    // determine the two edges, even where another deck shares the anchor.
    fn frame(&self, id: u32, span: Span, row: u16) -> Option<u8> {
        use Condition::{Damaged, Intact, Missing};
        let current = self.condition(id, row);
        if current == Missing {
            return None;
        }
        let pick = |x, y| if span.axis() == 0 { x } else { y };
        let before = row.checked_sub(1).map_or(Intact, |r| self.condition(id, r));
        let after = row.checked_add(1).map_or(Intact, |r| self.condition(id, r));
        Some(match (before, after) {
            (Missing, Missing) => pick(6, 15),
            (Missing, _) => pick(7, 17),
            (_, Missing) => pick(8, 16),
            _ if current == Damaged => pick(6, 15),
            (Damaged, Damaged) => pick(6, 15),
            (Damaged, _) => pick(4, 14),
            (_, Damaged) => pick(5, 13),
            _ => pick(0, 9),
        })
    }

    pub fn art(&self) -> impl Iterator<Item = (Cell, u16, u8, u8)> + '_ {
        self.spans.iter().flat_map(move |(&id, &span)| {
            (0..=span.last()).filter_map(move |row| {
                Some((
                    span.anchor(row),
                    span.overlay(),
                    self.frame(id, span, row)?,
                    span.level,
                ))
            })
        })
    }

    // Reserve the full footprint even for missing rows: a repair must always fit.
    pub fn validate(&self, doc: &MapDocument) -> Result<()> {
        let mut columns = BTreeMap::<Cell, Vec<u8>>::new();
        for span in self.spans.values() {
            for row in 0..=span.last() {
                for at in span.cells(row) {
                    doc.check_cell(at)?;
                    let heights = columns.entry(at).or_default();
                    let floor = doc
                        .terrain(at)
                        .map_or(doc.base.header.level as i8, |t| t.level as i8);
                    ensure!(
                        floor < span.level as i8
                            && heights.iter().all(|z| z.abs_diff(span.level) >= 4),
                        tr!(landscape.layer_clearance, x = at[0], y = at[1])
                    );
                    heights.push(span.level);
                    // Invert all native setter visits (including Forward3 and ExtraDir6).
                    for (dx, dy, dir) in [
                        (0, 0, None),
                        (0, 1, Some(0)),
                        (0, 2, Some(0)),
                        (0, 3, Some(0)),
                        (0, -1, Some(0)),
                        (1, 0, Some(6)),
                        (2, 0, Some(6)),
                        (3, 0, Some(6)),
                        (-1, 0, Some(6)),
                        (-2, 0, Some(6)),
                    ] {
                        let p = [at[0].wrapping_add_signed(dx), at[1].wrapping_add_signed(dy)];
                        if !doc.contains_cell(p) {
                            continue;
                        }
                        let id = doc.overlay(p).0;
                        let clash = match dir {
                            None => is_bridge_overlay_index(id),
                            Some(dir) => {
                                high_bridge_stamp_for_overlay(id).is_some_and(|(_, d)| d == dir)
                            }
                        };
                        ensure!(
                            !clash,
                            tr!(landscape.layer_native_conflict, x = p[0], y = p[1])
                        );
                    }
                }
            }
        }
        Ok(())
    }

    pub fn add(doc: &mut MapDocument, span: Span) -> Result<u32> {
        let layers = Self::read(doc)?;
        let id = (1..=u32::MAX)
            .find(|id| !layers.spans.contains_key(id))
            .with_context(invalid)?;
        doc.set_ini(SPANS, &id.to_string(), Some(span.encode()))?;
        Ok(id)
    }

    pub fn set_condition(
        &self,
        doc: &mut MapDocument,
        id: u32,
        row: u16,
        condition: Condition,
    ) -> Result<()> {
        ensure!(
            self.spans.get(&id).is_some_and(|span| row <= span.last()),
            invalid()
        );
        let key = self
            .changes
            .get(&(id, row))
            .map_or_else(|| format!("{id}.{row}"), |v| v.0.clone());
        let raw = match condition {
            Condition::Intact => None,
            Condition::Damaged => Some(b"Damaged".to_vec()),
            Condition::Missing => Some(b"Missing".to_vec()),
        };
        doc.set_ini(SECTIONS, &key, raw)
    }
    pub fn remove(&self, doc: &mut MapDocument, id: u32) -> Result<()> {
        for (&(owner, _), (key, _)) in &self.changes {
            if owner == id {
                doc.set_ini(SECTIONS, key, None)?;
            }
        }
        for binding in self.huts.values().filter(|b| b.id == id) {
            doc.set(binding.target.clone(), None)?;
        }
        doc.set_ini(SPANS, self.span_keys.get(&id).with_context(invalid)?, None)
    }
    pub fn unbind(&self, doc: &mut MapDocument, at: Cell) -> Result<()> {
        doc.set(
            self.huts.get(&at).with_context(invalid)?.target.clone(),
            None,
        )
    }
    pub fn bind(&self, doc: &mut MapDocument, at: Cell, id: u32, far: bool) -> Result<()> {
        ensure!(
            self.spans.get(&id).is_some_and(|s| s.near_bank(far, at))
                && !self.huts.contains_key(&at),
            tr!(landscape.layer_hut_conflict)
        );
        let keys = doc.ini_fields(HUTS);
        let key = (0..=keys.len())
            .map(|n| n.to_string())
            .find(|k| !keys.contains_key(k))
            .unwrap();
        doc.set_ini(HUTS, &key, Some(hut_value(at, id, far)))
    }
}

fn hut_value(at: Cell, id: u32, far: bool) -> Vec<u8> {
    format!(
        "{},{},{id},{}",
        at[0],
        at[1],
        if far { "End" } else { "Start" }
    )
    .into_bytes()
}

// Binding identity is spatial. Moving or deleting a hut must not leave a
// stale reference that a later building at the old cell could inherit.
pub(crate) fn record_change(
    doc: &mut MapDocument,
    old: &Record,
    new: Option<&Record>,
) -> Result<()> {
    if old.section != "Structures" {
        return Ok(());
    }
    let Some(at) = old.cell() else { return Ok(()) };
    let next = new
        .filter(|r| r.section == "Structures" && r.type_id().eq_ignore_ascii_case(&old.type_id()))
        .and_then(Record::cell);
    if next == Some(at)
        || !doc
            .physical_ini_entries(HUTS)
            .into_iter()
            .any(|(_, _, raw)| {
                fields::<4>(&raw).is_ok_and(|[x, y, ..]| {
                    x.parse().ok() == Some(at[0]) && y.parse().ok() == Some(at[1])
                })
            })
    {
        return Ok(());
    }
    let layers = Layers::read(doc)?;
    let Some(binding) = layers.huts.get(&at) else {
        return Ok(());
    };
    let value = if let Some(to) = next {
        ensure!(
            layers.spans[&binding.id].near_bank(binding.far, to) && !layers.huts.contains_key(&to),
            tr!(landscape.layer_hut_conflict)
        );
        Some(hut_value(to, binding.id, binding.far))
    } else {
        None
    };
    doc.set(binding.target.clone(), value.map(Value::Ini))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bridge_art_tracks_the_gap_on_its_own_span() {
        let mut layers = Layers::default();
        for (id, end, level) in [(1, [6, 3], 4), (2, [3, 6], 8)] {
            layers.spans.insert(
                id,
                Span {
                    wood: id == 2,
                    start: if id == 1 { [0, 3] } else { [3, 0] },
                    end,
                    level,
                },
            );
        }
        let frames = |level, layers: &Layers| {
            layers
                .art()
                .filter(|a| a.3 == level)
                .map(|a| a.2)
                .collect::<Vec<_>>()
        };
        layers
            .changes
            .insert((1, 3), ("1.3".into(), Condition::Missing));
        layers
            .changes
            .insert((2, 3), ("2.3".into(), Condition::Damaged));
        assert_eq!(frames(4, &layers), [0, 0, 8, 7, 0, 0]);
        assert_eq!(frames(8, &layers), [9, 9, 13, 15, 14, 9, 9]);
        layers.changes.remove(&(1, 3));
        layers
            .changes
            .insert((2, 3), ("2.3".into(), Condition::Missing));
        assert_eq!(frames(4, &layers), [0; 7]);
        assert_eq!(frames(8, &layers), [9, 9, 16, 17, 9, 9]);
    }
}
