//! The world view itself: the camera nodes are seen through and the physics
//! they move under.

use crate::input::{
    MousePressed, PanningState, ZoomLevel, handle_camera, handle_zoom, toggle_diagnostics_overlay,
};
use crate::node::WorldView;
use bevy::dev_tools::diagnostics_overlay::DiagnosticsOverlayPlugin;
use bevy::diagnostic::FrameTimeDiagnosticsPlugin;
use bevy::prelude::*;
use bevy_rapier2d::prelude::{NoUserData, RapierConfiguration, RapierPhysicsPlugin};
use bevy_svg::prelude::SvgPlugin;

/// Installs the world view camera, its input handling, and the plugins nodes
/// depend on (physics, SVG rendering, frame diagnostics) where the application
/// hasn't already added them.
pub struct WorldPlugin;

impl Plugin for WorldPlugin {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<RapierPhysicsPlugin<NoUserData>>() {
            app.add_plugins(RapierPhysicsPlugin::<NoUserData>::pixels_per_meter(100.0));
        }
        // FPS/frame-time diagnostics, surfaced by the F3 overlay (see
        // `toggle_diagnostics_overlay`).
        if !app.is_plugin_added::<FrameTimeDiagnosticsPlugin>() {
            app.add_plugins(FrameTimeDiagnosticsPlugin::default());
        }
        if !app.is_plugin_added::<DiagnosticsOverlayPlugin>() {
            app.add_plugins(DiagnosticsOverlayPlugin);
        }
        if !app.is_plugin_added::<SvgPlugin>() {
            app.add_plugins(SvgPlugin);
        }

        app.init_resource::<ZoomLevel>()
            .init_resource::<MousePressed>()
            .init_resource::<PanningState>()
            .add_systems(Startup, setup_world)
            .add_systems(
                Update,
                (
                    // Input handling (desktop)
                    #[cfg(not(target_os = "android"))]
                    handle_zoom,
                    #[cfg(not(target_os = "android"))]
                    handle_camera,
                    // Input handling (mobile)
                    #[cfg(target_os = "android")]
                    crate::input::handle_touch_camera,
                    #[cfg(target_os = "android")]
                    crate::input::handle_touch_zoom,
                    toggle_diagnostics_overlay,
                ),
            );
    }
}

/// Spawn the world view camera and switch gravity off.
pub fn setup_world(mut commands: Commands, mut rapier_config: Query<&mut RapierConfiguration>) {
    // Set zero gravity for floating nodes
    for mut rapier_config in &mut rapier_config {
        rapier_config.gravity = Vec2::ZERO;
    }

    // Spawn main camera with WorldView marker. Mark it as the default UI camera so
    // native bevy_ui always targets it (an application may spawn further,
    // higher-order cameras that would otherwise capture the UI).
    commands.spawn((
        Camera2d,
        WorldView,
        bevy::ui::IsDefaultUiCamera,
        // MSAA makes some Android devices panic, this is under investigation
        // https://github.com/bevyengine/bevy/issues/8229
        #[cfg(target_os = "android")]
        bevy::render::view::Msaa::Off,
    ));
}
