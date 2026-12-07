//! Camera input for the world view: panning, zooming, and the diagnostics
//! overlay toggle.

use crate::drag::Dragging;
use crate::node::WorldView;
use crate::ui::gating::UiPointerState;
#[cfg(target_os = "android")]
use bevy::input::touch::TouchPhase;
use bevy::{
    dev_tools::diagnostics_overlay::DiagnosticsOverlay,
    input::mouse::{MouseButtonInput, MouseWheel},
    prelude::*,
    window::PrimaryWindow,
};
use std::ops::Range;

/// Current zoom level for the camera.
#[derive(Resource, Deref, DerefMut)]
pub struct ZoomLevel(pub f32);

impl Default for ZoomLevel {
    fn default() -> Self {
        Self(1.0)
    }
}

#[derive(Resource, Default)]
pub struct PanningState {
    /// Whether we're actively panning (started panning and haven't released yet)
    pub is_panning: bool,
}

/// Handle touch input for panning on mobile devices
#[cfg(target_os = "android")]
pub fn handle_touch_camera(
    ui_pointer: Res<UiPointerState>,
    windows: Query<&Window>,
    mut touches: MessageReader<TouchInput>,
    mut camera: Query<&mut Transform, With<Camera2d>>,
    mut last_position: Local<Option<Vec2>>,
) {
    // Don't handle touch if the pointer is over blocking UI
    if ui_pointer.over_ui_blocking {
        touches.clear();
        *last_position = None;
        return;
    }

    let Ok(window) = windows.single() else {
        return;
    };

    for touch in touches.read() {
        if touch.phase == TouchPhase::Started {
            *last_position = None;
        }
        if let Some(last_pos) = *last_position {
            if let Ok(mut transform) = camera.single_mut() {
                // Calculate displacement in screen space
                let displacement = touch.position - last_pos;
                // Apply panning (negative Y because screen coords are flipped)
                transform.translation -= Vec3::new(displacement.x, -displacement.y, 0.0);
            }
        }
        *last_position = Some(touch.position);
    }
}

/// Handle pinch-to-zoom gestures on mobile devices using two-finger touch
#[cfg(target_os = "android")]
pub fn handle_touch_zoom(
    ui_pointer: Res<UiPointerState>,
    mut touches: MessageReader<TouchInput>,
    mut zoom_level: ResMut<ZoomLevel>,
    mut camera_query: Query<&mut Projection, With<Camera2d>>,
    mut touch_positions: Local<std::collections::HashMap<u64, Vec2>>,
    mut last_distance: Local<Option<f32>>,
) {
    // Don't handle zoom if the pointer is over blocking UI
    if ui_pointer.over_ui_blocking {
        touches.clear();
        touch_positions.clear();
        *last_distance = None;
        return;
    }

    // Update touch positions
    for touch in touches.read() {
        match touch.phase {
            TouchPhase::Started | TouchPhase::Moved => {
                touch_positions.insert(touch.id, touch.position);
            }
            TouchPhase::Ended | TouchPhase::Canceled => {
                touch_positions.remove(&touch.id);
                if touch_positions.len() < 2 {
                    *last_distance = None;
                }
            }
        }
    }

    // Only process zoom if we have exactly 2 touches
    if touch_positions.len() == 2 {
        let positions: Vec<Vec2> = touch_positions.values().copied().collect();
        let current_distance = positions[0].distance(positions[1]);

        if let Some(prev_distance) = *last_distance {
            // Calculate zoom factor based on distance change
            let distance_ratio = current_distance / prev_distance;
            let zoom_factor = 1.0 / distance_ratio;
            let new_zoom =
                (zoom_level.0 * zoom_factor).clamp(CAMERA_ZOOM_RANGE.start, CAMERA_ZOOM_RANGE.end);

            if let Ok(mut projection) = camera_query.single_mut() {
                if let Projection::Orthographic(ortho) = projection.as_mut() {
                    ortho.scale = new_zoom;
                }
            }

            **zoom_level = new_zoom;
        }

        *last_distance = Some(current_distance);
    } else {
        *last_distance = None;
    }
}

/// How fast the arrow keys move the view, in screen pixels a second whatever
/// the zoom.
const CAMERA_KEYBOARD_PAN_SPEED: f32 = 600.0;
const CAMERA_MOUSE_WHEEL_ZOOM_SPEED: f32 = 0.25;
/// The orthographic scales zooming stays within: the closest view first, then
/// the furthest.
pub const CAMERA_ZOOM_RANGE: Range<f32> = 0.5..2.0;

/// Handle zooming using the mouse wheel or keyboard.
/// Zooms toward the center of the screen by adjusting the orthographic projection scale.
pub fn handle_zoom(
    ui_pointer: Res<UiPointerState>,
    mut mouse_wheel_input: MessageReader<MouseWheel>,
    mut zoom_level: ResMut<ZoomLevel>,
    mut camera_query: Query<(&mut Projection, &Transform), With<Camera2d>>,
) {
    // Native UI captured the pointer (e.g. hovering the minimap or a panel) —
    // don't zoom. Previews use `Pickable::IGNORE`, so zooming over them is allowed.
    if ui_pointer.over_ui_blocking {
        mouse_wheel_input.clear();
        return;
    }

    let mut zoom_delta = 0.0;
    for mouse_wheel_event in mouse_wheel_input.read() {
        zoom_delta -= mouse_wheel_event.y * CAMERA_MOUSE_WHEEL_ZOOM_SPEED;
    }

    if zoom_delta != 0.0 {
        let new_zoom =
            (zoom_level.0 + zoom_delta).clamp(CAMERA_ZOOM_RANGE.start, CAMERA_ZOOM_RANGE.end);

        // Update camera's orthographic projection scale
        // Since we're not adjusting camera position, this naturally zooms toward the center
        if let Ok((mut projection, _transform)) = camera_query.single_mut()
            && let Projection::Orthographic(ortho) = projection.as_mut()
        {
            ortho.scale = new_zoom;
        }

        **zoom_level = new_zoom;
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
    use bevy::window::WindowResolution;
    use std::time::Duration;

    /// The camera input alone, a window, and a camera at orthographic `scale`.
    fn app(scale: f32) -> (App, Entity) {
        let mut app = App::new();
        app.init_resource::<UiPointerState>()
            .init_resource::<PanningState>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<Time>()
            .add_message::<MouseButtonInput>()
            .add_systems(Update, handle_camera);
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
