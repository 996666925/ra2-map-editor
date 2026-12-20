use super::*;
use PointerButton::{Middle, Primary, Secondary};
use egui::{Event, PointerButton, Pos2};

fn frame(view: &mut MapView, ctx: &egui::Context, events: Vec<Event>) -> Option<Pos2> {
    crate::test_support::run_ui(
        ctx,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                Pos2::ZERO,
                egui::vec2(1200., 800.),
            )),
            events,
            ..Default::default()
        },
        |ui| view.canvas_inner(ui, None),
    )
    .viewport_output
    .into_values()
    .flat_map(|viewport| viewport.commands)
    .find_map(|command| match command {
        egui::ViewportCommand::CursorPosition(pos) => Some(pos),
        _ => None,
    })
}

fn button(pos: Pos2, button: PointerButton, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

fn space(pressed: bool) -> Event {
    Event::Key {
        key: egui::Key::Space,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

fn bytes(view: &MapView) -> Vec<u8> {
    view.editor.document().unwrap().snapshot().bytes().unwrap()
}

fn start_pan(view: &mut MapView, ctx: &egui::Context, mouse: PointerButton, start: Pos2) {
    if mouse == Primary {
        frame(view, ctx, vec![space(true)]);
    }
    frame(
        view,
        ctx,
        vec![Event::PointerMoved(start), button(start, mouse, true)],
    );
}

fn release_pan(view: &mut MapView, ctx: &egui::Context, mouse: PointerButton, end: Pos2) {
    let stopped = view.center;
    assert_eq!(frame(view, ctx, vec![button(end, mouse, false)]), None);
    assert!(!egui::Popup::is_any_open(ctx));
    let edge = view.workbench.canvas_rect.unwrap().left_center();
    assert_eq!(frame(view, ctx, vec![Event::PointerMoved(edge)]), None);
    assert_eq!(view.center, stopped, "{mouse:?}");
    assert!(!egui::Popup::is_any_open(ctx));
    if mouse == Primary {
        frame(view, ctx, vec![space(false)]);
    }
}

#[test]
fn all_pan_buttons_track_short_drags_without_drifting() {
    let (mut view, _, root) = flat_authoring_view();
    let ctx = egui::Context::default();
    view.zoom = 3.;
    frame(&mut view, &ctx, vec![]);
    let before = bytes(&view);
    let start = view.workbench.canvas_rect.unwrap().center();
    let delta = egui::vec2(21., 28.);
    let end = start + delta;
    for mouse in [Secondary, Middle, Primary] {
        let expected = view.center - delta / view.zoom;
        start_pan(&mut view, &ctx, mouse, start);
        assert_eq!(frame(&mut view, &ctx, vec![Event::PointerMoved(end)]), None);
        assert!(view.center.distance(expected) < 0.01, "{mouse:?}");
        for _ in 0..10 {
            assert_eq!(frame(&mut view, &ctx, vec![]), None);
            assert!(view.center.distance(expected) < 0.01, "{mouse:?}");
        }
        release_pan(&mut view, &ctx, mouse, end);
        assert_eq!(bytes(&view), before);
    }
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn all_pan_buttons_cross_multiple_screens_without_jumping_or_opening_a_menu() {
    let (mut view, scene, root) = flat_authoring_view();
    let ctx = egui::Context::default();
    view.editor.flat_view = false;
    view.editor.activate_tool(crate::editing::Tool::Select);
    view.center = scene.bounds.center();
    view.zoom = 3.;
    frame(&mut view, &ctx, vec![]);
    let before = bytes(&view);
    let rect = view.workbench.canvas_rect.unwrap();
    let start = rect.center();
    let edge = rect.right_center() - egui::vec2(1., 0.);
    for mouse in [Secondary, Middle, Primary] {
        view.center = scene.bounds.center();
        start_pan(&mut view, &ctx, mouse, start);
        let mut end = start;
        for extra in [egui::Vec2::ZERO, egui::vec2(33., 12.), egui::vec2(55., 0.)] {
            let expected = view.center - (edge - end) / view.zoom;
            let target = frame(&mut view, &ctx, vec![Event::PointerMoved(edge)])
                .unwrap_or_else(|| panic!("missing horizontal wrap for {mouse:?}"));
            assert!(rect.contains(target) && target.x < rect.left() + 30.);
            assert!((target.y - edge.y).abs() <= 0.5);
            assert!(view.center.distance(expected) < 0.01);
            // The native cursor command can take a frame to arrive.
            assert_eq!(frame(&mut view, &ctx, vec![]), None);
            assert!(view.center.distance(expected) < 0.01);
            end = target + extra;
            assert_eq!(frame(&mut view, &ctx, vec![Event::PointerMoved(end)]), None);
            assert!(view.center.distance(expected - extra / view.zoom) < 0.01);
        }
        // One frame may include real motion both before and after the cursor wrap.
        let bottom = rect.center_bottom() - egui::vec2(0., 2.);
        let top = frame(&mut view, &ctx, vec![Event::PointerMoved(bottom)]).unwrap();
        assert!(rect.contains(top) && top.y < rect.top() + 30.);
        let before_wrap = view.center;
        end = top + egui::vec2(0., 15.);
        let events = [rect.center_bottom(), top, end].map(Event::PointerMoved);
        assert_eq!(frame(&mut view, &ctx, events.into()), None);
        assert!(
            view.center
                .distance(before_wrap - egui::vec2(0., 17.) / view.zoom)
                < 0.01
        );
        release_pan(&mut view, &ctx, mouse, end);
        assert_eq!(bytes(&view), before);
    }
    let stopped = view.center;
    frame(
        &mut view,
        &ctx,
        vec![
            Event::PointerMoved(start),
            button(start, Secondary, true),
            button(start, Secondary, false),
        ],
    );
    assert!(egui::Popup::is_any_open(&ctx));
    assert_eq!(view.center, stopped);
    assert_eq!(bytes(&view), before);
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn diagonal_wrap_can_be_interrupted_without_moving_the_map_on_reentry() {
    let (mut view, _, root) = flat_authoring_view();
    let ctx = egui::Context::default();
    ctx.set_pixels_per_point(1.5);
    view.zoom = 0.75;
    // egui rescales the first layout pass when changing the zoom factor.
    frame(&mut view, &ctx, vec![]);
    frame(&mut view, &ctx, vec![]);
    let rect = view.workbench.canvas_rect.unwrap();
    let start = rect.center();
    let edge = rect.left_top() + egui::vec2(1., 1.);
    frame(
        &mut view,
        &ctx,
        vec![Event::PointerMoved(start), button(start, Secondary, true)],
    );
    let expected = view.center - (edge - start) / view.zoom;
    let target = frame(&mut view, &ctx, vec![Event::PointerMoved(edge)]).unwrap();
    assert!(
        rect.contains(target) && target.distance(rect.right_bottom()) < 30.,
        "{rect:?} {target:?}"
    );
    assert!((target * 1.5).distance((target * 1.5).round()) < 0.001);
    assert!(view.center.distance(expected) < 0.01);
    // If the backend hasn't moved the cursor, keep real motion and don't reissue the warp.
    assert_eq!(
        frame(&mut view, &ctx, vec![Event::PointerMoved(rect.left_top())]),
        None
    );
    let stopped = expected + egui::vec2(1., 1.) / view.zoom;
    frame(&mut view, &ctx, vec![Event::PointerGone]);
    frame(&mut view, &ctx, vec![Event::PointerMoved(target)]);
    frame(&mut view, &ctx, vec![]);
    assert!(view.center.distance(stopped) < 0.01);
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn all_pan_buttons_preserve_a_cliff_draft_and_right_click_cancels_it() {
    let (mut view, _, root) = flat_authoring_view();
    let ctx = egui::Context::default();
    view.editor
        .activate_terrain_mode(ra2_map_scene::terrain_tools::TerrainMode::CliffPolyline);
    view.zoom = 2.;
    frame(&mut view, &ctx, vec![]);
    let before = bytes(&view);
    for at in [[32, 32], [38, 32]] {
        flat_frame(&mut view, &ctx, Some(at), Some(true), None);
        flat_frame(&mut view, &ctx, Some(at), Some(false), None);
    }
    assert!(view.editor.gesture_active());
    let start = view.workbench.canvas_rect.unwrap().center();
    let end = start - egui::vec2(220., 0.);
    for mouse in [Secondary, Middle, Primary] {
        let expected = view.center - (end - start) / view.zoom;
        start_pan(&mut view, &ctx, mouse, start);
        frame(&mut view, &ctx, vec![Event::PointerMoved(end)]);
        release_pan(&mut view, &ctx, mouse, end);
        assert!(view.center.distance(expected) < 0.01, "{mouse:?}");
        assert!(view.editor.cliff_polyline_selected());
        assert!(view.editor.gesture_active(), "{mouse:?}");
        assert_eq!(bytes(&view), before);
    }
    frame(&mut view, &ctx, vec![Event::PointerMoved(end)]);
    for pressed in [true, false] {
        frame(&mut view, &ctx, vec![button(end, Secondary, pressed)]);
    }
    assert!(!view.editor.gesture_active());
    assert!(!egui::Popup::is_any_open(&ctx));
    assert_eq!(bytes(&view), before);
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}
