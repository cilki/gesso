//! Minimap: a small bottom-right overview of the node graph with a rectangle
//! showing the current camera viewport.
//!
//! The minimap is a `bevy_ui` panel node, each world node is drawn as a small
//! absolutely-positioned dot child, and the viewport rectangle is a bordered
//! child node. Each frame the dots and the rectangle are moved to where they
//! belong, and nothing is written for one that is already there: `bevy_ui`
//! lays a tree out again whenever a `Node` in it changes, and the minimap of
//! a world that has come to rest shouldn't be laid out every frame.

use crate::node::{NodeId, WorldView};
use crate::ui::gating::BlocksWorldInput;
use crate::ui::z;
use bevy::prelude::*;

/// Half-extent of the fixed world area shown by the minimap, in world units.
const FIXED_WORLD: f32 = 2000.0;

/// Marker for the minimap panel.
#[derive(Component)]
pub struct Minimap;

/// Marker for a node dot inside the minimap.
#[derive(Component)]
pub struct MinimapDot;

/// Marker for the camera-viewport rectangle inside the minimap.
#[derive(Component)]
pub struct MinimapViewportRect;

/// Resource controlling minimap size and placement.
#[derive(Resource)]
pub struct MinimapViewport {
    pub width: f32,
    pub height: f32,
    /// Offset from the bottom-right corner of the window.
    pub bottom_right_offset: Vec2,
}

impl MinimapViewport {
    /// Responsive minimap dimensions based on window size.
    pub fn from_window_size(window_width: f32, window_height: f32) -> Self {
        let is_mobile = window_width < 800.0;
        if is_mobile {
            Self {
                width: (window_width * 0.25).max(120.0),
                height: (window_height * 0.15).max(90.0),
                bottom_right_offset: Vec2::new(5.0, 5.0),
            }
        } else {
            Self::default()
        }
    }
}

impl Default for MinimapViewport {
    fn default() -> Self {
        Self {
            width: 200.0,
            height: 150.0,
            bottom_right_offset: Vec2::new(10.0, 10.0),
        }
    }
}

/// Spawn the minimap panel and its (initially empty) viewport rectangle.
pub fn spawn_minimap(mut commands: Commands, viewport: Res<MinimapViewport>) {
    commands.spawn((
        Minimap,
        BlocksWorldInput,
        GlobalZIndex(z::CHROME),
        Node {
            position_type: PositionType::Absolute,
            right: Val::Px(viewport.bottom_right_offset.x),
            bottom: Val::Px(viewport.bottom_right_offset.y),
            width: Val::Px(viewport.width),
            height: Val::Px(viewport.height),
            border: UiRect::all(Val::Px(1.0)),
            overflow: Overflow::clip(),
            ..default()
        },
        BackgroundColor(Color::srgb_u8(20, 20, 20).with_alpha(0.78)),
        BorderColor::all(Color::srgb_u8(60, 60, 60)),
        children![(
            MinimapViewportRect,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Px(0.0),
                height: Val::Px(0.0),
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            BorderColor::all(Color::srgb_u8(255, 200, 0)),
        )],
    ));
}

