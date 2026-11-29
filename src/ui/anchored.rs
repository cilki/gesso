//! World-anchored UI: position a UI node so it tracks a world entity on screen.
//!
//! Used for node panels (and, later, anything else that floats next to a graph
//! node).
//! The node's [`Node::left`]/[`Node::top`] follow the target's projected screen
//! position each frame; the node is hidden when the target is off-screen.

use crate::node::WorldView;
use crate::ui::theme::{Role, Theme, ThemedBg, ThemedBorder};
use crate::ui::z;
use bevy::image::Image;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;

/// Anchor a UI node to a world entity's on-screen position, plus a screen-space
/// offset. The node should use `position_type: Absolute`.
#[derive(Component)]
pub struct WorldAnchored {
    /// The world entity to follow.
    pub target: Entity,
    /// Screen-space offset applied after centering horizontally on the target.
    pub offset: Vec2,
    /// Keep the node fully on screen, sliding it back inside the viewport when
    /// following the target exactly would push it out.
    ///
    /// Off for small cards, where a few pixels of drift would read as the card
    /// having come loose from its node; on for anything large enough that
    /// running off the edge would hide real content.
    pub clamp: bool,
}

/// The chrome shared by every card that floats beside a world entity: an
/// absolutely positioned, themed row anchored under `target`.
///
/// Collapsed node panels build on this, so every kind of node gets the same card
/// without each caller rebuilding it. `padding` is a parameter because a card
/// shrinks with the world view's zoom, and the border and fill should not.
pub fn anchored_card(theme: &Theme, target: Entity, offset: Vec2, padding: f32) -> impl Bundle {
    (
        WorldAnchored {
            target,
            offset,
            clamp: false,
        },
        GlobalZIndex(z::ANCHORED),
        Node {
            position_type: PositionType::Absolute,
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            column_gap: Val::Px(padding),
            padding: UiRect::all(Val::Px(padding)),
            border: UiRect::all(Val::Px(1.0)),
            ..default()
        },
        BackgroundColor(theme.color(Role::Panel)),
        ThemedBg(Role::Panel),
        BorderColor::all(theme.color(Role::Border)),
        ThemedBorder(Role::Border),
    )
}

/// A square icon sized for an [`anchored_card`].
pub fn card_icon(image: Handle<Image>, px: f32) -> impl Bundle {
    (
        ImageNode::new(image),
        Node {
            width: Val::Px(px),
            height: Val::Px(px),
            ..default()
        },
    )
}

/// Plugin that runs [`update_world_anchored`] before UI layout.
pub struct AnchoredPlugin;

impl Plugin for AnchoredPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            PostUpdate,
            update_world_anchored.before(bevy::ui::UiSystems::Layout),
        );
    }
}

/// Project each anchored node's target to screen space and reposition it.
pub fn update_world_anchored(
    camera: Query<(&Camera, &GlobalTransform), With<WorldView>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    targets: Query<&GlobalTransform>,
    mut anchored: Query<(&WorldAnchored, &mut Node, &mut Visibility, &ComputedNode)>,
) {
    let Ok((camera, camera_transform)) = camera.single() else {
        return;
    };
    let viewport = windows
        .single()
        .ok()
        .map(|window| Vec2::new(window.width(), window.height()));

    // Nothing is written for a node that is already where it belongs: `bevy_ui`
    // lays a tree out again whenever its `Node` changes, and a panel under a
    // node that isn't moving would otherwise be laid out every frame.
    for (anchor, mut node, mut visibility, computed) in &mut anchored {
        let Ok(target) = targets.get(anchor.target) else {
            visibility.set_if_neq(Visibility::Hidden);
            continue;
        };
        match camera.world_to_viewport(camera_transform, target.translation()) {
            Ok(screen) => {
                let size = computed.size() * computed.inverse_scale_factor();
                let mut position = Vec2::new(
                    screen.x - size.x / 2.0 + anchor.offset.x,
                    screen.y + anchor.offset.y,
                );
                // Clamped after offsetting, so a panel whose node sits at the edge
                // slides inward instead of hanging half off the window. `max(0.0)`
                // on the limit keeps a node larger than the viewport pinned to the
                // top-left rather than flipped past it.
                if anchor.clamp
                    && let Some(viewport) = viewport
                {
                    let margin = Vec2::splat(8.0);
                    let limit = (viewport - size - margin).max(margin);
                    position = position.clamp(margin, limit);
                }
                let (left, top) = (Val::Px(position.x), Val::Px(position.y));
                if node.left != left || node.top != top {
                    node.left = left;
                    node.top = top;
                }
                visibility.set_if_neq(Visibility::Inherited);
            }
            Err(_) => {
                visibility.set_if_neq(Visibility::Hidden);
            }
        }
    }
}

