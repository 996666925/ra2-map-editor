//! Shared GUI configuration for raw image inspection.
use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum PaletteChoice {
    Auto,
    Named { name: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ImageSettings {
    pub palette: PaletteChoice,
    pub checkerboard: bool,
    pub pcx_color_key: bool,
    pub picture_view: PictureView,
    pub tmp_template: bool,
    pub tmp_depth: bool,
}

impl Browser {
    pub(super) fn image_settings(&self) -> ImageSettings {
        ImageSettings {
            palette: if self.preferences.palette.is_empty() {
                PaletteChoice::Auto
            } else {
                PaletteChoice::Named {
                    name: self.preferences.palette.clone(),
                }
            },
            checkerboard: self.preferences.checkerboard,
            pcx_color_key: self.options.pcx_color_key,
            picture_view: self.options.picture_view,
            tmp_template: self.options.tmp_template,
            tmp_depth: self.options.tmp_depth,
        }
    }
    pub(super) fn raw_image_mode(&self) -> bool {
        self.object_view.is_none()
            && self.aircraft_view.is_none()
            && self.vehicle_view.is_none()
            && self.placed_view.is_none()
            && self.selection.as_ref().is_none_or(|s| {
                matches!(
                    s.kind,
                    AssetKind::Tmp
                        | AssetKind::Shp
                        | AssetKind::Palette
                        | AssetKind::Pcx
                        | AssetKind::Picture
                )
            })
    }
    fn store_image_settings(&mut self, settings: &ImageSettings) {
        self.preferences.palette = match &settings.palette {
            PaletteChoice::Auto => String::new(),
            PaletteChoice::Named { name } => name.clone(),
        };
        self.palette_draft = self.preferences.palette.clone();
        self.preferences.checkerboard = settings.checkerboard;
        self.options.pcx_color_key = settings.pcx_color_key;
        self.options.picture_view = settings.picture_view;
        self.options.tmp_template = settings.tmp_template;
        self.options.tmp_depth = settings.tmp_depth;
    }
    pub(super) fn publish_image_settings(&mut self, settings: &ImageSettings) -> Result<()> {
        if let PaletteChoice::Named { name } = &settings.palette {
            ensure!(
                name == name.trim()
                    && !name.is_empty()
                    && name.len() <= 1024
                    && !name.starts_with(['/', '\\'])
                    && !name.chars().any(|c| c.is_control() || c == ':')
                    && !name.split(['/', '\\']).any(|p| matches!(p, "." | ".."))
                    && kind_for_name(name) == Some(AssetKind::Palette),
                "Use a relative PAL resource name without traversal or control characters"
            );
        }
        let before = self.image_settings();
        if before == *settings {
            return Ok(());
        }
        let decode = self.selection.as_ref().is_some_and(|s| match s.kind {
            AssetKind::Tmp => {
                before.tmp_template != settings.tmp_template
                    || before.tmp_depth != settings.tmp_depth
                    || (before.palette != settings.palette && !settings.tmp_depth)
            }
            AssetKind::Shp | AssetKind::Vxl => before.palette != settings.palette,
            AssetKind::Pcx => before.pcx_color_key != settings.pcx_color_key,
            AssetKind::Picture => before.picture_view != settings.picture_view,
            _ => false,
        });
        self.store_image_settings(settings);
        if decode && let Some(mut selection) = self.selection.clone() {
            selection.options = self.options.clone();
            selection.palette = self.palette(selection.kind, &selection.name);
            self.selection = Some(selection.clone());
            self.playing = false;
            let metadata = self
                .displayed
                .take()
                .map(|d| d.metadata)
                .or_else(|| self.pending_image_metadata.clone());
            self.submit_selection(selection, true);
            self.pending_image_metadata = metadata;
        }
        Ok(())
    }
    /// Widgets edit local fields this frame; validate and publish through the same command.
    pub(super) fn finish_image_settings(&mut self, before: ImageSettings) {
        let after = self.image_settings();
        let palette_draft = self.palette_draft.clone();
        self.store_image_settings(&before);
        if let Err(error) = self.publish_image_settings(&after) {
            self.error = Some(format!("{error:#}"));
        }
        if after.palette == before.palette {
            self.palette_draft = palette_draft;
        }
    }
}
