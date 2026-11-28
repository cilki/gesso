//! Camera input for the world view: panning, zooming, and the diagnostics
//! overlay toggle.

use crate::ui::gating::UiPointerState;
#[cfg(target_os = "android")]
use bevy::input::touch::TouchPhase;
use bevy::{
    dev_tools::diagnostics_overlay::DiagnosticsOverlay,
    input::mouse::{MouseButtonInput, MouseMotion, MouseWheel},
    prelude::*,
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
pub struct MousePressed(pub bool);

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

const CAMERA_KEYBOARD_ZOOM_SPEED: f32 = 1.0;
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
pub fn handle_camera(
    ui_pointer: Res<UiPointerState>,
    keyboard_input: Res<ButtonInput<KeyCode>>,
    mut mouse_button_events: MessageReader<MouseButtonInput>,
    mut mouse_motion_events: MessageReader<MouseMotion>,
    mut mouse_pressed: ResMut<MousePressed>,
    mut panning_state: ResMut<PanningState>,
    mut cameras: Query<&mut Transform, With<Camera2d>>,
    drag_state: Res<super::drag::DragState>,
) {
    // Don't handle camera movement if the UI captured the pointer/keyboard.
    let ui_wants_keyboard = ui_pointer.wants_keyboard;
    let ui_wants_pointer = ui_pointer.over_ui_blocking;

    // Update transforms.
    for mut camera_transform in cameras.iter_mut() {
        // Handle keyboard events only if the UI doesn't want them
        if !ui_wants_keyboard {
            if keyboard_input.pressed(KeyCode::ArrowUp) {
                camera_transform.translation.y -= CAMERA_KEYBOARD_ZOOM_SPEED;
            }
            if keyboard_input.pressed(KeyCode::ArrowLeft) {
                camera_transform.translation.x -= CAMERA_KEYBOARD_ZOOM_SPEED;
            }
            if keyboard_input.pressed(KeyCode::ArrowDown) {
                camera_transform.translation.y += CAMERA_KEYBOARD_ZOOM_SPEED;
            }
            if keyboard_input.pressed(KeyCode::ArrowRight) {
                camera_transform.translation.x += CAMERA_KEYBOARD_ZOOM_SPEED;
            }
        }

        // Process mouse button events
        for button_event in mouse_button_events.read() {
            if button_event.button != MouseButton::Left {
                continue;
            }

            if button_event.state.is_pressed() {
                // Mouse button pressed
                if !ui_wants_pointer {
                    // Only set pressed if the UI doesn't want it initially
                    *mouse_pressed = MousePressed(true);
                }
            } else {
                // Mouse button released - always clear panning state
                *mouse_pressed = MousePressed(false);
                panning_state.is_panning = false;
            }
        }

        // Handle mouse motion for panning
        let motion_delta = mouse_motion_events
            .read()
            .fold(Vec2::ZERO, |acc, mouse_motion| acc + mouse_motion.delta);

        if motion_delta != Vec2::ZERO {
            // Check if we should start or continue panning
            if mouse_pressed.0 && drag_state.dragging_entity.is_none() {
                if !panning_state.is_panning && !ui_wants_pointer {
                    // Start panning (mouse is pressed, not over UI initially, and not dragging a node)
                    panning_state.is_panning = true;
                }

                // Continue panning once started, even if pointer crosses over UI
                if panning_state.is_panning {
                    camera_transform.translation -= Vec3::new(motion_delta.x, -motion_delta.y, 0.0);
                }
            }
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