/// Every dot, to move it. The `Without` is what keeps this `Node` access apart
/// from the viewport rectangle's.
type Dots<'w, 's> =
    Query<'w, 's, (Entity, &'static mut Node), (With<MinimapDot>, Without<MinimapViewportRect>)>;

/// Keep a dot on every visible node and the viewport rectangle on the camera.
///
/// Dots are all alike, so they are handed out to the nodes in whatever order
/// both come: one is spawned only when there are more nodes than dots, and
/// despawned only when there are fewer.
pub fn update_minimap(
    mut commands: Commands,
    viewport: Res<MinimapViewport>,
    panel_query: Query<Entity, With<Minimap>>,
    mut dots_query: Dots,
    nodes_query: Query<(&Transform, Option<&Visibility>), With<NodeId>>,
    camera_query: Query<(&Transform, &Projection), With<WorldView>>,
    mut rect_query: Query<&mut Node, (With<MinimapViewportRect>, Without<MinimapDot>)>,
) {
    let Ok(panel) = panel_query.single() else {
        return;
    };

    let world_span = FIXED_WORLD * 2.0;
    let scale = (viewport.width / world_span).min(viewport.height / world_span) * 0.9;
    // World (Y up) to minimap-local pixels (Y down), relative to the panel.
    let to_local = |wx: f32, wy: f32| -> (f32, f32) {
        ((wx + FIXED_WORLD) * scale, (FIXED_WORLD - wy) * scale)
    };

    let mut dots = dots_query.iter_mut();
    for (transform, visibility) in nodes_query.iter() {
        // Hidden nodes get no dot either.
        if visibility == Some(&Visibility::Hidden) {
            continue;
        }
        let pos = transform.translation;
        let (lx, ly) = to_local(pos.x, pos.y);
        let (left, top) = (Val::Px(lx - 3.0), Val::Px(ly - 3.0));
        match dots.next() {
            Some((_, mut node)) => {
                if node.left != left || node.top != top {
                    node.left = left;
                    node.top = top;
                }
            }
            None => {
                commands.entity(panel).with_children(|parent| {
                    parent.spawn((
                        MinimapDot,
                        Node {
                            position_type: PositionType::Absolute,
                            left,
                            top,
                            width: Val::Px(6.0),
                            height: Val::Px(6.0),
                            ..default()
                        },
                        BackgroundColor(Color::srgb_u8(100, 150, 255)),
                    ));
                });
            }
        }
    }
    // More dots than there are nodes to put them on.
    for (dot, _) in dots {
        commands.entity(dot).despawn();
    }

    // Reposition the camera viewport rectangle.
    if let Ok((cam_tf, Projection::Orthographic(ortho))) = camera_query.single() {
        let cam = cam_tf.translation.truncate();
        // `area` is what the camera sees around itself in world units, so the
        // zoom is already in it.
        let (lx, ly) = to_local(cam.x + ortho.area.min.x, cam.y + ortho.area.max.y);
        let (rx, ry) = to_local(cam.x + ortho.area.max.x, cam.y + ortho.area.min.y);
        if let Ok(mut node) = rect_query.single_mut() {
            // A view that runs off the top or the left is drawn from that edge,
            // and is that much smaller: the far corner stays where it is. The
            // panel clips what runs off the other two edges.
            let (left, top) = (lx.max(0.0), ly.max(0.0));
            let wanted = [
                Val::Px(left),
                Val::Px(top),
                Val::Px((rx - left).max(0.0)),
                Val::Px((ry - top).max(0.0)),
            ];
            if [node.left, node.top, node.width, node.height] != wanted {
                [node.left, node.top, node.width, node.height] = wanted;
            }
        }
    }
}

/// Resize the minimap when the window is resized.
pub fn update_responsive_ui(
    mut minimap_viewport: ResMut<MinimapViewport>,
    windows: Query<&Window, Changed<Window>>,
) {
    for window in windows.iter() {
        let window_size = Vec2::new(window.width(), window.height());

        // Update minimap viewport for new window size
        *minimap_viewport = MinimapViewport::from_window_size(window_size.x, window_size.y);
    }
}

/// Installs the minimap.
pub struct MinimapPlugin;

impl Plugin for MinimapPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MinimapViewport>()
            .add_systems(Startup, spawn_minimap)
            .add_systems(Update, (update_minimap, update_responsive_ui));
    }
}

#[cfg(test)]
mod test_minimap {
    use super::*;

    /// How many dots had their `Node` written by the last `update_minimap`.
    #[derive(Resource, Default)]
    struct Moved(usize);

    fn count_moved(mut moved: ResMut<Moved>, dots: Query<(), (With<MinimapDot>, Changed<Node>)>) {
        moved.0 = dots.iter().count();
    }

