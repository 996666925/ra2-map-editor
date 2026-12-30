//! The actual GUI recipe draft, independent of the active map and its history.
use super::*;
use anyhow::{Context as _, ensure};
use ra2_map_document::random_map::RandomMapOptions;
use ra2_map_mcp::contracts::*;
use std::collections::VecDeque;
use vera20k_core::map::rmg::extras::Extra;

struct Context {
    id: String,
    client: String,
    revision: u64,
}
#[derive(Default)]
pub(super) struct RandomDrafts {
    contexts: VecDeque<Context>,
    observed: Option<Value>,
    revision: u64,
}

/// Return every GUI option, including dormant values whose controls are disabled.
fn recipe(options: &RandomMapOptions) -> Value {
    let t = &options.terrain;
    let environment = ["temperate", "snow", "urban", "desert", "newurban"]
        .get(t.theater as usize)
        .copied();
    let landscape = [
        "archipelago",
        "continent",
        "islands",
        "inland_lakes",
        "mountainous",
    ]
    .get(t.map_type as usize)
    .copied();
    json!({"title":options.title,"environment":environment,"landscape":landscape,
        "width_size":t.width,"height_size":t.height,"players":t.num_players,"seed":t.seed,
        "ore":options.ore,"gems":options.gems,"tech_buildings":options.tech_buildings,
        "default_lighting":options.use_default_lighting,"time":t.time,
        "parameters":{"water":t.water_amount,"ruggedness":t.ruggedness,
            "vegetation":t.vegetation,"accessibility":t.accessibility,"region_size":t.region_size,
            "tiberium":t.tiberium,"tiberium_layout":t.tiberium_layout,"urban_presence":t.urban_presence,
            "urban_enabled":t.urban_enabled,"urban_areas":t.urban_areas,"fair_starts":t.fair_starts,
            "resources":t.resources,"tech_building_amount":t.tech_building_amount,
            "derelict_amount":t.derelict_amount,"damage_amount":t.damage_amount,
            "civilian_amount":t.civilian_amount,"animal_amount":t.animal_amount,"wild_amount":t.wild_amount},
        "extras":{"ore_variant":t.extras.get(Extra::OreVariant),"town_variant":t.extras.get(Extra::TownVariant),
            "town_style":t.extras.get(Extra::TownStyle),
            "mood":t.extras.get(Extra::Mood),"ruins":t.extras.get(Extra::Ruins),
            "countryside":t.extras.get(Extra::Countryside),"landmark":t.extras.get(Extra::Landmark)!=0,
            "fences":t.extras.get(Extra::Fences)!=0,"centre_gems":t.extras.get(Extra::CentreGems),
            "fair_tech":t.extras.get(Extra::FairTech)!=0,"roads":t.extras.get(Extra::Roads)!=0,
            "base_room":t.extras.get(Extra::BaseRoom)!=0,"sea_access":t.extras.get(Extra::SeaAccess)!=0}})
}

/// Both explicit generation and draft patches use the same semantic parameter mapping.
pub(super) fn parameters(options: &mut RandomMapOptions, p: RandomParameters) {
    let t = &mut options.terrain;
    macro_rules! number {
        ($field:ident,$value:ident) => {
            if let Some(value) = p.$value {
                t.$field = i32::from(value);
            }
        };
    }
    number!(water_amount, water);
    number!(ruggedness, ruggedness);
    number!(vegetation, vegetation);
    number!(accessibility, accessibility);
    number!(region_size, region_size);
    number!(tiberium, tiberium);
    number!(tiberium_layout, tiberium_layout);
    number!(urban_presence, urban_presence);
    number!(resources, resources);
    number!(tech_building_amount, tech_building_amount);
    number!(derelict_amount, derelict_amount);
    number!(damage_amount, damage_amount);
    number!(civilian_amount, civilian_amount);
    number!(animal_amount, animal_amount);
    number!(wild_amount, wild_amount);
    if let Some(v) = p.urban_enabled {
        t.urban_enabled = v;
    }
    if let Some(v) = p.urban_areas {
        t.urban_areas = v;
    }
    if let Some(v) = p.fair_starts {
        t.fair_starts = v;
    }
}

