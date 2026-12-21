use super::*;
use PointerButton::{Middle, Primary, Secondary};
use egui::{Event, PointerButton, Pos2};

fn canvas_input(events: Vec<Event>) -> egui::RawInput {
    egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            Pos2::ZERO,
            egui::vec2(1200., 800.),
        )),
        events,
        ..Default::default()
    }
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
    key(egui::Key::Space, pressed)
}

fn key(key: egui::Key, pressed: bool) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

fn bytes(view: &MapView) -> Vec<u8> {
    view.editor.document().unwrap().snapshot().bytes().unwrap()
}

struct CanvasInput {
    ctx: egui::Context,
    capture: PanCapture,
}

impl CanvasInput {
    fn new() -> Self {
        Self {
            ctx: egui::Context::default(),
            capture: PanCapture::new(None),
        }
    }

    fn frame(&mut self, view: &mut MapView, events: Vec<Event>) {
        let mut raw = canvas_input(events);
        view.pan_input(&mut self.capture, &self.ctx, &mut raw);
        let output = crate::test_support::run_ui(&self.ctx, raw, |ui| view.canvas_inner(ui, None));
        if !view.pan_active() {
            self.capture.release();
        }
        assert!(
            !output
                .viewport_output
                .values()
                .flat_map(|v| &v.commands)
                .any(|command| matches!(command, egui::ViewportCommand::CursorPosition(_)))
        );
    }

    fn start(&mut self, view: &mut MapView, mouse: PointerButton, start: Pos2) {
        if mouse == Primary {
            self.frame(view, vec![space(true)]);
        }
        self.frame(
            view,
            vec![Event::PointerMoved(start), button(start, mouse, true)],
        );
        assert!(view.pan_active(), "{mouse:?}");
    }

    fn release(&mut self, view: &mut MapView, mouse: PointerButton, end: Pos2) {
        let stopped = view.center;
        self.frame(view, vec![button(end, mouse, false)]);
        assert!(!view.pan_active());
        assert!(!egui::Popup::is_any_open(&self.ctx));
        let edge = view.workbench.canvas_rect.unwrap().left_center();
        self.frame(view, vec![Event::PointerMoved(edge)]);
        assert_eq!(view.center, stopped, "{mouse:?}");
        assert!(!egui::Popup::is_any_open(&self.ctx));
        if mouse == Primary {
            self.frame(view, vec![space(false)]);
        }
    }
}