    /// A minimap panel in a world with nothing else in it.
    fn app() -> App {
        let mut app = App::new();
        app.init_resource::<MinimapViewport>()
            .init_resource::<Moved>()
            .add_systems(Update, (update_minimap, count_moved).chain());
        app.world_mut().spawn((Minimap, Node::default()));
        app
    }

    fn spawn_node(app: &mut App, id: u64, x: f32, y: f32) -> Entity {
        app.world_mut()
            .spawn((
                NodeId(id),
                Transform::from_xyz(x, y, 0.0),
                Visibility::Inherited,
            ))
            .id()
    }

    /// Every dot and where it is, sorted so the order dots come in doesn't
    /// matter.
    fn dots(app: &mut App) -> Vec<(Entity, [f32; 2])> {
        let world = app.world_mut();
        let panel = world
            .query_filtered::<Entity, With<Minimap>>()
            .single(world)
            .unwrap();
        let mut dots: Vec<(Entity, [f32; 2])> = world
            .query_filtered::<(Entity, &Node, &ChildOf), With<MinimapDot>>()
            .iter(world)
            .map(|(entity, node, parent)| {
                assert_eq!(parent.parent(), panel, "a dot is outside the minimap");
                let (Val::Px(left), Val::Px(top)) = (node.left, node.top) else {
                    panic!("a dot isn't placed in pixels: {node:?}");
                };
                (entity, [left, top])
            })
            .collect();
        dots.sort_by(|a, b| a.1[0].total_cmp(&b.1[0]));
        dots
    }

    /// Where the world's `(x, y)` is in the default viewport.
    fn local(x: f32, y: f32) -> [f32; 2] {
        let viewport = MinimapViewport::default();
        let scale = viewport.width.min(viewport.height) / (FIXED_WORLD * 2.0) * 0.9;
        [(x + FIXED_WORLD) * scale, (FIXED_WORLD - y) * scale]
    }

    /// Where the dot for a node at `(x, y)` goes in the default viewport.
    fn dot_at(x: f32, y: f32) -> [f32; 2] {
        local(x, y).map(|px| px - 3.0)
    }

    #[test]
    fn every_visible_node_gets_a_dot() {
        let mut app = app();
        spawn_node(&mut app, 1, -1000.0, 0.0);
        spawn_node(&mut app, 2, 0.0, 500.0);
        let hidden = spawn_node(&mut app, 3, 1000.0, 0.0);
        app.world_mut()
            .entity_mut(hidden)
            .insert(Visibility::Hidden);
        app.update();

        let places: Vec<[f32; 2]> = dots(&mut app).into_iter().map(|(_, at)| at).collect();
        assert_eq!(places, [dot_at(-1000.0, 0.0), dot_at(0.0, 500.0)]);
    }

    #[test]
    fn a_world_at_rest_leaves_its_dots_alone() {
        let mut app = app();
        let node = spawn_node(&mut app, 1, -1000.0, 0.0);
        spawn_node(&mut app, 2, 0.0, 500.0);
        // One frame to spawn the dots, one for their spawning to stop counting
        // as a change.
        app.update();
        app.update();
        let before = dots(&mut app);

        app.update();
        // The same entities, and not one of them written to: a `Node` that
        // changes has its whole tree laid out again.
        assert_eq!(dots(&mut app), before);
        assert_eq!(app.world().resource::<Moved>().0, 0);

        // A node that moves takes its dot with it, and only its own.
        app.world_mut()
            .entity_mut(node)
            .get_mut::<Transform>()
            .unwrap()
            .translation
            .x = -500.0;
        app.update();
        assert_eq!(app.world().resource::<Moved>().0, 1);
        let after = dots(&mut app);
        assert_eq!(after[0], (before[0].0, dot_at(-500.0, 0.0)));
        assert_eq!(after[1], before[1]);
    }

