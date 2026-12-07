//! Minimap: a small bottom-right overview of the node graph with a rectangle
//! showing the current camera viewport.
//!
//! The minimap is a `bevy_ui` panel node, each world node is drawn as a small
//! absolutely-positioned dot child, and the viewport rectangle is a bordered
//! child node. Each frame the dots and the rectangle are moved to where they
//! belong, and nothing is written for one that is already there: `bevy_ui`
//! lays a tree out again whenever a `Node` in it changes, and the minimap of
//! a world that has come to rest shouldn't be laid out every frame.
//!
//! The panel is sized for the window, so that a narrow one (a phone) isn't
//! half covered by it: `update_responsive_ui` picks the size, `fit_minimap`
//! gives it to the panel, and `update_minimap` draws the map to it.

use crate::node::{NodeId, WorldView};
use crate::ui::gating::BlocksWorldInput;
use crate::ui::z;
use bevy::prelude::*;

/// Half-extent of the square around the world's origin that the minimap is
/// scaled to show, in world units. A panel that isn't square shows more than
/// this along its longer side, and a node further out than this widens it to
/// take that node in.
const FIXED_WORLD: f32 = 2000.0;

/// How thick the panel's border is, in pixels.
const BORDER: f32 = 1.0;

/// How many dots fit side by side along the panel's shorter side, which makes
/// a dot 6 pixels across in the default panel. In a smaller panel the nodes
/// are drawn closer together, and dots that stayed 6 pixels would run into
/// each other.
const DOTS_ACROSS: f32 = 25.0;

/// Marker for the minimap panel.
#[derive(Component)]
pub struct Minimap;

/// Marker for a node dot inside the minimap.
#[derive(Component)]
pub struct MinimapDot;

/// Marker for the camera-viewport rectangle inside the minimap.
#[derive(Component)]
pub struct MinimapViewportRect;

/// The smallest window, in logical pixels, that gets the minimap at its full
/// size: there the panel is a quarter of the window's width, or three tenths
/// of its height. A window that is narrower or shorter gets the minimap scaled
/// down by as much as it falls short.
const ROOMY_WINDOW: Vec2 = Vec2::new(800.0, 500.0);

/// The least the minimap is scaled down to. Any smaller and the map is too
/// small to tell its dots apart, so a window under 480 pixels wide gives up
/// more than a quarter of its width instead.
const SMALLEST: f32 = 0.6;

/// Resource controlling minimap size and placement. The panel follows it, and
/// `update_responsive_ui` sets it from the window whenever the window changes.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct MinimapViewport {
    pub width: f32,
    pub height: f32,
    /// Offset from the bottom-right corner of the window.
    pub bottom_right_offset: Vec2,
}

impl MinimapViewport {
    /// The minimap for a window of this size, in logical pixels: the default
    /// on a window with room for it, and the same thing scaled down, margin
    /// included, on one that is narrow or short (a phone, either way up).
    pub fn from_window_size(window_width: f32, window_height: f32) -> Self {
        let full = Self::default();
        let fit = (window_width / ROOMY_WINDOW.x)
            .min(window_height / ROOMY_WINDOW.y)
            .clamp(SMALLEST, 1.0);
        Self {
            width: (full.width * fit).round(),
            height: (full.height * fit).round(),
            bottom_right_offset: (full.bottom_right_offset * fit).round(),
        }
    }

