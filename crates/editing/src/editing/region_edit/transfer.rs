//! Document transactions for cutting, pasting, and moving selected regions.
use super::{MapScene, clear_tile};
use crate::document::{Cell, MapDocument};
use anyhow::Result;
use ra2_map_document::region::{self, Clipboard};
use ra2_map_scene::{placement, terrain_tools};
use std::collections::BTreeSet;

pub(crate) struct Options {
    pub(crate) auto_lat: bool,
    pub(crate) auto_walls: bool,
    pub(crate) allow_overlap: bool,
}

pub(crate) struct PasteResult {
    pub(crate) touched: BTreeSet<Cell>,
    pub(crate) cells: BTreeSet<Cell>,
}

/// Clear the captured selection and repair dependent terrain in one document
/// transaction. The caller owns symmetry scheduling and history publication.
pub(crate) fn cut(
    document: &mut MapDocument,
    scene: &MapScene,
    clipboard: &Clipboard,
    selected: &BTreeSet<Cell>,
    options: &Options,
) -> Result<()> {
    let mut wall_cells = selected.clone();
    if options.auto_walls {
        for (_, record) in clipboard
            .records
            .iter()
            .filter(|(_, record)| record.section == "Structures")
        {
            wall_cells.extend(placement::footprint(scene, record)?);
        }
    }
    let clear = clear_tile(scene);
    document.atomic(|document| {
        region::clear(document, clipboard, clear)?;
        if clipboard.layers.terrain && options.auto_lat {
            terrain_tools::recalculate(document, scene, selected)?;
        }
        if (clipboard.layers.overlays || clipboard.layers.includes("Structures"))
            && options.auto_walls
        {
            terrain_tools::connect_walls(document, scene, &wall_cells)?;
        }
        Ok(())
    })
}

/// Validate and apply one paste/move as a single atomic edit, including the
/// occupied footprints required by automatic LAT and wall reconnection.
pub(crate) fn paste(
    document: &mut MapDocument,
    scene: &MapScene,
    clipboard: &Clipboard,
    anchor: Cell,
    moving: bool,
    options: &Options,
) -> Result<PasteResult> {
    let plan = clipboard.plan(document, anchor)?;
    paste_plan(document, scene, clipboard, &plan, moving, options)
}

/// Publish an already mapped region with the same placement, reference and repair rules.
pub(crate) fn paste_plan(
    document: &mut MapDocument,
    scene: &MapScene,
    clipboard: &Clipboard,
    plan: &region::PastePlan,
    moving: bool,
    options: &Options,
) -> Result<PasteResult> {
    let ignored = if moving {
        clipboard.records.iter().map(|(id, _)| *id).collect()
    } else {
        BTreeSet::new()
    };
    let records: Vec<_> = plan
        .records
        .iter()
        .map(|(_, record)| record.clone())
        .collect();
    let ground = plan
        .cells
        .iter()
        .filter_map(|cell| cell.terrain.map(|terrain| (cell.at, terrain)))
        .collect();
    placement::validate(
        document,
        scene,
        &records,
        &ignored,
        options.allow_overlap,
        &ground,
    )?;

    let cells: BTreeSet<_> = plan.cells.iter().map(|cell| cell.at).collect();
    let mut touched = cells.clone();
    if moving {
        touched.extend(clipboard.cells.iter().map(|cell| cell.at));
    }
    if options.auto_walls {
        for (_, record) in clipboard
            .records
            .iter()
            .chain(&plan.records)
            .filter(|(_, record)| record.section == "Structures")
        {
            touched.extend(placement::footprint(scene, record)?);
        }
    }

    let clear = clear_tile(scene);
    document.atomic(|document| {
        if moving {
            region::clear(document, clipboard, clear)?;
        }
        plan.apply(document, !moving)?;
        if clipboard.layers.terrain && options.auto_lat {
            terrain_tools::recalculate(document, scene, &touched)?;
        }
        if (clipboard.layers.overlays || clipboard.layers.includes("Structures"))
            && options.auto_walls
        {
            terrain_tools::connect_walls(document, scene, &touched)?;
        }
        Ok(())
    })?;

    Ok(PasteResult { touched, cells })
}
