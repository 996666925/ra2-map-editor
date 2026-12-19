use crate::i18n::tr;
use crate::{
    document::{Cell, MapDocument},
    map::MapScene,
};
use ra2_map_scene::{
    cliff_tools::PlateauPlan,
    road_tools::{self, RoadStyle},
};
use std::sync::Arc;

#[derive(Clone, PartialEq, Eq)]
struct Key {
    language: crate::i18n::Language,
    document: u64,
    palette: usize,
    state: u64,
    style: RoadStyle,
}

#[derive(Clone)]
struct Candidate {
    route: road_tools::RoadRoute,
    plan: Arc<PlateauPlan>,
}

type ResultCandidate = std::result::Result<Candidate, String>;

/// Keeps confirmed route legs and the current hover candidate together so
/// invalid previews can still display the last route that was accepted.
#[derive(Clone, Default)]
pub(super) struct Draft {
    key: Option<Key>,
    // One checkpoint per placed endpoint after the start, including invalid
    // ones. A later segment can finish a pending connection (e.g. off a slope).
    confirmed: Vec<ResultCandidate>,
    hover: Option<(Cell, ResultCandidate)>,
}

impl Draft {
    pub(super) fn accepted_centerline(&self) -> Option<&[Cell]> {
        self.last_valid()
            .map(|(_, candidate)| candidate.route.centerline())
    }

    fn last_valid(&self) -> Option<(usize, &Candidate)> {
        self.confirmed
            .iter()
            .enumerate()
            .rev()
            .find_map(|(index, result)| result.as_ref().ok().map(|plan| (index + 2, plan)))
    }

    pub(super) fn last_valid_plan(&self) -> Option<Arc<PlateauPlan>> {
        self.last_valid()
            .map(|(_, candidate)| Arc::clone(&candidate.plan))
    }

    pub(super) fn truncate(&mut self, vertices: usize) {
        self.confirmed.truncate(vertices.saturating_sub(1));
        self.hover = None;
    }

    fn candidate(
        &self,
        doc: &MapDocument,
        scene: &MapScene,
        vertices: &[Cell],
        end: Cell,
        style: RoadStyle,
        mirror: road_tools::RoadMirror<'_>,
    ) -> ResultCandidate {
        let (resolved, previous) = self.last_valid().unzip();
        let mut ends = vertices[resolved.unwrap_or(0)..].to_vec();
        ends.push(end);
        let (route, plan) = match previous {
            Some(previous) => previous.route.extend_with_mirror(doc, scene, &ends, mirror),
            None => road_tools::plan_route_with_mirror(doc, scene, &ends, style, mirror),
        }
        .map_err(|error| format!("{error:#}"))?;
        Ok(Candidate {
            route,
            plan: Arc::new(plan),
        })
    }

    pub(super) fn generate(
        &mut self,
        doc: &MapDocument,
        scene: &MapScene,
        vertices: &[Cell],
        end: Cell,
        style: RoadStyle,
        mirror: road_tools::RoadMirror<'_>,
    ) -> std::result::Result<Arc<PlateauPlan>, String> {
        let key = Key {
            language: crate::i18n::selected_language(),
            document: doc.id,
            palette: Arc::as_ptr(&scene.palette) as usize,
            state: doc.edit_revision(),
            style,
        };
        if self.key.as_ref() != Some(&key) {
            *self = Self {
                key: Some(key),
                ..Self::default()
            };
        }
        while self.confirmed.len() + 1 < vertices.len() {
            let index = self.confirmed.len() + 1;
            let placed = vertices[index];
            let result = self
                .hover
                .take()
                .filter(|(at, _)| *at == placed)
                .map_or_else(
                    || self.candidate(doc, scene, &vertices[..index], placed, style, mirror),
                    |(_, result)| result,
                );
            self.confirmed.push(result);
        }
        let result = if vertices.last() == Some(&end) {
            self.confirmed
                .last()
                .ok_or_else(|| tr!(terrain.road_route_needs_least_two_distinct).to_owned())?
        } else {
            if self.hover.as_ref().is_none_or(|(at, _)| *at != end) {
                self.hover = Some((
                    end,
                    self.candidate(doc, scene, vertices, end, style, mirror),
                ));
            }
            &self.hover.as_ref().unwrap().1
        };
        result
            .as_ref()
            .map(|candidate| Arc::clone(&candidate.plan))
            .map_err(Clone::clone)
    }
}
