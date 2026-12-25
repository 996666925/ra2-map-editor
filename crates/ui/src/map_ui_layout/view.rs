//! Shared presentation controls for GUI canvas and external Agents.
use super::*;
use serde::{Deserialize, Serialize};

pub(super) const DESIGN_VIEW: &str = "map-interface-design-view";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Configuration {
    pub screen: [u32; 2],
    pub zoom: f32,
    pub pan_points: [f32; 2],
    pub preview_only: bool,
    pub grid: bool,
    pub snap: bool,
    pub grid_step: u32,
}
impl Configuration {
    /// Only the interactive preview temporarily borrows the design viewport.
    /// Explicit configurations from external clients retain their supplied view.
    pub fn set_preview(&mut self, ctx: &egui::Context, preview: bool) {
        if self.preview_only == preview {
            return;
        }
        let id = egui::Id::unique(DESIGN_VIEW);
        if preview {
            ctx.data_mut(|data| data.insert_temp(id, self.clone()));
            self.fit();
        } else if let Some(design) = ctx.data(|data| data.get_temp::<Self>(id)) {
            *self = design;
        }
        self.preview_only = preview;
    }

    pub fn read(ctx: &egui::Context) -> Self {
        let size = canvas::screen_size(ctx);
        let actual = ctx
            .data(|d| d.get_temp::<egui::Vec2>(egui::Id::unique(PREVIEW_PAN_ID)))
            .unwrap_or_default();
        let last_actual = ctx
            .data(|d| d.get_temp::<egui::Vec2>(egui::Id::unique("map-interface-last-actual-pan")));
        let requested =
            ctx.data(|d| d.get_temp::<egui::Vec2>(egui::Id::unique("map-interface-requested-pan")));
        // Legacy GUI controls and pointer tests can publish the actual pan directly.
        // Only passive clamps matching our last painted observation retain a request.
        let pan = if last_actual.is_some_and(|last| last != actual) {
            actual
        } else {
            requested.unwrap_or(actual)
        };
        Self {
            screen: [size.x as u32, size.y as u32],
            zoom: ctx
                .data(|d| d.get_temp::<f32>(egui::Id::unique(PREVIEW_ZOOM_ID)))
                .unwrap_or(1.)
                .clamp(0.1, 16.),
            pan_points: [pan.x, pan.y],
            preview_only: ctx
                .data(|d| d.get_temp::<bool>(egui::Id::unique(canvas::PREVIEW_ONLY_ID)))
                .unwrap_or(false),
            grid: ctx
                .data(|d| d.get_temp::<bool>(egui::Id::unique(PREVIEW_GRID_ID)))
                .unwrap_or(true),
            snap: ctx
                .data(|d| d.get_temp::<bool>(egui::Id::unique(PREVIEW_SNAP_ID)))
                .unwrap_or(true),
            grid_step: [4, 8, 16][ctx
                .data(|d| d.get_temp::<usize>(egui::Id::unique(PREVIEW_GRID_STEP_ID)))
                .unwrap_or(1)
                .min(2)],
        }
    }
    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            (320..=7680).contains(&self.screen[0]) && (200..=4320).contains(&self.screen[1]),
            "UI preview screen must be 320..7680 by 200..4320"
        );
        anyhow::ensure!(
            self.zoom.is_finite() && (0.1..=16.).contains(&self.zoom),
            "UI preview zoom must be 0.1..16"
        );
        anyhow::ensure!(
            self.pan_points
                .iter()
                .all(|v| v.is_finite() && v.abs() <= 1_000_000.),
            "UI preview pan must be finite within +/-1000000 points"
        );
        anyhow::ensure!(
            [4, 8, 16].contains(&self.grid_step),
            "UI preview grid_step must be 4,8 or16"
        );
        Ok(())
    }
    pub fn publish(&self, ctx: &egui::Context) -> anyhow::Result<()> {
        self.validate()?;
        let changed = Self::read(ctx) != *self;
        let preset = canvas::PRESETS
            .iter()
            .position(|&(w, h, _)| [w as u32, h as u32] == self.screen)
            .unwrap_or(canvas::PRESETS.len());
        ctx.data_mut(|d| {
            if !self.preview_only {
                d.remove::<Self>(egui::Id::unique(DESIGN_VIEW));
            }
            d.insert_temp(egui::Id::unique(PREVIEW_SIZE_ID), preset);
            d.insert_temp(
                egui::Id::unique(canvas::CUSTOM_SIZE_ID),
                egui::vec2(self.screen[0] as f32, self.screen[1] as f32),
            );
            d.insert_temp(egui::Id::unique(PREVIEW_ZOOM_ID), self.zoom);
            d.insert_temp(
                egui::Id::unique(PREVIEW_PAN_ID),
                egui::vec2(self.pan_points[0], self.pan_points[1]),
            );
            d.insert_temp(
                egui::Id::unique("map-interface-requested-pan"),
                egui::vec2(self.pan_points[0], self.pan_points[1]),
            );
            d.insert_temp(egui::Id::unique(canvas::PREVIEW_ONLY_ID), self.preview_only);
            d.insert_temp(egui::Id::unique(PREVIEW_GRID_ID), self.grid);
            d.insert_temp(egui::Id::unique(PREVIEW_SNAP_ID), self.snap);
            d.insert_temp(
                egui::Id::unique(PREVIEW_GRID_STEP_ID),
                [4, 8, 16]
                    .iter()
                    .position(|v| *v == self.grid_step)
                    .unwrap(),
            );
        });
        if changed {
            ctx.request_repaint();
        }
        Ok(())
    }
    pub fn fit(&mut self) {
        self.zoom = 1.;
        self.pan_points = [0., 0.];
    }
}
pub fn selected(ctx: &egui::Context, draft: &Draft) -> Option<String> {
    selected_part(ctx)
        .and_then(|i| draft.parts.get(i))
        .map(|p| p.name.clone())
}
pub fn select(ctx: &egui::Context, draft: &Draft, name: Option<&str>) -> anyhow::Result<()> {
    let index = name.map(|name| draft.component_index(name)).transpose()?;
    set_selected_part(ctx, index);
    ctx.request_repaint();
    Ok(())
}

