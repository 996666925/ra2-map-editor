//! Image import request boundary. The picker never edits files or the active draft.
use super::*;
use ra2_map_io::ui_image_import::ImportedImage;
use std::{
    path::{Path, PathBuf},
    sync::mpsc,
};

const TARGET: &str = "map-interface-image-import-target";
const REQUEST: &str = "map-interface-image-import-request";
const ERROR: &str = "map-interface-image-import-error";
const REFRESHING: &str = "map-interface-imported-images";

// The draft already references the imported file while the previous scene
// is still on screen. Only that scene's lookup should report it as loading.
#[derive(Clone, Default)]
struct Refreshing(Vec<(u64, String)>);

pub fn awaiting_refresh(ctx: &egui::Context, revision: u64, name: &str) {
    ctx.data_mut(|data| {
        data.get_temp_mut_or_default::<Refreshing>(egui::Id::unique(REFRESHING))
            .0
            .push((revision, name.to_owned()));
    });
}

pub(super) fn refreshing(ctx: &egui::Context, revision: u64, name: &str) -> bool {
    ctx.data(|data| {
        data.get_temp::<Refreshing>(egui::Id::unique(REFRESHING))
            .is_some_and(|pending| {
                pending
                    .0
                    .iter()
                    .any(|(id, file)| *id == revision && file.eq_ignore_ascii_case(name))
            })
    })
}

pub fn finish_refresh(ctx: &egui::Context) {
    ctx.data_mut(|data| data.remove::<Refreshing>(egui::Id::unique(REFRESHING)));
}

#[derive(Clone)]
struct Target {
    document: u64,
    map: Option<PathBuf>,
    busy: bool,
}

#[derive(Clone)]
pub struct Request {
    pub document: u64,
    pub map: PathBuf,
    component: String,
    previous_art: Option<String>,
    source: PathBuf,
}

pub fn publish(ctx: &egui::Context, document: u64, map: Option<&Path>, busy: bool) {
    let map = map.filter(|path| path.is_file()).map(Path::to_owned);
    ctx.data_mut(|data| {
        data.insert_temp(
            egui::Id::unique(TARGET),
            Target {
                document,
                map,
                busy,
            },
        )
    });
}

pub fn queue(ctx: &egui::Context, part: &Part, source: PathBuf) -> bool {
    let target = ctx.data(|data| data.get_temp::<Target>(egui::Id::unique(TARGET)));
    let Some(Target {
        document,
        map: Some(map),
        busy: false,
    }) = target
    else {
        return false;
    };
    let request = Request {
        document,
        map,
        source,
        component: part.source_name.as_deref().unwrap_or(&part.name).to_owned(),
        previous_art: field(part, "Art").map(str::to_owned),
    };
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique(REQUEST), request));
    ctx.request_repaint();
    true
}

pub(super) fn button(ui: &mut egui::Ui, part: &Part) -> bool {
    let enabled = ui
        .ctx()
        .data(|data| data.get_temp::<Target>(egui::Id::unique(TARGET)))
        .is_some_and(|target| target.map.is_some() && !target.busy);
    let clicked = ui
        .add_enabled(
            enabled,
            egui::Button::new(tr!(layout.import_image)).min_size(egui::vec2(104., 32.)),
        )
        .on_disabled_hover_text(tr!(files.save_map_before_importing_images))
        .on_hover_text(tr!(layout.image_import_hint))
        .clicked();
    clicked
        && rfd::FileDialog::new()
            .add_filter(
                tr!(layout.image),
                ra2_map_io::ui_image_import::IMAGE_EXTENSIONS,
            )
            .pick_file()
            .is_some_and(|source| queue(ui.ctx(), part, source))
}

pub fn take_request(ctx: &egui::Context) -> Option<Request> {
    ctx.data_mut(|data| {
        let id = egui::Id::unique(REQUEST);
        let request = data.get_temp::<Request>(id);
        data.remove::<Request>(id);
        request
    })
}

pub struct Pending {
    pub request: Request,
    receiver: mpsc::Receiver<anyhow::Result<ImportedImage>>,
}
impl Pending {
    #[cfg(any(test, feature = "test-support"))]
    pub fn waiting(
        request: Request,
        receiver: mpsc::Receiver<anyhow::Result<ImportedImage>>,
    ) -> Self {
        Self { request, receiver }
    }