#[cfg(test)]
mod test_anchored {
    use super::*;
    use bevy::camera::{CameraProjection, ComputedCameraValues, RenderTargetInfo};

    /// How many anchored nodes the last `update_world_anchored` wrote to.
    #[derive(Resource, Default)]
    struct Moved(usize);

    type Written = Or<(Changed<Node>, Changed<Visibility>)>;

    fn count_moved(mut moved: ResMut<Moved>, anchored: Query<(), (With<WorldAnchored>, Written)>) {
        moved.0 = anchored.iter().count();
    }

    /// A world view camera looking at the origin through a 1280x720 window,
    /// computed the way the camera systems would have left it.
    fn app() -> App {
        let mut app = App::new();
        app.init_resource::<Moved>()
            .add_systems(Update, (update_world_anchored, count_moved).chain());

        let mut projection = OrthographicProjection::default_2d();
        projection.update(1280.0, 720.0);
        app.world_mut().spawn((
            Camera {
                computed: ComputedCameraValues {
                    clip_from_view: projection.get_clip_from_view(),
                    target_info: Some(RenderTargetInfo {
                        physical_size: UVec2::new(1280, 720),
                        scale_factor: 1.0,
                    }),
                    ..default()
                },
                ..default()
            },
            GlobalTransform::IDENTITY,
            WorldView,
        ));
        app
    }

    /// A target at `(x, y)` and a card anchored 55 pixels under it.
    fn spawn_card(app: &mut App, x: f32, y: f32) -> (Entity, Entity) {
        let target = app
            .world_mut()
            .spawn(GlobalTransform::from_xyz(x, y, 0.0))
            .id();
        let card = app
            .world_mut()
            .spawn((
                WorldAnchored {
                    target,
                    offset: Vec2::new(0.0, 55.0),
                    clamp: false,
                },
                Node::default(),
                Visibility::Inherited,
            ))
            .id();
        (target, card)
    }

    fn place(app: &App, card: Entity) -> (Val, Val, Visibility) {
        let node = app.world().get::<Node>(card).unwrap();
        let visibility = app.world().get::<Visibility>(card).unwrap();
        (node.left, node.top, *visibility)
    }

    #[test]
    fn a_card_follows_its_target_and_is_otherwise_left_alone() {
        let mut app = app();
        // Right of and above the middle of the world, so right of and above the
        // middle of the window.
        let (target, card) = spawn_card(&mut app, 100.0, 50.0);
        app.update();
        assert_eq!(
            place(&app, card),
            (Val::Px(740.0), Val::Px(365.0), Visibility::Inherited)
        );

        // Nothing moved, so nothing is written: a `Node` that changes has its
        // tree laid out again.
        app.update();
        assert_eq!(app.world().resource::<Moved>().0, 0);

        *app.world_mut().get_mut::<GlobalTransform>(target).unwrap() =
            GlobalTransform::from_xyz(-200.0, 50.0, 0.0);
        app.update();
        assert_eq!(app.world().resource::<Moved>().0, 1);
        assert_eq!(
            place(&app, card),
            (Val::Px(440.0), Val::Px(365.0), Visibility::Inherited)
        );
    }

    #[test]
    fn a_card_whose_target_is_gone_is_hidden() {
        let mut app = app();
        let (target, card) = spawn_card(&mut app, 100.0, 50.0);
        app.update();

        app.world_mut().entity_mut(target).despawn();
        app.update();
        assert_eq!(place(&app, card).2, Visibility::Hidden);

        // And stays that way without being told so every frame.
        app.update();
        assert_eq!(app.world().resource::<Moved>().0, 0);
        assert_eq!(place(&app, card).2, Visibility::Hidden);
    }
}