#[test]
fn every_pan_button_tracks_raw_motion_across_edges_without_moving_the_ui_pointer() {
    let (mut view, _, root) = flat_authoring_view();
    let mut input = CanvasInput::new();
    input.ctx.set_pixels_per_point(1.75);
    input.frame(&mut view, vec![]);
    input.frame(&mut view, vec![]);
    view.zoom = 0.7 / input.ctx.pixels_per_point();
    let rect = view.workbench.canvas_rect.unwrap();
    let start = rect.right_bottom() - egui::vec2(2., 2.);
    for mouse in [Secondary, Middle, Primary] {
        if mouse == Primary {
            input.frame(&mut view, vec![space(true)]);
        }
        let origin = view.center;
        let before = bytes(&view);
        let outside = start + egui::vec2(180., 90.);
        input.frame(
            &mut view,
            vec![
                Event::PointerMoved(start),
                button(start, mouse, true),
                Event::MouseMoved(egui::vec2(35., 14.)),
                Event::PointerMoved(outside),
            ],
        );
        assert!(view.pan_active());
        let mut total = egui::vec2(35., 14.);
        for step in [1., -1., -1., 1.] {
            let delta = egui::vec2(20., 9.) * step;
            let burst = (0..128).map(|_| Event::MouseMoved(delta)).collect();
            input.frame(&mut view, burst);
            total += delta * 128.;
            assert!(
                view.center.distance(origin - total / 0.7) < 0.02,
                "{:?}",
                view.center
            );
            assert_eq!(input.ctx.input(|i| i.pointer.latest_pos()), Some(start));
        }
        let last = egui::vec2(21., -7.);
        input.frame(
            &mut view,
            vec![
                Event::MouseMoved(last),
                button(start, mouse, false),
                Event::MouseMoved(egui::vec2(800., 400.)),
                Event::PointerMoved(rect.center()),
            ],
        );
        assert!(view.center.distance(origin - (total + last) / 0.7) < 0.02);
        assert!(!view.pan_active());
        assert!(!egui::Popup::is_any_open(&input.ctx));
        assert_eq!(
            input.ctx.input(|i| i.pointer.latest_pos()),
            Some(rect.center())
        );
        assert_eq!(bytes(&view), before);
        if mouse == Primary {
            input.frame(&mut view, vec![space(false)]);
        }
    }
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn captured_pan_keeps_clicks_and_releases_on_focus_loss() {
    let (mut view, _, root) = flat_authoring_view();
    view.editor.flat_view = false;
    view.editor.activate_tool(crate::editing::Tool::Select);
    let mut input = CanvasInput::new();
    input.frame(&mut view, vec![]);
    let start = view.workbench.canvas_rect.unwrap().center();
    let origin = view.center;
    let press = || vec![Event::PointerMoved(start), button(start, Secondary, true)];
    input.frame(&mut view, press());
    assert!(view.pan_active());
    input.frame(
        &mut view,
        vec![Event::PointerMoved(start + egui::vec2(15., -5.))],
    );
    assert_eq!(view.center, origin - egui::vec2(15., -5.) / view.zoom);
    let stopped = view.center;
    let mut raw = canvas_input(vec![Event::WindowFocused(false)]);
    raw.focused = false;
    view.pan_input(&mut input.capture, &input.ctx, &mut raw);
    assert!(!view.pan_active());
    crate::test_support::run_ui(&input.ctx, raw, |ui| view.canvas_inner(ui, None));
    // A release while the window is unfocused need never reach the editor.
    input.frame(&mut view, vec![Event::WindowFocused(true)]);
    assert_eq!(view.center, stopped);
    // The press and focus loss can also arrive together, before the first
    // frame of a pan has established ownership of the pointer.
    let mut raw = canvas_input(vec![
        Event::PointerMoved(start),
        button(start, Middle, true),
        Event::WindowFocused(false),
    ]);
    raw.focused = false;
    view.pan_input(&mut input.capture, &input.ctx, &mut raw);
    crate::test_support::run_ui(&input.ctx, raw, |ui| view.canvas_inner(ui, None));
    input.frame(&mut view, vec![Event::WindowFocused(true)]);
    assert!(!input.ctx.input(|i| i.pointer.any_down()));
    input.frame(&mut view, press());
    assert!(view.pan_active());
    input.frame(&mut view, vec![button(start, Secondary, false)]);
    assert!(egui::Popup::is_any_open(&input.ctx));
    assert_eq!(view.center, stopped);
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_missing_release_outside_the_window_does_not_block_the_next_pan() {
    let (mut view, _, root) = flat_authoring_view();
    let mut input = CanvasInput::new();
    input.frame(&mut view, vec![]);
    let start = view.workbench.canvas_rect.unwrap().center();
    let delta = egui::vec2(45., -12.);
    for mouse in [Secondary, Middle, Primary] {
        let origin = view.center;
        let mut events = vec![Event::PointerMoved(start)];
        if mouse == Primary {
            events.push(space(true));
        }
        events.extend([button(start, mouse, true), Event::PointerGone]);
        input.frame(&mut view, events);
        assert!(!view.pan_active());
        input.start(&mut view, Middle, start);
        input.frame(&mut view, vec![Event::MouseMoved(delta)]);
        assert_eq!(view.center, origin - delta / view.zoom);
        input.release(&mut view, Middle, start);
    }
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn capture_separates_repress_and_ignores_motion_outside_the_hold() {
    let (mut view, _, root) = flat_authoring_view();
    let mut input = CanvasInput::new();
    input.frame(&mut view, vec![]);
    let rect = view.workbench.canvas_rect.unwrap();
    let a = rect.center();
    let b = a - egui::vec2(210., 140.);
    let first = egui::vec2(42., 17.);
    let origin = view.center;
    input.frame(
        &mut view,
        vec![
            Event::MouseMoved(egui::vec2(521., 52.)),
            button(a, Secondary, true),
            Event::PointerMoved(a + first),
        ],
    );
    input.frame(&mut view, vec![]);
    let after_first = origin - first / view.zoom;
    assert!(view.center.distance(after_first) < 0.01);
    input.frame(
        &mut view,
        vec![
            button(a, Secondary, false),
            Event::MouseMoved(egui::vec2(-700., -900.)),
            Event::PointerMoved(b),
            button(b, Secondary, true),
        ],
    );
    assert!(view.center.distance(after_first) < 0.01);
    let second = egui::vec2(-76., 97.);
    input.frame(
        &mut view,
        vec![
            Event::PointerGone,
            Event::PointerMoved(rect.max),
            Event::MouseMoved(second),
        ],
    );
    assert_eq!(input.ctx.input(|i| i.pointer.latest_pos()), Some(b));
    let stopped = after_first - second / view.zoom;
    assert!(view.center.distance(stopped) < 0.01);
    input.frame(&mut view, vec![button(b, Secondary, false)]);
    assert!(!view.pan_active());
    assert!(view.center.distance(stopped) < 0.01);
    assert!(!egui::Popup::is_any_open(&input.ctx));
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn one_to_one_shortcut_uses_the_current_pixel_scale_before_a_pan() {
    let (mut view, _, root) = flat_authoring_view();
    let mut input = CanvasInput::new();
    input.ctx.set_pixels_per_point(1.75);
    input.frame(&mut view, vec![]);
    input.frame(&mut view, vec![]);
    let start = view.workbench.canvas_rect.unwrap().center();
    view.zoom = 0.7 / input.ctx.pixels_per_point();
    input.frame(
        &mut view,
        vec![Event::PointerMoved(start), key(egui::Key::Num1, true)],
    );
    assert_eq!(view.zoom, 1. / input.ctx.pixels_per_point());
    input.frame(&mut view, vec![key(egui::Key::Num1, false)]);
    let origin = view.center;
    input.start(&mut view, Secondary, start);
    let end = start + egui::vec2(80., -28.);
    input.frame(&mut view, vec![Event::PointerMoved(end)]);
    assert_eq!(view.center, origin - (end - start) / view.zoom);
    input.release(&mut view, Secondary, end);
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn fast_pan_keeps_the_last_sample_without_following_the_released_pointer() {
    let (mut view, _, root) = flat_authoring_view();
    let mut input = CanvasInput::new();
    view.zoom = 1.5;
    input.frame(&mut view, vec![]);
    let before = bytes(&view);
    let start = view.workbench.canvas_rect.unwrap().center();
    let end = start + egui::vec2(276., -126.);
    let mut expected = view.center;
    for mouse in [Secondary, Middle, Primary] {
        input.start(&mut view, mouse, start);
        input.frame(&mut view, vec![Event::PointerMoved(start.lerp(end, 0.4))]);
        let events = vec![
            Event::PointerMoved(end),
            button(end, mouse, false),
            Event::PointerMoved(start),
        ];
        input.frame(&mut view, events);
        expected -= (end - start) / view.zoom;
        assert!(view.center.distance(expected) < 0.01, "{mouse:?}");
        assert!(!view.workbench.canvas_drag.active());
    }
    input.frame(&mut view, vec![space(false)]);
    let events = vec![
        button(start, Secondary, true),
        Event::PointerMoved(end),
        button(end, Secondary, false),
        Event::PointerGone,
    ];
    input.frame(&mut view, events);
    expected -= (end - start) / view.zoom;
    assert!(view.center.distance(expected) < 0.01);
    assert!(!egui::Popup::is_any_open(&input.ctx));
    assert_eq!(bytes(&view), before);
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn fractional_pan_returns_exactly_and_reanchors_after_a_camera_change() {
    let (mut view, _, root) = flat_authoring_view();
    let mut input = CanvasInput::new();
    input.ctx.set_pixels_per_point(1.5);
    input.frame(&mut view, vec![]);
    view.zoom = 0.7 / input.ctx.pixels_per_point();
    view.center = egui::pos2(13852.5, 26390.75);
    input.frame(&mut view, vec![]);
    let start = view.workbench.canvas_rect.unwrap().center();
    input.start(&mut view, Secondary, start);
    for _ in 0..2 {
        let origin = view.center;
        for i in 1..=40 {
            let offset = egui::vec2((i * 23 % 41) as f32, (i * 37 % 41) as f32) / 1.5;
            let pos = start + offset;
            input.frame(&mut view, vec![Event::PointerMoved(pos)]);
            assert_eq!(view.center, origin - (pos - start) / view.zoom);
        }
        input.frame(&mut view, vec![Event::PointerMoved(start)]);
        assert_eq!(view.center, origin);
        view.center += egui::vec2(137., -300.);
        view.zoom *= 1.25;
    }
    input.release(&mut view, Secondary, start);
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn rapid_reversals_at_seventy_percent_keep_the_release_before_pointer_gone() {
    let (mut view, _, root) = flat_authoring_view();
    let mut input = CanvasInput::new();
    input.ctx.set_pixels_per_point(1.5);
    input.frame(&mut view, vec![]);
    view.zoom = 0.7 / input.ctx.pixels_per_point();
    input.frame(&mut view, vec![]);
    let start = view.workbench.canvas_rect.unwrap().center();
    let origin = view.center;
    input.start(&mut view, Secondary, start);
    let mut previous = start;
    for step in [1., -1., 1., -1., 0.] {
        let end = start + egui::vec2(300., 150.) * step;
        let events = (1..=128)
            .map(|i| Event::PointerMoved(previous.lerp(end, i as f32 / 128.)))
            .collect();
        input.frame(&mut view, events);
        assert!(view.center.distance(origin - (end - start) / view.zoom) < 0.01);
        previous = end;
    }
    let end = start + egui::vec2(100., -30.);
    let events = vec![
        Event::PointerMoved(end),
        button(end, Secondary, false),
        Event::PointerGone,
    ];
    input.frame(&mut view, events);
    assert!(view.center.distance(origin - (end - start) / view.zoom) < 0.01);
    assert!(!view.workbench.canvas_drag.active());
    assert!(!egui::Popup::is_any_open(&input.ctx));
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn release_and_repress_in_one_frame_separate_the_two_drags() {
    let (mut view, _, root) = flat_authoring_view();
    let mut input = CanvasInput::new();
    input.frame(&mut view, vec![]);
    let start = view.workbench.canvas_rect.unwrap().center();
    input.start(&mut view, Secondary, start);
    let origin = view.center;
    let a = start + egui::vec2(130., -20.);
    let b = start - egui::vec2(124., 45.);
    input.frame(&mut view, vec![Event::PointerMoved(a)]);
    let release = a + egui::vec2(30., 5.);
    input.frame(
        &mut view,
        vec![
            Event::PointerMoved(release),
            button(release, Secondary, false),
            Event::PointerMoved(b),
            button(b, Secondary, true),
        ],
    );
    let stopped = origin - (release - start) / view.zoom;
    assert_eq!(view.center, stopped);
    let end = b + egui::vec2(72., 14.);
    input.frame(&mut view, vec![Event::PointerMoved(end)]);
    assert_eq!(view.center, stopped - (end - b) / view.zoom);
    input.release(&mut view, Secondary, end);
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn all_pan_buttons_track_short_drags_without_drifting() {
    let (mut view, _, root) = flat_authoring_view();
    let mut input = CanvasInput::new();
    view.zoom = 3.;
    input.frame(&mut view, vec![]);
    let before = bytes(&view);
    let start = view.workbench.canvas_rect.unwrap().center();
    let delta = egui::vec2(21., 28.);
    let end = start + delta;
    for mouse in [Secondary, Middle, Primary] {
        let expected = view.center - delta / view.zoom;
        input.start(&mut view, mouse, start);
        input.frame(&mut view, vec![Event::PointerMoved(end)]);
        assert!(view.center.distance(expected) < 0.01, "{mouse:?}");
        for _ in 0..10 {
            input.frame(&mut view, vec![]);
            assert!(view.center.distance(expected) < 0.01, "{mouse:?}");
        }
        input.release(&mut view, mouse, end);
        assert_eq!(bytes(&view), before);
    }
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn all_pan_buttons_preserve_a_cliff_draft_and_right_click_cancels_it() {
    let (mut view, _, root) = flat_authoring_view();
    let mut input = CanvasInput::new();
    view.editor
        .activate_terrain_mode(ra2_map_scene::terrain_tools::TerrainMode::CliffPolyline);
    view.zoom = 2.;
    input.frame(&mut view, vec![]);
    let before = bytes(&view);
    for at in [[32, 32], [38, 32]] {
        flat_frame(&mut view, &input.ctx, Some(at), Some(true), None);
        flat_frame(&mut view, &input.ctx, Some(at), Some(false), None);
    }
    assert!(view.editor.gesture_active());
    let start = view.workbench.canvas_rect.unwrap().center();
    let end = start - egui::vec2(220., 0.);
    for mouse in [Secondary, Middle, Primary] {
        let expected = view.center - (end - start) / view.zoom;
        input.start(&mut view, mouse, start);
        input.frame(&mut view, vec![Event::PointerMoved(end)]);
        input.release(&mut view, mouse, end);
        assert!(view.center.distance(expected) < 0.01, "{mouse:?}");
        assert!(view.editor.cliff_polyline_selected());
        assert!(view.editor.gesture_active(), "{mouse:?}");
        assert_eq!(bytes(&view), before);
    }
    input.frame(
        &mut view,
        vec![
            space(true),
            button(start, Primary, true),
            button(start, Secondary, true),
        ],
    );
    input.frame(
        &mut view,
        vec![
            button(start, Secondary, false),
            button(start, Primary, false),
            space(false),
        ],
    );
    assert!(view.editor.gesture_active());
    // A complete second click can be batched with the first pan press.
    for (first, second) in [
        (Middle, Secondary),
        (Primary, Secondary),
        (Secondary, Middle),
    ] {
        let mut events = vec![Event::PointerMoved(start)];
        if first == Primary {
            events.push(space(true));
        }
        events.extend([
            button(start, first, true),
            button(start, second, true),
            button(start, second, false),
            button(start, first, false),
        ]);
        input.frame(&mut view, events);
        assert!(view.editor.gesture_active(), "{first:?} then {second:?}");
        assert!(!view.pan_active());
        if first == Primary {
            input.frame(&mut view, vec![space(false)]);
        }
    }
    input.start(&mut view, Middle, start);
    input.frame(&mut view, vec![Event::MouseMoved(egui::vec2(40., 0.))]);
    input.frame(&mut view, vec![key(egui::Key::Escape, true)]);
    assert!(!view.pan_active());
    input.frame(
        &mut view,
        vec![key(egui::Key::Escape, false), button(start, Middle, false)],
    );
    assert!(view.editor.gesture_active());
    input.frame(&mut view, vec![Event::PointerMoved(end)]);
    for pressed in [true, false] {
        input.frame(&mut view, vec![button(end, Secondary, pressed)]);
    }
    assert!(!view.editor.gesture_active());
    assert!(!egui::Popup::is_any_open(&input.ctx));
    assert_eq!(bytes(&view), before);
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn one_frame_flick_uses_the_press_even_if_the_pointer_finishes_outside() {
    let (mut view, _, root) = flat_authoring_view();
    let mut input = CanvasInput::new();
    input.frame(&mut view, vec![]);
    let rect = view.workbench.canvas_rect.unwrap();
    let before = bytes(&view);
    let outside = rect.right_center() + egui::vec2(100., 0.);
    for mouse in [Secondary, Middle, Primary] {
        if mouse == Primary {
            input.frame(&mut view, vec![space(true)]);
        }
        for (start, dx, leave) in [
            (
                rect.left_center() + egui::vec2(1., 0.),
                rect.width() + 100.,
                false,
            ),
            (
                rect.right_center() - egui::vec2(1., 0.),
                -rect.width() - 100.,
                false,
            ),
            (rect.center(), 100., true),
        ] {
            let origin = view.center;
            let delta = egui::vec2(dx, 0.);
            let mut events = vec![
                Event::PointerMoved(start),
                button(start, mouse, true),
                Event::MouseMoved(delta),
                button(start, mouse, false),
            ];
            if leave {
                events.push(Event::PointerMoved(outside));
            }
            input.frame(&mut view, events);
            assert_eq!(view.center, origin - delta / view.zoom, "{mouse:?} {dx}");
            assert!(!view.pan_active());
            assert!(!egui::Popup::is_any_open(&input.ctx));
        }
    }
    assert_eq!(bytes(&view), before);
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn preparing_a_space_pan_does_not_change_the_selected_cell() {
    let (mut view, _, root) = flat_authoring_view();
    let mut input = CanvasInput::new();
    input.frame(&mut view, vec![]);
    let start = view.workbench.canvas_rect.unwrap().center();
    input.frame(&mut view, vec![Event::PointerMoved(start)]);
    assert!(view.hover.is_some());
    input.frame(&mut view, vec![space(true), button(start, Primary, true)]);
    input.release(&mut view, Primary, start);
    view.selected = None;
    input.frame(&mut view, vec![Event::PointerMoved(start), space(true)]);
    assert!(view.hover.is_some());
    assert_eq!(view.selected, None);
    input.frame(&mut view, vec![button(start, Primary, true)]);
    input.release(&mut view, Primary, start);
    assert_eq!(view.selected, None);
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn space_is_sampled_at_primary_press_and_does_not_interrupt_a_stroke() {
    let (mut view, _, root) = flat_authoring_view();
    let mut input = CanvasInput::new();
    input.frame(&mut view, vec![]);
    let start = view.workbench.canvas_rect.unwrap().center();
    let before = bytes(&view);
    let origin = view.center;
    let delta = egui::vec2(60., 30.);
    input.frame(
        &mut view,
        vec![
            space(true),
            Event::PointerMoved(start),
            button(start, Primary, true),
            space(false),
        ],
    );
    assert!(view.pan_active());
    input.frame(&mut view, vec![Event::PointerMoved(start + delta)]);
    input.release(&mut view, Primary, start + delta);
    assert_eq!(view.center, origin - delta / view.zoom);
    assert_eq!(bytes(&view), before);

    input.frame(
        &mut view,
        vec![
            Event::PointerMoved(start),
            button(start, Primary, true),
            space(true),
        ],
    );
    assert!(!view.pan_active());
    input.frame(&mut view, vec![Event::PointerMoved(start + delta)]);
    assert_eq!(view.center, origin - delta / view.zoom);
    input.frame(&mut view, vec![button(start + delta, Secondary, true)]);
    input.frame(
        &mut view,
        vec![
            button(start + delta, Secondary, false),
            button(start + delta, Primary, false),
            space(false),
        ],
    );
    assert_eq!(bytes(&view), before);
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn confirmed_pan_only_sends_non_motion_events_to_egui() {
    let (mut view, _, root) = flat_authoring_view();
    let mut input = CanvasInput::new();
    input.frame(&mut view, vec![]);
    let start = view.workbench.canvas_rect.unwrap().center();
    let origin = view.center;
    for mouse in [Secondary, Middle, Primary] {
        input.start(&mut view, mouse, start);
        let step = egui::vec2(16., 8.);
        input.frame(&mut view, vec![Event::MouseMoved(step)]);
        assert!(view.workbench.canvas_drag.confirmed());
        let mut burst = vec![Event::MouseMoved(-step / 1024.); 1024];
        burst.insert(10, Event::PointerMoved(start + step));
        burst.insert(500, space(false));
        input.frame(&mut view, burst);
        assert_eq!(input.ctx.input(|i| i.events.clone()), vec![space(false)]);
        assert_eq!(input.ctx.input(|i| i.pointer.latest_pos()), Some(start));
        assert_eq!(view.center, origin);
        input.release(&mut view, mouse, start);
    }
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn escape_and_second_button_cancel_pan_without_starting_an_edit() {
    let (mut view, _, root) = flat_authoring_view();
    let mut input = CanvasInput::new();
    input.frame(&mut view, vec![]);
    let start = view.workbench.canvas_rect.unwrap().center();
    let before = bytes(&view);
    for mouse in [Secondary, Middle, Primary] {
        for escape in [false, true] {
            input.start(&mut view, mouse, start);
            input.frame(&mut view, vec![Event::MouseMoved(egui::vec2(40., 15.))]);
            let stopped = view.center;
            let interrupt = |pressed| {
                if escape {
                    key(egui::Key::Escape, pressed)
                } else {
                    button(
                        start,
                        if mouse == Primary { Middle } else { Primary },
                        pressed,
                    )
                }
            };
            input.frame(&mut view, vec![interrupt(true)]);
            assert!(!view.pan_active());
            input.frame(
                &mut view,
                vec![
                    Event::PointerMoved(start + egui::vec2(20., 0.)),
                    interrupt(false),
                ],
            );
            input.release(&mut view, mouse, start);
            assert_eq!(view.center, stopped);
            assert_eq!(bytes(&view), before);
        }
    }
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}