    /// Where the panel goes and how big it is: its `right`, `bottom`, `width`
    /// and `height`.
    fn frame(&self) -> [Val; 4] {
        [
            Val::Px(self.bottom_right_offset.x),
            Val::Px(self.bottom_right_offset.y),
            Val::Px(self.width),
            Val::Px(self.height),
        ]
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
    let [right, bottom, width, height] = viewport.frame();
    commands.spawn((
        Minimap,
        BlocksWorldInput,
        GlobalZIndex(z::CHROME),
        Node {
            position_type: PositionType::Absolute,
            right,
            bottom,
            width,
            height,
            border: UiRect::all(Val::Px(BORDER)),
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

    // How far from the origin the map reaches each way: the fixed square, or
    // further where a node is. The panel clips anything past its edge, so a
    // dot left there would be lost, and an estate bigger than the square would
    // fill the panel with no edge to show where it ends.
    let reach = nodes_query
        .iter()
        .filter(|(_, visibility)| *visibility != Some(&Visibility::Hidden))
        .fold(Vec2::splat(FIXED_WORLD), |reach, (transform, _)| {
            reach.max(transform.translation.truncate().abs())
        });
    let scale = (viewport.width / (reach.x * 2.0)).min(viewport.height / (reach.y * 2.0)) * 0.9;
    // The world's origin goes in the middle of the panel. What is in the
    // panel is placed from the inside of its border.
    let center = Vec2::new(viewport.width, viewport.height) / 2.0 - BORDER;
    // World (Y up) to minimap-local pixels (Y down), relative to the panel.
    let to_local =
        |wx: f32, wy: f32| -> (f32, f32) { (center.x + wx * scale, center.y - wy * scale) };

    let dot = viewport.width.min(viewport.height) / DOTS_ACROSS;
    let mut dots = dots_query.iter_mut();
    for (transform, visibility) in nodes_query.iter() {
        // Hidden nodes get no dot either.
        if visibility == Some(&Visibility::Hidden) {
            continue;
        }
        let pos = transform.translation;
        let (lx, ly) = to_local(pos.x, pos.y);
        let wanted = [
            Val::Px(lx - dot / 2.0),
            Val::Px(ly - dot / 2.0),
            Val::Px(dot),
            Val::Px(dot),
        ];
        match dots.next() {
            Some((_, mut node)) => {
                if [node.left, node.top, node.width, node.height] != wanted {
                    [node.left, node.top, node.width, node.height] = wanted;
                }
            }
            None => {
                let [left, top, width, height] = wanted;
                commands.entity(panel).with_children(|parent| {
                    parent.spawn((
                        MinimapDot,
                        Node {
                            position_type: PositionType::Absolute,
                            left,
                            top,
                            width,
                            height,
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

/// Size the minimap for the window whenever the window is resized.
pub fn update_responsive_ui(
    mut minimap_viewport: ResMut<MinimapViewport>,
    windows: Query<&Window, Changed<Window>>,
) {
    for window in windows.iter() {
        // A window changes for more than its size (the pointer moving over it
        // is a change), and the minimap is only another one for a new size.
        minimap_viewport.set_if_neq(MinimapViewport::from_window_size(
            window.width(),
            window.height(),
        ));
    }
}

/// Keep the panel where the `MinimapViewport` says, and the size it says.
///
/// `spawn_minimap` only knows the viewport there was at startup, which is
/// before the window has had a say in it.
pub fn fit_minimap(
    viewport: Res<MinimapViewport>,
    mut panel_query: Query<&mut Node, With<Minimap>>,
) {
    let wanted = viewport.frame();
    for mut node in panel_query.iter_mut() {
        if [node.right, node.bottom, node.width, node.height] != wanted {
            [node.right, node.bottom, node.width, node.height] = wanted;
        }
    }
}

/// Installs the minimap.
pub struct MinimapPlugin;

impl Plugin for MinimapPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MinimapViewport>()
            .add_systems(Startup, spawn_minimap)
            // In this order a resized window has its minimap, with everything
            // in it, the right size on the same frame.
            .add_systems(
                Update,
                (update_responsive_ui, fit_minimap, update_minimap).chain(),
            );
    }
}

#[cfg(test)]
mod test_minimap {
    use super::*;
    use bevy::window::WindowResolution;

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
        [
            viewport.width / 2.0 - BORDER + x * scale,
            viewport.height / 2.0 - BORDER - y * scale,
        ]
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

    fn sized(width: f32, height: f32, offset: f32) -> MinimapViewport {
        MinimapViewport {
            width,
            height,
            bottom_right_offset: Vec2::splat(offset),
        }
    }

    #[test]
    fn a_window_with_room_gets_the_full_minimap() {
        for (width, height) in [(800.0, 500.0), (1280.0, 720.0), (3840.0, 2160.0)] {
            assert_eq!(
                MinimapViewport::from_window_size(width, height),
                MinimapViewport::default(),
                "in a {width} by {height} window"
            );
        }
    }

    #[test]
    fn a_small_window_gets_the_same_minimap_scaled_down() {
        // Four fifths of the width there is room in, four fifths of the
        // minimap, and the same for a window that is short instead: a phone
        // on its side.
        assert_eq!(
            MinimapViewport::from_window_size(640.0, 720.0),
            sized(160.0, 120.0, 8.0)
        );
        assert_eq!(
            MinimapViewport::from_window_size(800.0, 400.0),
            sized(160.0, 120.0, 8.0)
        );
        // A phone held upright is half the width, and the minimap stops
        // shrinking before that, as it does in any window smaller still.
        assert_eq!(
            MinimapViewport::from_window_size(400.0, 800.0),
            sized(120.0, 90.0, 6.0)
        );
        assert_eq!(
            MinimapViewport::from_window_size(100.0, 100.0),
            sized(120.0, 90.0, 6.0)
        );
    }

    /// What the last frame wrote: how many panels had their `Node` set, and
    /// whether the viewport was.
    #[derive(Resource, Default, Debug, PartialEq)]
    struct Fitted {
        panels: usize,
        viewport: bool,
    }

    fn count_fitted(
        mut fitted: ResMut<Fitted>,
        viewport: Res<MinimapViewport>,
        panels: Query<(), (With<Minimap>, Changed<Node>)>,
    ) {
        *fitted = Fitted {
            panels: panels.iter().count(),
            viewport: viewport.is_changed(),
        };
    }

    /// The minimap as the plugin installs it, and a window of that size.
    fn app_in_window(width: u32, height: u32) -> (App, Entity) {
        let mut app = App::new();
        app.add_plugins(MinimapPlugin)
            .init_resource::<Fitted>()
            .add_systems(Update, count_fitted.after(update_minimap));
        let window = app
            .world_mut()
            .spawn(Window {
                resolution: WindowResolution::new(width, height),
                ..default()
            })
            .id();
        (app, window)
    }

    /// Where the panel is and how big, as a viewport.
    fn panel(app: &mut App) -> MinimapViewport {
        let world = app.world_mut();
        let node = world
            .query_filtered::<&Node, With<Minimap>>()
            .single(world)
            .unwrap();
        let [right, bottom, width, height] = [node.right, node.bottom, node.width, node.height]
            .map(|val| match val {
                Val::Px(px) => px,
                other => panic!("the panel isn't placed in pixels: {other:?}"),
            });
        MinimapViewport {
            width,
            height,
            bottom_right_offset: Vec2::new(right, bottom),
        }
    }

    #[test]
    fn the_panel_follows_the_window() {
        // A window that opens narrow has the small panel from its first
        // frame, not the one the minimap was spawned with.
        let (mut app, window) = app_in_window(400, 800);
        app.update();
        assert_eq!(panel(&mut app), sized(120.0, 90.0, 6.0));

        let resize = |app: &mut App, width, height| {
            app.world_mut()
                .get_mut::<Window>(window)
                .unwrap()
                .resolution
                .set(width, height);
            app.update();
            panel(app)
        };
        assert_eq!(resize(&mut app, 1280.0, 720.0), MinimapViewport::default());
        assert_eq!(resize(&mut app, 640.0, 720.0), sized(160.0, 120.0, 8.0));
    }

    #[test]
    fn a_window_that_keeps_its_size_leaves_the_panel_alone() {
        let (mut app, window) = app_in_window(400, 800);
        let fitted = |app: &App, panels, viewport| {
            assert_eq!(
                *app.world().resource::<Fitted>(),
                Fitted { panels, viewport }
            );
        };
        // One frame to fit the panel, one for that to stop counting as a
        // change.
        app.update();
        fitted(&app, 1, true);
        app.update();
        fitted(&app, 0, false);

        // The pointer moving is a change to the window, and none to the
        // minimap: writing the panel's `Node` would lay its whole tree out
        // again on every frame the pointer is over the window.
        app.world_mut()
            .get_mut::<Window>(window)
            .unwrap()
            .set_cursor_position(Some(Vec2::new(10.0, 10.0)));
        app.update();
        fitted(&app, 0, false);
        assert_eq!(panel(&mut app), sized(120.0, 90.0, 6.0));
    }

    /// The middle of every dot and how big the dot is, from left to right.
    fn dot_boxes(app: &mut App) -> Vec<(Vec2, Vec2)> {
        let world = app.world_mut();
        let mut boxes: Vec<(Vec2, Vec2)> = world
            .query_filtered::<&Node, With<MinimapDot>>()
            .iter(world)
            .map(|node| {
                let [left, top, width, height] = [node.left, node.top, node.width, node.height]
                    .map(|val| match val {
                        Val::Px(px) => px,
                        other => panic!("a dot isn't placed in pixels: {other:?}"),
                    });
                let size = Vec2::new(width, height);
                (Vec2::new(left, top) + size / 2.0, size)
            })
            .collect();
        boxes.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
        boxes
    }

    #[test]
    fn dots_are_scaled_with_the_panel() {
        // Two nodes as far apart as two dots are wide in the default panel.
        let apart = 6.0 / (150.0 / (FIXED_WORLD * 2.0) * 0.9);
        let (mut app, window) = app_in_window(1280, 720);
        spawn_node(&mut app, 1, 0.0, 0.0);
        spawn_node(&mut app, 2, apart, 0.0);
        app.update();
        let gap = |app: &mut App, size: f32| {
            let boxes = dot_boxes(app);
            assert_eq!([boxes[0].1, boxes[1].1], [Vec2::splat(size); 2]);
            (boxes[1].0.x - boxes[0].0.x) / size
        };
        assert!((gap(&mut app, 6.0) - 1.0).abs() < 1e-3);

        // In the smallest panel the dots are as much smaller as the distance
        // between them is, so they still only touch. These are the dots that
        // were there before the window changed, made smaller.
        app.world_mut()
            .get_mut::<Window>(window)
            .unwrap()
            .resolution
            .set(400.0, 800.0);
        app.update();
        assert!((gap(&mut app, 90.0 / DOTS_ACROSS) - 1.0).abs() < 1e-3);
    }

    #[test]
    fn the_map_is_drawn_from_the_middle_of_the_panel() {
        // Whatever size the window makes the panel.
        for (width, height) in [(1280, 720), (640, 720), (400, 800)] {
            let (mut app, _) = app_in_window(width, height);
            spawn_node(&mut app, 1, 0.0, 0.0);
            spawn_node(&mut app, 2, -FIXED_WORLD, FIXED_WORLD);
            spawn_node(&mut app, 3, FIXED_WORLD, -FIXED_WORLD);
            app.update();

            let panel = panel(&mut app);
            let inside = Vec2::new(panel.width, panel.height) - 2.0 * BORDER;
            // From left to right: the top left corner of the square the
            // minimap is scaled to show, the origin, the bottom right corner.
            let dots: Vec<Vec2> = dot_boxes(&mut app)
                .into_iter()
                .map(|(middle, _)| middle)
                .collect();
            assert!(
                dots[1].distance(inside / 2.0) < 1e-3,
                "{} in a {width} by {height} window",
                dots[1]
            );
            // The square is inside the panel, with as much to spare on one
            // side as on the other.
            let (before, after) = (dots[0], inside - dots[2]);
            assert!(
                before.min_element() > 0.0,
                "{before} in a {width} by {height} window"
            );
            assert!(
                before.distance(after) < 1e-3,
                "{before} and {after} in a {width} by {height} window"
            );
        }
    }

    #[test]
    fn the_map_widens_to_take_in_a_node_beyond_it() {
        for (width, height) in [(1280, 720), (400, 800)] {
            let (mut app, _) = app_in_window(width, height);
            spawn_node(&mut app, 1, 0.0, 0.0);
            // Further out across than the fixed square, and further down, by
            // more than the panel being wider than it is tall makes up for.
            spawn_node(&mut app, 2, -3.0 * FIXED_WORLD, 0.0);
            spawn_node(&mut app, 3, 0.0, -2.0 * FIXED_WORLD);
            // Hidden, and so not drawn: the map doesn't widen for it.
            let hidden = spawn_node(&mut app, 4, 100.0 * FIXED_WORLD, 0.0);
            app.world_mut()
                .entity_mut(hidden)
                .insert(Visibility::Hidden);
            app.update();

            let panel = panel(&mut app);
            let inside = Vec2::new(panel.width, panel.height) - 2.0 * BORDER;
            let boxes = dot_boxes(&mut app);
            assert_eq!(boxes.len(), 3);
            // Every dot is whole inside the panel, and the origin is still in
            // its middle.
            for (middle, size) in &boxes {
                let (from, to) = (*middle - *size / 2.0, *middle + *size / 2.0);
                assert!(
                    from.min_element() >= 0.0 && to.x <= inside.x && to.y <= inside.y,
                    "a dot from {from} to {to} runs out of {inside} in a {width} by {height} window"
                );
            }
            assert!(
                boxes
                    .iter()
                    .any(|(middle, _)| middle.distance(inside / 2.0) < 1e-3),
                "no dot in the middle of {inside}: {boxes:?}"
            );
            // Scaled so that what it reaches fills nine tenths of the panel
            // along whichever side it is tighter on.
            let reach = Vec2::new(3.0, 2.0) * FIXED_WORLD;
            let scale = (panel.width / (reach.x * 2.0)).min(panel.height / (reach.y * 2.0)) * 0.9;
            let left = boxes[0].0.x;
            assert!(
                (left - (inside.x / 2.0 - reach.x * scale)).abs() < 1e-3,
                "{left} in a {width} by {height} window"
            );
        }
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
        // The view spans -3300..-1700 across and 2400..1200 down, and the
        // default panel starts near -2933 and 2193: the rectangle starts at
        // the panel's corner and still ends where the view does.
        let [right, bottom] = local(-1700.0, 1200.0);
        assert_eq!(
            rect_for_camera(-2500.0, 1800.0, 2.0),
            [0.0, 0.0, right, bottom]
        );
    }
}
