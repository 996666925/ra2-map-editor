//! Runtime layout geometry and canvas gesture regressions.
use super::*;

#[test]
fn measured_art_geometry_uses_original_size_and_same_anchor_as_canvas() {
    let mut draft = Draft::default();
    draft.create_component("Image", "Image", None).unwrap();
    draft
        .set_art_reference("Image", Some("picture.pcx"))
        .unwrap();
    draft
        .patch_component(
            "Image",
            &[
                ("Hold".into(), Some("BottomRight".into())),
                ("X".into(), Some("10".into())),
                ("Y".into(), Some("20".into())),
                ("Width".into(), Some("50".into())),
            ],
        )
        .unwrap();
    let mut art = PreviewArt::default();
    art.entries.insert(
        "picture.pcx".into(),
        PreviewPicture {
            preview: ArtPreview::Ready(std::sync::Arc::new(ra2_map_assets::ui_art::PreviewImage {
                image: egui::ColorImage::filled([2, 1], egui::Color32::WHITE),
                original_size: [320, 160],
                frames: 1,
            })),
            texture: None,
        },
    );
    assert_eq!(art.natural_size(&draft, 0), egui::vec2(320., 160.));
    assert_eq!(art.size(&draft, 0, 0), egui::vec2(50., 160.));
    assert_eq!(art.art_status(&draft.parts[0]), "ready");
    let screen = egui::vec2(800., 600.);
    let rect = art.component_rect(&draft, 0, screen).unwrap();
    assert_eq!(
        rect,
        root_rect(
            &draft.parts[0],
            art.size(&draft, 0, 0),
            egui::Rect::from_min_size(egui::Pos2::ZERO, screen),
            1.
        )
    );
    assert_eq!(rect.min, egui::pos2(740., 420.));
}

fn part(name: &str, typ: &str, fields: &[(&str, &str)]) -> Part {
    Part {
        name: name.into(),
        fields: std::iter::once(("Type".into(), typ.into()))
            .chain(fields.iter().map(|(k, v)| ((*k).into(), (*v).into())))
            .collect(),
        ..Default::default()
    }
}

fn frame(
    ctx: &egui::Context,
    draft: &mut Draft,
    selected: &mut Option<usize>,
    events: Vec<egui::Event>,
    disabled: bool,
) -> usize {
    frame_scaled(ctx, draft, selected, events, disabled, 1.0)
}

fn frame_scaled(
    ctx: &egui::Context,
    draft: &mut Draft,
    selected: &mut Option<usize>,
    events: Vec<egui::Event>,
    disabled: bool,
    scale: f32,
) -> usize {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(640.0, 480.0),
        )),
        events,
        ..Default::default()
    };
    let output = ctx.run_ui(input, |root| {
        egui::CentralPanel::default().show(root, |ui| {
            if disabled {
                ui.disable();
            }
            let screen =
                egui::Rect::from_min_size(egui::pos2(40.0, 40.0), egui::vec2(500.0, 400.0));
            let painter = ui.painter().clone();
            PreviewRenderer::new(&painter, screen, scale, &PreviewArt::default(), selected)
                .paint_part(ui, draft, 0, None, 0);
        });
    });
    let shape_count = output.shapes.len();
    output.drop_without_applying_deltas();
    shape_count
}

fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

fn filled_group(typ: &str, offset: i32) -> Draft {
    let offset = offset.to_string();
    let mut group = part(
        "Group",
        typ,
        &[
            ("X", &offset),
            ("Y", &offset),
            ("Width", "120"),
            ("Height", "60"),
            ("Gap", "0"),
            ("FutureField", "keep"),
        ],
    );
    group.source_name = Some("OriginalGroup".into());
    group.children = vec!["C0".into(), "C1".into()];
    let mut parts = vec![group];
    for name in ["C0", "C1"] {
        let (width, height) = if typ == "Row" {
            ("60", "60")
        } else {
            ("120", "30")
        };
        let mut child = part(
            name,
            "Button",
            &[
                ("Width", width),
                ("Height", height),
                ("Label", name),
                ("X", "999"),
                ("Y", "-42"),
                ("Hold", "BottomRight"),
                ("FutureChildField", "untouched"),
            ],
        );
        child.parent = Some("Group".into());
        parts.push(child);
    }
    Draft {
        source_sections: Vec::new(),
        roots: vec!["Group".into()],
        parts,
    }
}

mod dragging;
mod geometry;
mod groups;
mod resize_handles;
