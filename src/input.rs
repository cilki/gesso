//! Camera input for the world view: panning, zooming, and the diagnostics
//! overlay toggle.

use crate::drag::Dragging;
use crate::node::WorldView;
use crate::ui::gating::UiPointerState;
use bevy::{
    dev_tools::diagnostics_overlay::DiagnosticsOverlay,
    input::mouse::{MouseButtonInput, MouseScrollUnit, MouseWheel},
    prelude::*,
    window::PrimaryWindow,
};
use std::ops::Range;

/// How far the world view is zoomed: the scale of its camera's orthographic
/// projection, which is how many world units a screen pixel shows. It grows as
/// the camera pulls out, and is 1 while there is no camera to ask.
pub fn view_scale(view: &Query<&Projection, With<WorldView>>) -> f32 {
    match view.single() {
        Ok(Projection::Orthographic(ortho)) => ortho.scale,
        _ => 1.0,
    }
}

#[derive(Resource, Default)]
pub struct PanningState {
    /// Whether we're actively panning (started panning and haven't released yet)
    pub is_panning: bool,
}

/// The middle of `points`, and how far from it they are, all told.
fn middle_and_spread(points: &[Vec2]) -> (Vec2, f32) {
    let middle = points.iter().sum::<Vec2>() / points.len() as f32;
    let spread = points.iter().map(|point| point.distance(middle)).sum();
    (middle, spread)
}

/// Move the view with the fingers on it: one pans it, and two also zoom it as
/// they part or close.
///
/// What is between the fingers stays between them, at any zoom. A finger that
/// lands on blocking UI is the UI's, and one that lands on the view keeps hold
/// of it even over UI.
pub fn handle_touch(
    ui_pointer: Res<UiPointerState>,
    touches: Res<Touches>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut panning_state: ResMut<PanningState>,
    mut camera: Query<(&mut Transform, &mut Projection), With<WorldView>>,
    // The fingers that have hold of the view, and where each was last frame.
    // `Touch::delta` can't say: it repeats itself in a frame without touch input.
    mut fingers: Local<Vec<(u64, Vec2)>>,
) {
    let held = !fingers.is_empty();
    let (mut before, mut now) = (Vec::new(), Vec::new());
    fingers.retain_mut(|(id, at)| {
        // An id that just landed is another finger, given the id of the last.
        let touch = touches.get_pressed(*id);
        let Some(touch) = touch.filter(|_| !touches.just_pressed(*id)) else {
            return false;
        };
        now.push(touch.position());
        before.push(std::mem::replace(at, touch.position()));
        true
    });
    if held && fingers.is_empty() {
        panning_state.is_panning = false;
    }
    // A finger moves the view from the frame after it lands, so one joining or
    // leaving the others doesn't make it jump.
    if !ui_pointer.over_ui_blocking {
        let landed = touches.iter_just_pressed();
        fingers.extend(landed.map(|touch| (touch.id(), touch.position())));
    }

    if before == now {
        return;
    }
    let Ok(window) = windows.single() else {
        return;
    };
    let Ok((mut transform, mut projection)) = camera.single_mut() else {
        return;
    };
    let Projection::Orthographic(ortho) = projection.as_mut() else {
        return;
    };
    panning_state.is_panning = true;

    let (middle_before, spread_before) = middle_and_spread(&before);
    let (middle, spread) = middle_and_spread(&now);
    let scale = ortho.scale;
    // A lone finger has no spread.
    if spread_before > 0.0 && spread > 0.0 {
        ortho.scale =
            (scale * spread_before / spread).clamp(CAMERA_ZOOM_RANGE.start, CAMERA_ZOOM_RANGE.end);
    }
    let moved =
        from_middle(window, middle_before) * scale - from_middle(window, middle) * ortho.scale;
    transform.translation += moved.extend(0.0);
}

/// Where `at`, in logical pixels of `window`, is from the middle of it, up
/// positive as in the world.
fn from_middle(window: &Window, at: Vec2) -> Vec2 {
    (at - window.size() / 2.0) * Vec2::new(1.0, -1.0)
}

/// How fast the arrow keys move the view, in screen pixels a second whatever
/// the zoom.
const CAMERA_KEYBOARD_PAN_SPEED: f32 = 600.0;
const CAMERA_MOUSE_WHEEL_ZOOM_SPEED: f32 = 0.25;
/// The orthographic scales zooming stays within: the closest view first, then
/// the furthest.
pub const CAMERA_ZOOM_RANGE: Range<f32> = 0.5..2.0;