    pub fn start(
        request: Request,
        reserved: Vec<String>,
        ctx: egui::Context,
    ) -> anyhow::Result<Self> {
        let job = request.clone();
        let receiver = crate::background::spawn(&ctx, "ui-image-import", move || {
            ra2_map_io::ui_image_import::import_image(&job.source, &job.map, &reserved)
        })?;
        Ok(Self { request, receiver })
    }
    pub fn poll(&self) -> Option<anyhow::Result<ImportedImage>> {
        match self.receiver.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Err(anyhow::anyhow!(tr!(
                layout.image_import_worker_stopped
            )))),
        }
    }
}

pub fn apply(draft: &mut Draft, request: &Request, name: &str) -> bool {
    let Some(part) = draft.parts.iter_mut().find(|part| {
        part.source_name
            .as_deref()
            .unwrap_or(&part.name)
            .eq_ignore_ascii_case(&request.component)
    }) else {
        return false;
    };
    if !matches!(
        field(part, "Type")
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str(),
        "image" | "button"
    ) || field(part, "Art").map(str::to_owned) != request.previous_art
    {
        return false;
    }
    part.set_art_reference(Some(name)).is_ok()
}

pub fn error(ctx: &egui::Context, message: String) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique(ERROR), message));
}

pub fn feedback(ctx: &egui::Context, busy: bool) {
    if busy {
        crate::ui_theme::dialog(ctx, egui::Id::unique("map-interface-image-import-progress")).show(
            ctx,
            |ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(tr!(common.importing_image));
                });
            },
        );
    } else if let Some(message) = ctx.data(|data| data.get_temp::<String>(egui::Id::unique(ERROR)))
    {
        let mut close = false;
        let modal = crate::ui_theme::dialog(
            ctx,
            egui::Id::unique("map-interface-image-import-error-dialog"),
        )
        .show(ctx, |ui| {
            ui.set_max_width(420.);
            close = crate::ui_theme::modal_header(
                ui,
                crate::ui_theme::Glyph::Assets,
                tr!(layout.image_import_failed),
                format!(
                    "{} · {}",
                    tr!(common.close),
                    tr!(layout.image_import_failed)
                ),
            );
            ui.add(egui::Label::new(message).wrap());
            crate::ui_theme::dialog_footer(ui, |ui| {
                crate::ui_theme::right_to_left(ui, |ui| {
                    close |= ui.button(tr!(common.close)).clicked();
                });
            });
        });
        if close || modal.should_close() {
            ctx.data_mut(|data| data.remove::<String>(egui::Id::unique(ERROR)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn request_requires_a_saved_map_and_does_not_overwrite_later_component_edits() {
        let dir = tempfile::tempdir().unwrap();
        let map = dir.path().join("test.yrm");
        std::fs::write(&map, b"map").unwrap();
        let ctx = egui::Context::default();
        let mut draft = Draft {
            source_sections: Vec::new(),
            roots: vec!["Image".into()],
            parts: vec![Part {
                name: "Image".into(),
                source_name: Some("Image".into()),
                fields: vec![
                    ("Type".into(), "Image".into()),
                    ("Art".into(), "old.pcx".into()),
                ],
                ..Default::default()
            }],
        };
        publish(&ctx, 1, None, false);
        assert!(!queue(&ctx, &draft.parts[0], "source.png".into()));
        publish(&ctx, 1, Some(&map), true);
        assert!(!queue(&ctx, &draft.parts[0], "source.png".into()));
        publish(&ctx, 1, Some(&map), false);
        assert!(queue(&ctx, &draft.parts[0], "source.png".into()));
        let request = take_request(&ctx).unwrap();
        assert!(take_request(&ctx).is_none());
        assert_eq!(request.document, 1);
        *field_mut_or_insert(&mut draft.parts[0], "Art", "") = "new.pcx".into();
        assert!(!apply(&mut draft, &request, "converted.pcx"));
        assert_eq!(field(&draft.parts[0], "Art"), Some("new.pcx"));
        *field_mut_or_insert(&mut draft.parts[0], "Art", "") = "old.pcx".into();
        assert!(apply(&mut draft, &request, "converted.pcx"));
        assert_eq!(field(&draft.parts[0], "Art"), Some("converted.pcx"));
        draft.parts.clear();
        assert!(!apply(&mut draft, &request, "converted.pcx"));
    }
}