/// All selected component names, with the primary selection last.
pub fn selected_components(ctx: &egui::Context, draft: &Draft) -> Vec<String> {
    editing::indices(ctx, draft)
        .iter()
        .map(|index| draft.parts[*index].name.clone())
        .collect()
}

pub fn select_components(
    ctx: &egui::Context,
    draft: &Draft,
    names: &[String],
) -> anyhow::Result<()> {
    let indices = names
        .iter()
        .map(|name| draft.component_index(name))
        .collect::<anyhow::Result<Vec<_>>>()?;
    editing::select(ctx, draft, &indices);
    ctx.request_repaint();
    Ok(())
}

/// Layout measurements from the same frozen art and fallback text model as the canvas.
/// These exclude selection handles and the proxy box used to pick an empty component.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ComponentGeometry {
    pub name: String,
    pub parent: Option<String>,
    pub natural_size: [i32; 2],
    pub size: [i32; 2],
    pub layout_rect: [i32; 4],
    pub art_status: &'static str,
    pub art_pending: usize,
    pub art_unavailable: usize,
    pub units: &'static str,
    pub measurement: &'static str,
    pub engine_text_metrics: bool,
}

pub fn selected_geometry(
    ctx: &egui::Context,
    draft: &Draft,
    resources: Option<&ra2_map_assets::mission_resources::MissionResources>,
) -> anyhow::Result<Option<ComponentGeometry>> {
    let Some(index) = selected_part(ctx).filter(|index| *index < draft.parts.len()) else {
        return Ok(None);
    };
    let configuration = Configuration::read(ctx);
    configuration.validate()?;
    let art = PreviewArt::read(ctx, draft, resources);
    component_geometry(draft, index, &configuration, &art).map(Some)
}

