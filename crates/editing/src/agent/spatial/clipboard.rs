use super::*;
use ra2_map_document::region::Clipboard;
use std::sync::Arc;

/// The retained candidate contains exact changes, so applying it never reads a
/// later GUI clipboard. Identity validation happens before the scratch edit.
pub(in crate::agent) fn freeze_clipboard(
    editor: &Editor,
    operations: &[RegionOperation],
) -> Result<Option<Arc<Clipboard>>> {
    let requested: Vec<_> = operations
        .iter()
        .filter_map(|op| match op {
            RegionOperation::Paste { content_id, .. } => Some(content_id),
            _ => None,
        })
        .collect();
    if requested.is_empty() {
        return Ok(None);
    }
    let clipboard = editor
        .region_clipboard()
        .context("Copy or import a region first")?;
    let summary = editor.region_clipboard_summary();
    let actual = summary["content_id"]
        .as_str()
        .context("Clipboard identity is missing")?;
    ensure!(
        requested.iter().all(|id| id.as_str() == actual),
        "Clipboard changed; read editor_map_view_state.clipboard and use its current content_id"
    );
    Editor::validate_agent_clipboard_budget(&clipboard)?;
    Ok(Some(clipboard))
}
