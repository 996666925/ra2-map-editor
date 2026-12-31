//! Document queries share the same paging rules for live and prepared scenes.
//! Terrain discovery has its own catalog and snapshot protocol.
use super::*;
use crate::editing::tunnel_edit;
use ra2_map_document::mission;
use ra2_map_mcp::domains::{EditorQuery, Query, TriggerList};

mod catalog;
mod mission_rows;
mod settings;

/// Count matching rows, but only build the JSON for rows on the requested page.
pub(super) struct Page {
    offset: usize,
    limit: usize,
    total: usize,
    items: Vec<Json>,
}

impl Page {
    fn new(offset: usize, limit: usize) -> Self {
        Self {
            offset,
            limit,
            total: 0,
            items: Vec::new(),
        }
    }

    pub(super) fn push(&mut self, render: impl FnOnce() -> Json) {
        if self.total >= self.offset && self.items.len() < self.limit {
            self.items.push(render());
        }
        self.total += 1;
    }

    /// Keep expensive conversions in `render`. An upstream `map` can run for skipped rows.
    pub(super) fn extend<I: IntoIterator>(
        &mut self,
        rows: I,
        mut render: impl FnMut(I::Item) -> Json,
    ) {
        let rows = rows.into_iter();
        let (lower, upper) = rows.size_hint();
        if upper == Some(lower) {
            // Sized ranges can skip both ends without scanning the rest of the list.
            let skip = self.offset.saturating_sub(self.total);
            let take = self.limit - self.items.len();
            if skip < lower && take > 0 {
                self.items.extend(rows.skip(skip).take(take).map(render));
            }
            self.total += lower;
        } else {
            // A filtered stream still has to be counted for an exact total.
            for row in rows {
                self.push(|| render(row));
            }
        }
    }

    fn next_offset(&self) -> Option<usize> {
        let end = self.offset.saturating_add(self.limit);
        (end < self.total).then_some(end)
    }
}