fn component_geometry(
    draft: &Draft,
    index: usize,
    configuration: &Configuration,
    art: &PreviewArt,
) -> anyhow::Result<ComponentGeometry> {
    let part = &draft.parts[index];
    let natural = art.natural_size(draft, index);
    let size = art.size(draft, index, 0);
    let rect = art.component_rect(
        draft,
        index,
        egui::vec2(
            configuration.screen[0] as f32,
            configuration.screen[1] as f32,
        ),
    )?;
    let (art_pending, art_unavailable) = art.status();
    Ok(ComponentGeometry {
        name: part.name.clone(),
        parent: part.parent.clone(),
        natural_size: [natural.x.round() as i32, natural.y.round() as i32],
        size: [size.x.round() as i32, size.y.round() as i32],
        layout_rect: [
            rect.min.x as i32,
            rect.min.y as i32,
            rect.width() as i32,
            rect.height() as i32,
        ],
        art_status: art.art_status(part),
        art_pending,
        art_unavailable,
        units: "logical_game_pixels",
        measurement: "gui_preview; natural text and dynamic values are estimates; unresolved art has no intrinsic size",
        engine_text_metrics: false,
    })
}

/// Observation of the real canvas paint; never part of the stable control baseline.
#[derive(Clone, Debug, PartialEq)]
pub struct PaintedCanvas {
    pub frame: u64,
    pub viewport: egui::ViewportId,
    pub layer: egui::LayerId,
    pub visible: egui::Rect,
    pub screen: egui::Rect,
    pub pixels_per_point: f32,
    pub configuration: Configuration,
    pub draft: Draft,
    pub selected: Option<String>,
    pub selected_components: Vec<String>,
    pub art_pending: usize,
    pub art_unavailable: usize,
}
impl PaintedCanvas {
    pub fn read(ctx: &egui::Context) -> Option<Self> {
        ctx.data(|d| d.get_temp(egui::Id::unique("map-interface-painted-canvas")))
    }
    pub(super) fn publish(self, ctx: &egui::Context) {
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique("map-interface-painted-canvas"), self));
    }
    /// Natural frame progression is allowed; every actual paint input stays exact.
    pub fn same_sample(&self, other: &Self) -> bool {
        let mut current = other.clone();
        current.frame = self.frame;
        *self == current
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selected_measurement_shares_natural_text_and_flow_without_writing_defaults() {
        let ctx = egui::Context::default();
        let mut configuration = Configuration::read(&ctx);
        configuration.screen = [800, 600];
        configuration.publish(&ctx).unwrap();
        let mut draft = Draft::default();
        draft.create_component("Group", "Row", None).unwrap();
        draft
            .patch_component(
                "Group",
                &[
                    ("X".into(), Some("10".into())),
                    ("Y".into(), Some("20".into())),
                    ("Gap".into(), Some("3".into())),
                ],
            )
            .unwrap();
        draft
            .create_component("Label", "Text", Some("Group"))
            .unwrap();
        draft
            .patch_component("Label", &[("Label".into(), Some("AB中".into()))])
            .unwrap();
        draft.create_component("Bar", "Bar", Some("Group")).unwrap();
        draft
            .patch_component(
                "Bar",
                &[
                    ("Width".into(), Some("20".into())),
                    ("Height".into(), Some("7".into())),
                ],
            )
            .unwrap();
        let before = draft.clone();
        select(&ctx, &draft, Some("Label")).unwrap();
        let label = selected_geometry(&ctx, &draft, None).unwrap().unwrap();
        assert_eq!(label.natural_size, [24, 12]);
        assert_eq!(label.layout_rect, [10, 20, 24, 12]);
        assert!(!label.engine_text_metrics);
        select(&ctx, &draft, Some("Bar")).unwrap();
        let bar = selected_geometry(&ctx, &draft, None).unwrap().unwrap();
        assert_eq!(bar.natural_size, [100, 8]);
        assert_eq!(bar.size, [20, 7]);
        assert_eq!(bar.layout_rect, [37, 20, 20, 7]);
        select(&ctx, &draft, Some("Group")).unwrap();
        let group = selected_geometry(&ctx, &draft, None).unwrap().unwrap();
        assert_eq!(group.natural_size, [47, 12]);
        assert_eq!(draft, before);
    }

    #[test]
    fn new_images_have_portable_native_geometry_without_installed_resources() {
        let ctx = egui::Context::default();
        let mut draft = Draft::default();
        draft.create_component("Group", "Row", None).unwrap();
        draft
            .create_component("Photo", "Image", Some("Group"))
            .unwrap();
        draft.validate().unwrap();
        assert_eq!(field(&draft.parts[1], "Art"), Some(DEFAULT_ART));
        for name in ["Photo", "Group"] {
            select(&ctx, &draft, Some(name)).unwrap();
            let measurement = selected_geometry(&ctx, &draft, None).unwrap().unwrap();
            assert_eq!(measurement.natural_size, [256, 192]);
            assert_eq!(measurement.size, [256, 192]);
            if name == "Photo" {
                assert_eq!(measurement.art_status, "ready");
            }
        }
    }

    #[test]
    fn missing_art_measurement_distinguishes_zero_size_from_pick_proxy() {
        let ctx = egui::Context::default();
        let mut draft = Draft::default();
        draft.create_component("Image", "Image", None).unwrap();
        draft
            .set_art_reference("Image", Some("missing.pcx"))
            .unwrap();
        select(&ctx, &draft, Some("Image")).unwrap();
        let measurement = selected_geometry(&ctx, &draft, None).unwrap().unwrap();
        assert_eq!(measurement.natural_size, [0, 0]);
        assert_eq!(measurement.size, [0, 0]);
        assert_eq!(measurement.layout_rect, [0, 0, 1, 1]);
        assert_eq!(measurement.art_status, "not_loaded");
        select(&ctx, &draft, None).unwrap();
        assert!(selected_geometry(&ctx, &draft, None).unwrap().is_none());
    }

    #[test]
    fn controls_roundtrip_validate_atomically_and_share_canvas_selection() {
        let ctx = egui::Context::default();
        let mut value = Configuration::read(&ctx);
        for screen in [
            [800, 600],
            [1024, 768],
            [1280, 720],
            [1920, 1080],
            [1234, 987],
        ] {
            value.screen = screen;
            value.zoom = 2.5;
            value.pan_points = [42., -77.];
            value.grid = false;
            value.snap = false;
            value.grid_step = 16;
            value.preview_only = true;
            value.publish(&ctx).unwrap();
            assert_eq!(Configuration::read(&ctx), value);
        }
        for bad in [
            Configuration {
                screen: [0, 600],
                ..value.clone()
            },
            Configuration {
                zoom: f32::NAN,
                ..value.clone()
            },
            Configuration {
                pan_points: [f32::INFINITY, 0.],
                ..value.clone()
            },
            Configuration {
                grid_step: 3,
                ..value.clone()
            },
        ] {
            assert!(bad.publish(&ctx).is_err());
            assert_eq!(Configuration::read(&ctx), value);
        }
        let draft = Draft {
            parts: vec![Part::new("Actual".into(), vec![])],
            ..Default::default()
        };
        select(&ctx, &draft, Some("actual")).unwrap();
        assert_eq!(selected(&ctx, &draft).as_deref(), Some("Actual"));
        assert!(select(&ctx, &draft, Some("missing")).is_err());
        assert_eq!(selected(&ctx, &draft).as_deref(), Some("Actual"));
        select(&ctx, &draft, None).unwrap();
        assert_eq!(selected(&ctx, &draft), None);
        value.fit();
        value.publish(&ctx).unwrap();
        assert_eq!(Configuration::read(&ctx).zoom, 1.);
    }
}
