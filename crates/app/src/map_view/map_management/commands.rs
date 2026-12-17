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
            "Open an idle composition workspace first"
        );
        let mut workspace = self
            .workspace
            .as_ref()
            .context("No composition workspace")?
            .fork();
        let mut selected = self.selected;
        let mut changed = false;
        for command in commands {
            match command {
                LayerCommand::Select(index) => {
                    ensure!(
                        *index < workspace.pieces.len(),
                        "Layer index does not exist"
                    );
                    selected = *index;
                }
                LayerCommand::Offset { index, value } => {
                    ensure!(
                        value.iter().all(|v| (-1024..=1024).contains(v)),
                        "Layer offset must be within -1024..1024"
                    );
                    let piece = workspace
                        .pieces
                        .get_mut(*index)
                        .context("Layer index does not exist")?;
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
                        "Layer name must contain 1..120 printable characters"
                    );
                    let piece = workspace
                        .pieces
                        .get_mut(*index)
                        .context("Layer index does not exist")?;
                    if piece.name != *name {
                        piece.name = name.clone();
                        changed = true;
                    }
                }
                LayerCommand::Remove(index) => {
                    ensure!(
                        *index > 0 && *index < workspace.pieces.len(),
                        "Cannot remove base layer or a missing layer"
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
                        "Reorder must keep the base layer first"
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