pub(super) fn run(document: &MapDocument, scene: &MapScene, request: &EditorQuery) -> Result<Json> {
    let mut page = Page::new(request.offset as usize, usize::from(request.limit));
    match &request.query {
        Query::SymmetryMapping {
            axis,
            offset,
            cells,
        } => {
            let mode = crate::editing::symmetry::mode(*axis);
            crate::editing::symmetry::check_offset(scene, mode, *offset)?;
            page.extend(cells, |&cell| {
                let target = document.check_cell(cell).ok().and_then(|_| {
                    crate::editing::symmetry::mirror_cell(scene, cell, mode, *offset)
                });
                json!({
                    "cell": cell, "target": target, "available": target.is_some(),
                    "on_axis": target == Some(cell), "axis": axis, "offset": offset,
                    "units": "logical_cells",
                })
            });
        }
        Query::Recoveries => bail!("Recovery listings require an application_context_id"),
        Query::Tunnels => page.extend(tunnel_edit::rows(document), |row| row.query_value(document)),
        Query::TunnelArtFamilies => page
            .extend(tunnel_edit::tunnel_art_families(scene), |family| {
                family.query_value()
            }),
        Query::RoomOptions => settings::room(&mut page, document),
        Query::MapUiTree => settings::ui_tree(&mut page, document),
        Query::MapUiArt => settings::ui_art(&mut page, scene),
        Query::MapUiGeometry { screen } => settings::ui_geometry(&mut page, document, *screen)?,
        Query::InformationFields => settings::information(&mut page, document),
        Query::Production => settings::production(&mut page, document, scene),
        Query::MapSettings => page.push(|| settings::map(document)),
        Query::BaseNodes { house } => mission_rows::base_nodes(&mut page, document, house)?,
        Query::ScriptOpcodes => page.extend(mission::schema::scripts::opcodes(), |op| {
            mission_rows::opcode(op, false)
        }),
        Query::MissionOpcodes { list } => {
            let events = matches!(list, TriggerList::Events);
            page.extend(mission::schema::opcodes(events), |op| {
                mission_rows::opcode(op, true)
            });
        }
        Query::ObjectTypes { section, filter } => {
            catalog::object_types(&mut page, scene, *section, filter.as_deref())
        }
        Query::ObjectProperties { object_id } => {
            catalog::properties(&mut page, document, scene, object_id)?
        }
        Query::Objects { section, type_id } => catalog::objects(
            &mut page,
            document,
            scene,
            section.as_deref(),
            type_id.as_deref(),
        ),
        Query::TerrainTemplates { tile_id, filter } => {
            catalog::templates(&mut page, scene, *tile_id, filter.as_deref())
        }
        Query::TerrainMaterials => catalog::materials(&mut page, scene),
        Query::TerrainCatalog { .. }
        | Query::TerrainDetails { .. }
        | Query::TerrainAtlas { .. } => {
            bail!("Terrain discovery uses the resource query path")
        }
        Query::OverlayTypes { filter } => {
            catalog::overlays(&mut page, document, scene, filter.as_deref())
        }
        Query::MissionDefinitions { category, filter } => {
            mission_rows::definitions(&mut page, document, scene, *category, filter.as_deref())
        }
        Query::MissionFields { category, id } => {
            mission_rows::fields(&mut page, document, *category, id)
        }
        Query::MissionReferences { category, id } => {
            mission_rows::references(&mut page, document, *category, id.as_deref())
        }
        Query::MissionDiagnostics => {
            let issues = mission::diagnostics(document, Some(&scene.mission_definitions));
            page.extend(issues, domains::diagnostic_row);
        }
        Query::TriggerColors => page.extend(
            mission::markers::MarkerColor::ALL,
            |color| json!({"color": color.name(), "rgb": color.rgb()}),
        ),
        Query::TriggerMarkers { trigger } => {
            mission_rows::markers(&mut page, document, trigger.as_deref())
        }
        Query::MissionPackageExport { trigger } => {
            mission_reuse::export(&mut page, document, trigger)?
        }
        Query::MissionPackagePreview {
            package_base64,
            remaps,
        } => {
            mission_reuse::preview(&mut page, document, scene, package_base64, remaps)?;
        }
        Query::MissionTemplatePreview { .. } => {
            bail!("Template reference requires the application library resolver")
        }
        Query::IniSections => page.extend(
            document.ini_section_names(),
            |section| json!({"section": section}),
        ),
        Query::IniFields { section } => settings::ini_fields(&mut page, document, section),
        Query::IniEntries { section } => settings::ini_entries(&mut page, document, section),
    }

    let mut result = json!({
        "total": page.total,
        "next_offset": page.next_offset(),
        "candidate": request.candidate,
        "resource_revision": scene.revision.id(),
    });
    result["items"] = Json::Array(page.items);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_requested_rows_are_rendered_across_sized_and_filtered_sources() {
        let mut page = Page::new(4, 3);
        let mut rendered = Vec::new();
        let mut render = |i| {
            rendered.push(i);
            json!(i)
        };
        page.extend(0..2, &mut render);
        page.extend((2..10).filter(|i| i % 2 == 0), &mut render);
        page.extend(10..10_000, &mut render);
        page.push(|| panic!("past requested page"));
        assert_eq!(rendered, [6, 8, 10]);
        assert_eq!(page.items, [json!(6), json!(8), json!(10)]);
        assert_eq!(page.total, 9997);
        assert_eq!(page.next_offset(), Some(7));
    }

    #[test]
    fn sized_sources_render_only_the_requested_rows_after_a_large_offset() {
        let mut page = Page::new(90_000, 2);
        page.extend(0..100_000, |index| {
            assert!((90_000..90_002).contains(&index));
            json!(index)
        });
        assert_eq!(page.items, [json!(90_000), json!(90_001)]);
        assert_eq!(page.total, 100_000);
    }
}
