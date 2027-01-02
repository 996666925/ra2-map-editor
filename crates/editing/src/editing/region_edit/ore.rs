use super::{BTreeSet, Cell, MapDocument, egui, tr};

/// Sum the raw OverlayData bytes, including zero, by fixed overlay range.
/// Cache quantities separately from prices so a Rules reload reprices both totals.
fn amounts(overlays: impl Iterator<Item = (u16, u8)>) -> [i64; 4] {
    let mut amounts = [0; 4];
    for (id, data) in overlays {
        let kind = match id {
            102..=121 => 0, // Riparius
            27..=38 => 1,   // Cruentus
            127..=146 => 2, // Vinifera
            147..=166 => 3, // Aboreus
            _ => continue,
        };
        amounts[kind] += i64::from(data);
    }
    amounts
}

#[derive(Default)]
pub(super) struct OreStats {
    document: Option<(u64, u64)>,
    selection_revision: u64,
    map: [i64; 4],
    selected: [i64; 4],
}

impl OreStats {
    pub(super) fn update(&mut self, doc: &MapDocument, revision: u64, cells: &BTreeSet<Cell>) {
        let key = Some((doc.id, doc.edit_revision()));
        if self.document != key {
            self.map = amounts(doc.overlay_iter().map(|(_, id, data)| (id, data)));
            self.document = key;
        } else if self.selection_revision == revision {
            return;
        }
        self.selected = amounts(cells.iter().map(|&at| doc.overlay(at)));
        self.selection_revision = revision;
    }

    pub(super) fn show(&self, ui: &mut egui::Ui, prices: [i32; 4], has_selection: bool) {
        let values = |units: [i64; 4]| -> [i64; 4] {
            std::array::from_fn(|i| units[i] * i64::from(prices[i]))
        };
        if has_selection {
            let selected = values(self.selected);
            ui.strong(tr!(
                editing.selection_ore_value,
                value = selected.iter().sum::<i64>()
            ));
            if selected.iter().filter(|&&v| v != 0).count() > 1 {
                ui.horizontal_wrapped(|ui| {
                    let names = [
                        tr!(common.ore),
                        tr!(common.gems),
                        tr!(editing.ore_3),
                        tr!(editing.ore_4),
                    ];
                    for (kind, value) in names.into_iter().zip(selected) {
                        if value != 0 {
                            ui.small(tr!(editing.ore_type_value, kind = kind, value = value));
                        }
                    }
                });
            }
        }
        ui.small(tr!(
            editing.map_ore_value,
            value = values(self.map).iter().sum::<i64>()
        ));
    }
}

#[test]
fn ore_ranges_include_endpoints_and_exclude_other_overlays() {
    let edges = [102, 121, 27, 38, 127, 146, 147, 166];
    let others = [26, 39, 101, 122, 126, 167, 358, u16::MAX];
    let overlays = edges
        .into_iter()
        .zip(1..)
        .chain(others.into_iter().map(|id| (id, 255)))
        .chain([(102, 0), (27, 255)]);
    assert_eq!(amounts(overlays), [3, 262, 11, 15]);
}