impl RandomDrafts {
    pub(super) fn observe(&mut self, view: &MapView) {
        let current = recipe(&view.workbench.random_options);
        if self.observed.as_ref() != Some(&current) {
            self.observed = Some(current);
            self.revision = self.revision.wrapping_add(1);
        }
    }
    fn capture(&mut self, client: &str, view: &MapView) -> Value {
        self.observe(view);
        let id = identity("random-draft-context");
        if self.contexts.len() >= 48 {
            self.contexts.pop_front();
        }
        self.contexts.push_back(Context {
            id: id.clone(),
            client: client.into(),
            revision: self.revision,
        });
        let options = &view.workbench.random_options;
        let t = &options.terrain;
        let (width, height) = options.dimensions();
        let validation = options.validate().err().map(|e| format!("{e:#}"));
        json!({"draft_context_id":id,"kind":"random_map_draft","draft_revision":self.revision.to_string(),
            "options":self.observed,"dimensions":[width,height],"valid":validation.is_none(),
            "validation_error":validation,"dialog_open":view.workbench.random_map,
            "applicability":{"water":t.map_type!=0,"accessibility":matches!(t.map_type,3|4),
                "region_size":matches!(t.map_type,3|4),"tiberium":options.ore,"tiberium_layout":options.ore,
                "gems":options.ore,"tech_building_amount":options.tech_buildings,
                "ore_variant":options.ore,"centre_gems":options.ore,"fair_tech":options.tech_buildings,
                "town_style":t.urban_enabled && t.urban_presence > 0,
                "town_variant":t.urban_enabled && t.urban_presence > 0,
                "urban_presence":t.urban_enabled,"time":!options.use_default_lighting && !options.has_mood()},
            "effect":"random_map_draft_only","undo_policy":"no_map_history",
            "next":{"edit_tool":"editor_random_edit","generate_tool":"document_edit",
                "generate_operation":"new_random","options_source":"options",
                "generation_context":"capture application_context_id using editor_get_state before generation"}})
    }
    pub(super) fn handle(&mut self, call: &Call, view: &mut MapView) -> Result<Value> {
        ra2_map_mcp::tools::validate(&call.tool, &call.arguments)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        self.observe(view);
        if call.tool == "editor_random_state" {
            return Ok(self.capture(&call.client, view));
        }
        ensure!(
            call.tool == "editor_random_edit",
            "Unknown random draft command"
        );
        let request: RandomDraftEdit = serde_json::from_value(call.arguments.clone())?;
        let baseline=self.contexts.iter().find(|c|c.id==request.context_id&&c.client==call.client)
            .context("Random draft context expired or belongs to another client; read editor_random_state")?;
        ensure!(
            baseline.revision == self.revision,
            "Random map draft changed; read editor_random_state before a NEW operation. RETRY original arguments unchanged"
        );
        let before = self.observed.clone();
        let mut next = view.workbench.random_options.clone();
        for operation in request.operations {
            match operation {
                RandomDraftOperation::Replace { options } => {
                    next = documents::random_options(options)?
                }
                RandomDraftOperation::Parameters { parameters: p } => parameters(&mut next, p),
                RandomDraftOperation::Recommend { landscape } => {
                    if let Some(landscape) = landscape {
                        next.terrain.map_type = match landscape {
                            RandomLandscape::Archipelago => 0,
                            RandomLandscape::Continent => 1,
                            RandomLandscape::Islands => 2,
                            RandomLandscape::InlandLakes => 3,
                            RandomLandscape::Mountainous => 4,
                        };
                    }
                    next.recommend_landscape();
                }
                RandomDraftOperation::FreshSeed => next.refresh_seed(),
            }
        }
        next.validate()?;
        let changed = Some(recipe(&next)) != before;
        // No GUI dialog or map loader is opened. The actual GUI reads this same draft.
        view.workbench.random_options = next;
        Ok(
            json!({"applied":true,"changed":changed,"effect":"random_map_draft_only",
            "undo_policy":"no_map_history","context":self.capture(&call.client,view)}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn call(tool: &str, args: Value) -> Call {
        Call {
            client: "random-draft-test".into(),
            tool: tool.into(),
            arguments: args,
        }
    }
    #[test]
    fn random_draft_round_trips_all_options_and_patches_without_resetting_other_values() {
        let mut options = RandomMapOptions::default();
        options.terrain.extras.set(Extra::SeaAccess, 1);
        options.terrain.extras.set(Extra::TownStyle, 1);
        options.terrain.extras.set(Extra::OreVariant, 9);
        options.terrain.time = 3;
        options.use_default_lighting = false;
        let recipe = recipe(&options);
        let copy =
            documents::random_options(serde_json::from_value(recipe.clone()).unwrap()).unwrap();
        assert_eq!(copy.terrain.extras.get(Extra::TownStyle), 1);
        assert_eq!(super::recipe(&copy), recipe);
        let mut patched = copy;
        parameters(
            &mut patched,
            serde_json::from_value(json!({"vegetation":17,"urban_enabled":false})).unwrap(),
        );
        let mut expected = recipe;
        expected["parameters"]["vegetation"] = json!(17);
        expected["parameters"]["urban_enabled"] = json!(false);
        assert_eq!(super::recipe(&patched), expected);
    }
    #[test]
    fn random_draft_is_no_map_atomic_client_bound_detects_gui_changes_and_has_no_map_history() {
        let (mut view, root) = crate::test_support::map_view();
        view.editor.replace_document_for_test(None);
        view.scene = None;
        assert!(view.editor.document().is_none());
        let mut drafts = RandomDrafts::default();
        let original = drafts
            .handle(&call("editor_random_state", json!({})), &mut view)
            .unwrap();
        let edit = |context: &Value, ops: Value| {
            call(
                "editor_random_edit",
                json!({"context_id":context,"request_id":identity("random-test"),"operations":ops}),
            )
        };
        let mut foreign = edit(&original["draft_context_id"], json!([{"op":"fresh_seed"}]));
        foreign.client = "foreign".into();
        assert!(drafts.handle(&foreign, &mut view).is_err());
        let updated = drafts
            .handle(
                &edit(
                    &original["draft_context_id"],
                    json!([
                        {"op":"parameters","parameters":{"vegetation":11,"water":99}},
                        {"op":"recommend","landscape":"mountainous"},{"op":"fresh_seed"}
                    ]),
                ),
                &mut view,
            )
            .unwrap();
        let options = &updated["context"]["options"];
        assert_eq!(options["parameters"]["water"], 10);
        assert_eq!(options["parameters"]["ruggedness"], 70);
        assert_eq!(options["parameters"]["vegetation"], 11);
        assert_ne!(options["seed"], original["options"]["seed"]);
        assert!(view.editor.document().is_none());
        assert!(!view.workbench.random_map);
        assert!(
            drafts
                .handle(
                    &edit(&original["draft_context_id"], json!([{"op":"fresh_seed"}])),
                    &mut view
                )
                .is_err()
        );
        let mut bad_options = options.clone();
        bad_options["title"] = json!("");
        assert!(
            drafts
                .handle(
                    &edit(
                        &updated["context"]["draft_context_id"],
                        json!([
                            {"op":"fresh_seed"},{"op":"replace","options":bad_options}
                        ])
                    ),
                    &mut view
                )
                .is_err()
        );
        assert_eq!(recipe(&view.workbench.random_options), *options);
        view.workbench.random_options.terrain.vegetation = 38;
        drafts.observe(&view);
        view.workbench.random_options.terrain.vegetation = 11;
        assert!(
            drafts
                .handle(
                    &edit(
                        &updated["context"]["draft_context_id"],
                        json!([{"op":"fresh_seed"}])
                    ),
                    &mut view
                )
                .is_err()
        );
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }
}