/// How many pixels of scrolling, which is what a touchpad reports, count for as
/// much as one notch of a wheel.
const PIXELS_PER_NOTCH: f32 = 100.0;

/// How far a wheel message scrolls, in notches of a wheel, up positive.
pub(crate) fn wheel_notches(wheel: &MouseWheel) -> f32 {
    match wheel.unit {
        MouseScrollUnit::Line => wheel.y,
        MouseScrollUnit::Pixel => wheel.y / PIXELS_PER_NOTCH,
    }
}

/// What stays where it is in the window while the wheel zooms.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ZoomAnchor {
    /// The middle of the view.
    #[default]
    Center,
    /// Whatever is under the pointer, so that zooming in on something keeps it
    /// in view wherever in the window it is.
    Pointer,
}

/// Handle zooming using the mouse wheel, around the [`ZoomAnchor`].
pub fn handle_zoom(
    ui_pointer: Res<UiPointerState>,
    anchor: Res<ZoomAnchor>,
    mut mouse_wheel_input: MessageReader<MouseWheel>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut camera_query: Query<(&mut Transform, &mut Projection), With<WorldView>>,
) {
    // Native UI captured the pointer (e.g. hovering the minimap or a panel) —
    // don't zoom. Previews use `Pickable::IGNORE`, so zooming over them is allowed.
    if ui_pointer.over_ui_blocking {
        mouse_wheel_input.clear();
        return;
    }

    let zoom_delta =
        -mouse_wheel_input.read().map(wheel_notches).sum::<f32>() * CAMERA_MOUSE_WHEEL_ZOOM_SPEED;

    if zoom_delta != 0.0
        && let Ok((mut transform, mut projection)) = camera_query.single_mut()
        && let Projection::Orthographic(ortho) = projection.as_mut()
    {
        let before = ortho.scale;
        ortho.scale = (before + zoom_delta).clamp(CAMERA_ZOOM_RANGE.start, CAMERA_ZOOM_RANGE.end);

        // Left alone, the camera zooms around the middle of the view.
        if *anchor == ZoomAnchor::Pointer
            && let Ok(window) = windows.single()
            && let Some(cursor) = window.cursor_position()
        {
            let moved = from_middle(window, cursor) * (before - ortho.scale);
            transform.translation += moved.extend(0.0);
        }
    }
}

/// Handle camera movement (panning) using the mouse or keyboard.
///
/// A pan with the mouse keeps whatever was under the pointer under it, at any
/// zoom. An arrow key moves the view that way across the screen at the same
/// speed at any zoom and frame rate.
#[allow(clippy::too_many_arguments)]
pub fn handle_camera(
    ui_pointer: Res<UiPointerState>,
    keyboard_input: Res<ButtonInput<KeyCode>>,
    time: Res<Time>,
    mut mouse_button_events: MessageReader<MouseButtonInput>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut panning_state: ResMut<PanningState>,
    mut camera: Query<(&mut Transform, &Projection), With<WorldView>>,
    dragged: Query<(), With<Dragging>>,
    // Whether the left button went down somewhere other than blocking UI and
    // hasn't come up yet.
    mut mouse_pressed: Local<bool>,
    // Where the pointer was in the window last frame.
    mut last_cursor: Local<Option<Vec2>>,
) {
    // Don't handle camera movement if the UI captured the pointer/keyboard.
    let ui_wants_pointer = ui_pointer.over_ui_blocking;

    for button_event in mouse_button_events.read() {
        if button_event.button != MouseButton::Left {
            continue;
        }
        if button_event.state.is_pressed() {
            // Only set pressed if the UI doesn't want it initially
            if !ui_wants_pointer {
                *mouse_pressed = true;
            }
        } else {
            // Mouse button released - always clear panning state
            *mouse_pressed = false;
            panning_state.is_panning = false;
        }
    }
    // How far the pointer moved across the window, in pixels, down positive.
    let cursor = windows.single().ok().and_then(Window::cursor_position);
    let motion_delta = match (cursor, std::mem::replace(&mut *last_cursor, cursor)) {
        (Some(now), Some(before)) => now - before,
        _ => Vec2::ZERO,
    };

    let Ok((mut camera_transform, projection)) = camera.single_mut() else {
        return;
    };
    // World units to a screen pixel.
    let scale = match projection {
        Projection::Orthographic(ortho) => ortho.scale,
        _ => 1.0,
    };

    if !ui_pointer.wants_keyboard {
        let mut direction = Vec2::ZERO;
        for (key, toward) in [
            (KeyCode::ArrowUp, Vec2::Y),
            (KeyCode::ArrowDown, Vec2::NEG_Y),
            (KeyCode::ArrowLeft, Vec2::NEG_X),
            (KeyCode::ArrowRight, Vec2::X),
        ] {
            if keyboard_input.pressed(key) {
                direction += toward;
            }
        }
        camera_transform.translation +=
            (direction * CAMERA_KEYBOARD_PAN_SPEED * scale * time.delta_secs()).extend(0.0);
    }

    // Pan while the button is down, unless it is dragging a node. A pan starts
    // only away from UI, but carries on once started even over it.
    if motion_delta != Vec2::ZERO && *mouse_pressed && dragged.is_empty() {
        if !panning_state.is_panning && !ui_wants_pointer {
            panning_state.is_panning = true;
        }
        if panning_state.is_panning {
            camera_transform.translation -= Vec3::new(motion_delta.x, -motion_delta.y, 0.0) * scale;
        }
    }
}

