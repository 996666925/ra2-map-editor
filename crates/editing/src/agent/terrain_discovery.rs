//! Resource queries have their own paging, separate from document row queries.
use super::*;
use ra2_map_mcp::domains::{EditorQuery, Query};
use ra2_map_scene::terrain_catalog::{self, AtlasSnapshot, CatalogOptions};

fn key(value: &impl serde::Serialize) -> String {
    serde_json::to_value(value)
        .unwrap()
        .as_str()
        .unwrap()
        .to_owned()
}
pub(super) fn query(scene: &MapScene, request: &EditorQuery) -> Option<Result<Json>> {
    match &request.query {
        Query::TerrainCatalog { view, category, group_id, for_operation, filter, catalog_ref } => {
            let view=key(view);
            let category=category.as_ref().map(key);
            let operation=for_operation.as_ref().map(key);
            Some(terrain_catalog::catalog(scene,CatalogOptions {
                view:&view,category:category.as_deref(),group_id:*group_id,for_operation:operation.as_deref(),
                filter:filter.as_deref(),expected_catalog:catalog_ref.as_deref(),offset:request.offset as usize,limit:usize::from(request.limit),
            }))
        },
        Query::TerrainDetails {reference} => Some(terrain_catalog::details(scene,reference).map(|details| {
            json!({"items":[details],"total":1,"next_offset":null,"catalog_ref":terrain_catalog::catalog_ref(scene),"resource_revision":scene.revision.id()})
        })),
        Query::TerrainAtlas {..} => Some(Err(anyhow::anyhow!("Use the editor_terrain_atlas image RPC for terrain_atlas"))),
        _=>None,
    }
}
impl Agent {
    /// Authenticate a resource read exactly like a normal candidate query.
    pub fn terrain_atlas(
        &self,
        client: &str,
        request: &EditorQuery,
        editor: &Editor,
        scene: &MapScene,
    ) -> Result<AtlasSnapshot> {
        self.context(client, &request.context_id, doc(editor)?, scene)?;
        if let Some(candidate) = &request.candidate {
            ensure!(candidate.generation == 1, "Candidate generation mismatch");
            ensure!(
                self.candidate_current(client, &candidate.plan_id, editor.document(), Some(scene)),
                "Candidate is stale, committed or discarded"
            );
        }
        let Query::TerrainAtlas { references, mode } = &request.query else {
            bail!("Expected terrain_atlas query")
        };
        AtlasSnapshot::capture_mode(
            scene,
            references,
            matches!(mode, ra2_map_mcp::domains::TerrainAtlasMode::Geometry),
        )
    }
}
