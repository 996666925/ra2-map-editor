//! Atomic draft operations shared by the panel, canvas and Agent entry.
use super::*;
use anyhow::ensure;

#[derive(Clone, Debug)]
pub(super) enum LayerCommand {
    Select(usize),
    Offset { index: usize, value: [i32; 2] },
    Rename { index: usize, name: String },
    Remove(usize),
    Reorder { index: usize, to: usize },
}

impl MapManagement {
    pub(super) fn layer_commands(&mut self, commands: &[LayerCommand]) -> Result<()> {
        ensure!(
            self.open && !self.apply_requested,
            tr!(map.open_multiple_maps_wait_any_active)
        );
        let mut workspace = self
            .workspace
            .as_ref()
            .context(tr!(map.multiple_maps_not_open))?
            .fork();
        let mut selected = self.selected;
        let mut changed = false;
        for command in commands {
            match command {
                LayerCommand::Select(index) => {
                    ensure!(
                        *index < workspace.pieces.len(),
                        tr!(map.specified_layer_does_not_exist)
                    );
                    selected = *index;
                }
                LayerCommand::Offset { index, value } => {
                    ensure!(
                        value.iter().all(|v| (-1024..=1024).contains(v)),
                        tr!(map.layer_offsets_between_1024_1024)
                    );
                    let piece = workspace
                        .pieces
                        .get_mut(*index)
                        .context(tr!(map.specified_layer_does_not_exist))?;
                    if piece.offset != *value {
                        piece.offset = *value;
                        changed = true;
                    }
                }
                LayerCommand::Rename { index, name } => {
                    ensure!(
                        (1..=120).contains(&name.chars().count())
                            && !name.trim().is_empty()
                            && name.chars().all(|c| !c.is_control()),
                        tr!(map.layer_names_contain_1_120_printable)
                    );
                    let piece = workspace
                        .pieces
                        .get_mut(*index)
                        .context(tr!(map.specified_layer_does_not_exist))?;
                    if piece.name != *name {
                        piece.name = name.clone();
                        changed = true;
                    }
                }
                LayerCommand::Remove(index) => {
                    ensure!(
                        *index > 0 && *index < workspace.pieces.len(),
                        tr!(map.cannot_remove_base_map_missing_layer)
                    );
                    workspace.pieces.remove(*index);
                    selected = if selected > *index {
                        selected - 1
                    } else {
                        selected.min(workspace.pieces.len() - 1)
                    };
                    changed = true;
                }
                LayerCommand::Reorder { index, to } => {
                    ensure!(
                        *index > 0
                            && *to > 0
                            && *index < workspace.pieces.len()
                            && *to < workspace.pieces.len(),
                        tr!(map.base_map_stay_first_reordering_layers)
                    );
                    if index != to {
                        let piece = workspace.pieces.remove(*index);
                        workspace.pieces.insert(*to, piece);
                        selected = if selected == *index {
                            *to
                        } else if *index < selected && selected <= *to {
                            selected - 1
                        } else if *to <= selected && selected < *index {
                            selected + 1
                        } else {
                            selected
                        };
                        changed = true;
                    }
                }
            }
        }
        if changed {
            self.workspace = Some(workspace);
            self.changed();
        }
        self.selected = selected;
        Ok(())
    }
}