/// Toggle the Bevy diagnostics overlay (FPS / frame time / frame count) with `F3`.
///
/// Spawning a [`DiagnosticsOverlay`] entity creates the overlay window (built by
/// `DiagnosticsOverlayPlugin`); despawning it hides it. `F3` is a function key, so
/// it never collides with focused text input.
pub fn toggle_diagnostics_overlay(
    keyboard: Res<ButtonInput<KeyCode>>,
    mut commands: Commands,
    existing: Query<Entity, With<DiagnosticsOverlay>>,
) {
    if !keyboard.just_pressed(KeyCode::F3) {
        return;
    }
    if let Ok(entity) = existing.single() {
        commands.entity(entity).despawn();
    } else {
        commands.spawn(DiagnosticsOverlay::fps());
    }
}

#[cfg(test)]
mod test_handle_camera {
    use super::*;
    use bevy::input::ButtonState;
    use bevy::input::touch::{TouchPhase, touch_screen_input_system};
    use bevy::window::WindowResolution;
    use std::time::Duration;

    /// The camera input alone, a window, and a camera at orthographic `scale`.
    fn app(scale: f32) -> (App, Entity) {
        let mut app = App::new();
        app.init_resource::<UiPointerState>()
            .init_resource::<PanningState>()
            .init_resource::<ZoomAnchor>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<Time>()
            .init_resource::<Touches>()
            .add_message::<MouseButtonInput>()
            .add_message::<MouseWheel>()
            .add_message::<TouchInput>()
            .add_systems(PreUpdate, touch_screen_input_system)
            .add_systems(Update, (handle_camera, handle_zoom, handle_touch));
        let window = app
            .world_mut()
            .spawn((
                Window {
                    resolution: WindowResolution::new(800, 600),
                    ..default()
                },
                PrimaryWindow,
            ))
            .id();
        app.world_mut().spawn((
            WorldView,
            Transform::default(),
            Projection::Orthographic(OrthographicProjection {
                scale,
                ..OrthographicProjection::default_2d()
            }),
        ));
        app.update();
        (app, window)
    }

    fn camera(app: &mut App) -> Vec2 {
        let world = app.world_mut();
        world
            .query_filtered::<&Transform, With<WorldView>>()
            .single(world)
            .unwrap()
            .translation
            .truncate()
    }

    fn point(app: &mut App, window: Entity, at: Vec2) {
        app.world_mut()
            .get_mut::<Window>(window)
            .unwrap()
            .set_cursor_position(Some(at));
        app.update();
    }

    fn left_button(app: &mut App, window: Entity, state: ButtonState) {
        app.world_mut().write_message(MouseButtonInput {
            button: MouseButton::Left,
            state,
            window,
        });
        app.update();
    }

    #[test]
    fn a_pan_keeps_what_was_under_the_pointer_under_it_at_any_zoom() {
        for scale in [0.5, 1.0, 2.0] {
            let (mut app, window) = app(scale);
            point(&mut app, window, Vec2::new(400.0, 300.0));
            left_button(&mut app, window, ButtonState::Pressed);
            // Right and up across the screen.
            point(&mut app, window, Vec2::new(500.0, 250.0));
            // The world goes with the pointer, so the camera goes the other
            // way, by as much world as that many pixels show.
            assert_eq!(
                camera(&mut app),
                Vec2::new(-100.0, -50.0) * scale,
                "{scale}"
            );

            // Moving the pointer once the button is up leaves the view be.
            left_button(&mut app, window, ButtonState::Released);
            point(&mut app, window, Vec2::new(100.0, 100.0));
            assert_eq!(
                camera(&mut app),
                Vec2::new(-100.0, -50.0) * scale,
                "{scale}"
            );
        }
    }