    #[test]
    fn dots_come_and_go_with_their_nodes() {
        let mut app = app();
        let first = spawn_node(&mut app, 1, -1000.0, 0.0);
        let second = spawn_node(&mut app, 2, 0.0, 500.0);
        app.update();
        assert_eq!(dots(&mut app).len(), 2);

        // Hiding a node takes its dot away, and the one left is where the
        // node still showing is.
        app.world_mut().entity_mut(first).insert(Visibility::Hidden);
        app.update();
        let places: Vec<[f32; 2]> = dots(&mut app).into_iter().map(|(_, at)| at).collect();
        assert_eq!(places, [dot_at(0.0, 500.0)]);

        app.world_mut().entity_mut(second).despawn();
        app.update();
        assert!(dots(&mut app).is_empty());

        // And a node that appears gets one.
        spawn_node(&mut app, 3, 1000.0, -500.0);
        app.world_mut()
            .entity_mut(first)
            .insert(Visibility::Inherited);
        app.update();
        let places: Vec<[f32; 2]> = dots(&mut app).into_iter().map(|(_, at)| at).collect();
        assert_eq!(places, [dot_at(-1000.0, 0.0), dot_at(1000.0, -500.0)]);
    }

    /// Where the viewport rectangle is after a frame with the camera at
    /// `(x, y)`, looking at an 800 by 600 window at `zoom`: left, top, width
    /// and height.
    fn rect_for_camera(x: f32, y: f32, zoom: f32) -> [f32; 4] {
        use bevy::camera::CameraProjection;

        let mut app = app();
        app.world_mut()
            .spawn((MinimapViewportRect, Node::default()));
        let mut ortho = OrthographicProjection::default_2d();
        ortho.scale = zoom;
        // What Bevy does with the window's size each frame, which is where
        // `area` comes from.
        ortho.update(800.0, 600.0);
        app.world_mut().spawn((
            WorldView,
            Transform::from_xyz(x, y, 0.0),
            Projection::Orthographic(ortho),
        ));
        app.update();

        let world = app.world_mut();
        let node = world
            .query_filtered::<&Node, With<MinimapViewportRect>>()
            .single(world)
            .unwrap();
        [node.left, node.top, node.width, node.height].map(|val| match val {
            Val::Px(px) => px,
            other => panic!("the rectangle isn't placed in pixels: {other:?}"),
        })
    }

    /// The rectangle from the world's `(left, top)` to its `(right, bottom)`
    /// in the default viewport: left, top, width and height.
    fn rect_around(left: f32, top: f32, right: f32, bottom: f32) -> [f32; 4] {
        let [l, t] = local(left, top);
        let [r, b] = local(right, bottom);
        [l, t, r - l, b - t]
    }

    #[test]
    fn the_viewport_rectangle_is_what_the_camera_sees() {
        // An 800 by 600 window shows that much of the world at a zoom of 1,
        // twice as much pulled out to 2 and half as much pushed in to 0.5.
        assert_eq!(
            rect_for_camera(500.0, -200.0, 1.0),
            rect_around(100.0, 100.0, 900.0, -500.0)
        );
        assert_eq!(
            rect_for_camera(500.0, -200.0, 2.0),
            rect_around(-300.0, 400.0, 1300.0, -800.0)
        );
        assert_eq!(
            rect_for_camera(500.0, -200.0, 0.5),
            rect_around(300.0, -50.0, 700.0, -350.0)
        );
    }

    #[test]
    fn a_view_off_the_edge_keeps_its_far_corner() {
        // The view spans -2600..-1000 across and 2400..1200 down, and the
        // minimap starts at -2000 and 2000: the rectangle starts at the
        // minimap's corner and still ends where the view does.
        assert_eq!(
            rect_for_camera(-1800.0, 1800.0, 2.0),
            rect_around(-FIXED_WORLD, FIXED_WORLD, -1000.0, 1200.0)
        );
    }
}