    fn zoom(app: &mut App) -> f32 {
        let world = app.world_mut();
        let mut view = world.query_filtered::<&Projection, With<WorldView>>();
        match view.single(world).unwrap() {
            Projection::Orthographic(ortho) => ortho.scale,
            _ => unreachable!(),
        }
    }

    fn scroll(app: &mut App, window: Entity, unit: MouseScrollUnit, y: f32) {
        app.world_mut().write_message(MouseWheel {
            unit,
            x: 0.0,
            y,
            window,
            phase: TouchPhase::Moved,
        });
        app.update();
    }

    #[test]
    fn a_zoom_keeps_its_anchor_where_it_is() {
        // Right of the middle of the window and above it.
        let from_middle = Vec2::new(300.0, 200.0);
        for anchor in [ZoomAnchor::Center, ZoomAnchor::Pointer] {
            let (mut app, window) = app(1.0);
            app.insert_resource(anchor);
            point(&mut app, window, Vec2::new(700.0, 100.0));
            // In to the limit, past it, and out again to the other one.
            for notches in [1.0, 5.0, 1.0, -3.0, -9.0, -1.0] {
                scroll(&mut app, window, MouseScrollUnit::Line, notches);
                let kept = match anchor {
                    ZoomAnchor::Center => Vec2::ZERO,
                    ZoomAnchor::Pointer => from_middle,
                };
                let now_at = camera(&mut app) + kept * zoom(&mut app);
                assert!(
                    now_at.distance(kept) < 1e-3,
                    "{anchor:?}, {notches}: {now_at}"
                );
            }
            assert_eq!(zoom(&mut app), CAMERA_ZOOM_RANGE.end);
        }
    }

    #[test]
    fn a_touchpad_zooms_by_how_far_it_scrolled() {
        let (mut app, window) = app(1.0);
        // The first bit of a swipe, which is no reason to go to the limit.
        scroll(&mut app, window, MouseScrollUnit::Pixel, 10.0);
        assert!((zoom(&mut app) - 0.975).abs() < 1e-4);
        // All of it is worth a notch of a wheel.
        scroll(&mut app, window, MouseScrollUnit::Pixel, 90.0);
        let swiped = zoom(&mut app);
        scroll(&mut app, window, MouseScrollUnit::Line, -1.0);
        scroll(&mut app, window, MouseScrollUnit::Line, 1.0);
        assert!((zoom(&mut app) - swiped).abs() < 1e-4);
        assert!((swiped - 0.75).abs() < 1e-4);
    }

    /// Have each finger do something, all in one frame.
    fn touch(app: &mut App, window: Entity, fingers: &[(u64, TouchPhase, Vec2)]) {
        for &(id, phase, position) in fingers {
            app.world_mut().write_message(TouchInput {
                phase,
                position,
                window,
                force: None,
                id,
            });
        }
        app.update();
    }

    /// What is in the world at a point of the 800x600 window.
    fn world_at(app: &mut App, at: Vec2) -> Vec2 {
        camera(app) + (at - Vec2::new(400.0, 300.0)) * Vec2::new(1.0, -1.0) * zoom(app)
    }

    fn is_panning(app: &App) -> bool {
        app.world().resource::<PanningState>().is_panning
    }

    #[test]
    fn a_finger_pans_what_is_under_it_at_any_zoom() {
        use TouchPhase::*;
        for scale in [0.5, 1.0, 2.0] {
            let (mut app, window) = app(scale);
            touch(&mut app, window, &[(7, Started, Vec2::new(400.0, 300.0))]);
            assert!(!is_panning(&app), "a tap takes hold of the view");
            touch(&mut app, window, &[(7, Moved, Vec2::new(450.0, 280.0))]);
            touch(&mut app, window, &[(7, Moved, Vec2::new(500.0, 250.0))]);
            let moved = Vec2::new(-100.0, -50.0) * scale;
            assert_eq!(camera(&mut app), moved, "{scale}");
            assert_eq!(zoom(&mut app), scale);
            assert!(is_panning(&app));

            // Resting where it is, it leaves the view there.
            app.update();
            app.update();
            assert_eq!(camera(&mut app), moved, "{scale}");

            // The next finger has the same id, as they do on some platforms,
            // and lands before the frame is over.
            let next = Vec2::new(100.0, 100.0);
            touch(
                &mut app,
                window,
                &[(7, Ended, Vec2::new(500.0, 250.0)), (7, Started, next)],
            );
            app.update();
            assert_eq!(camera(&mut app), moved, "{scale}");
            touch(&mut app, window, &[(7, Ended, next)]);
            assert!(!is_panning(&app));
        }
    }

    #[test]
    fn two_fingers_keep_what_is_under_them() {
        use TouchPhase::*;
        let (mut app, window) = app(1.0);
        let (left, right) = (Vec2::new(500.0, 200.0), Vec2::new(600.0, 200.0));
        touch(&mut app, window, &[(0, Started, left)]);
        // The second landing doesn't move anything.
        touch(&mut app, window, &[(1, Started, right)]);
        app.update();
        assert_eq!((camera(&mut app), zoom(&mut app)), (Vec2::ZERO, 1.0));

        // Apart and across at once.
        let under = [world_at(&mut app, left), world_at(&mut app, right)];
        let (left, right) = (Vec2::new(420.0, 260.0), Vec2::new(580.0, 260.0));
        touch(&mut app, window, &[(0, Moved, left), (1, Moved, right)]);
        assert!((zoom(&mut app) - 100.0 / 160.0).abs() < 1e-4);
        for (at, under) in [left, right].into_iter().zip(under) {
            let now = world_at(&mut app, at);
            assert!(now.distance(under) < 1e-2, "{now} was {under}");
        }

        // No further in than the wheel goes, still around the fingers.
        let under = world_at(&mut app, Vec2::new(500.0, 260.0));
        let (left, right) = (Vec2::new(300.0, 260.0), Vec2::new(700.0, 260.0));
        touch(&mut app, window, &[(0, Moved, left), (1, Moved, right)]);
        assert_eq!(zoom(&mut app), CAMERA_ZOOM_RANGE.start);
        assert!(world_at(&mut app, Vec2::new(500.0, 260.0)).distance(under) < 1e-2);

        // One lifted, the other goes on panning from where it is.
        let before = camera(&mut app);
        touch(&mut app, window, &[(0, Ended, left)]);
        assert_eq!(camera(&mut app), before);
        assert!(is_panning(&app));
        touch(&mut app, window, &[(1, Moved, right + Vec2::X * 10.0)]);
        assert_eq!(camera(&mut app), before - Vec2::X * 5.0);
        touch(&mut app, window, &[(1, Ended, right)]);
        assert!(!is_panning(&app));
    }

    #[test]
    fn a_finger_belongs_to_what_it_landed_on() {
        use TouchPhase::*;
        let (mut app, window) = app(1.0);
        let over_ui = |app: &mut App, over: bool| {
            app.world_mut()
                .resource_mut::<UiPointerState>()
                .over_ui_blocking = over;
        };
        let (from, to) = (Vec2::new(400.0, 300.0), Vec2::new(300.0, 300.0));
        // Off a panel and onto the view.
        over_ui(&mut app, true);
        touch(&mut app, window, &[(0, Started, from)]);
        over_ui(&mut app, false);
        touch(&mut app, window, &[(0, Moved, to)]);
        assert_eq!(camera(&mut app), Vec2::ZERO);
        touch(&mut app, window, &[(0, Ended, to)]);

        // Off the view and onto a panel.
        touch(&mut app, window, &[(1, Started, from)]);
        over_ui(&mut app, true);
        touch(&mut app, window, &[(1, Moved, to)]);
        assert_eq!(camera(&mut app), Vec2::new(100.0, 0.0));
    }

    #[test]
    fn an_arrow_key_moves_the_view_that_way() {
        for scale in [0.5, 2.0] {
            let (mut app, _) = app(scale);
            let hold = |app: &mut App, key: KeyCode| {
                let before = camera(app);
                app.world_mut()
                    .resource_mut::<ButtonInput<KeyCode>>()
                    .press(key);
                app.world_mut()
                    .resource_mut::<Time>()
                    .advance_by(Duration::from_millis(100));
                app.update();
                app.world_mut()
                    .resource_mut::<ButtonInput<KeyCode>>()
                    .release(key);
                // A tenth of a second's worth of screen, in world units.
                (camera(app) - before) / (CAMERA_KEYBOARD_PAN_SPEED * 0.1 * scale)
            };
            let close = |moved: Vec2, toward: Vec2| (moved - toward).length() < 1e-4;
            assert!(close(hold(&mut app, KeyCode::ArrowUp), Vec2::Y), "{scale}");
            assert!(
                close(hold(&mut app, KeyCode::ArrowDown), Vec2::NEG_Y),
                "{scale}"
            );
            assert!(
                close(hold(&mut app, KeyCode::ArrowLeft), Vec2::NEG_X),
                "{scale}"
            );
            assert!(
                close(hold(&mut app, KeyCode::ArrowRight), Vec2::X),
                "{scale}"
            );
        }
    }
}
