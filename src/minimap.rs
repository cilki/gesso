//! Minimap: a small bottom-right overview of the node graph with a rectangle
//! showing the current camera viewport.
//!
//! The minimap is a `bevy_ui` panel node. The world's nodes are drawn into a
//! picture that fills it, a dot each, and the viewport rectangle is a bordered
//! child node over the picture. A dot is not a node of its own: `bevy_ui` lays
//! out, clips, batches and sorts every node it has on every frame, whether it
//! moved or not, and a dot per node was a fifth of each frame of a thousand
//! node estate. The picture is drawn again each frame and handed to the
//! renderer only when it comes out different, and the rectangle is written
//! only when it moves: `bevy_ui` lays a tree out again whenever a `Node` in it
//! changes, and the minimap of a world that has come to rest shouldn't be laid
//! out every frame.
//!
//! The panel is sized for the window, so that a narrow one (a phone) isn't
//! half covered by it: `update_responsive_ui` picks the size, `fit_minimap`
//! gives it to the panel, and `update_minimap` draws the map to it.

use crate::node::{NodeId, WorldView};
use crate::ui::gating::BlocksWorldInput;
use crate::ui::z;
use bevy::asset::RenderAssetUsages;
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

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

/// Marker for the picture inside the minimap that the nodes are drawn into,
/// a dot each.
#[derive(Component)]
pub struct MinimapDots;

/// The color of a node's dot, as straight-alpha sRGB.
const DOT_COLOR: [u8; 4] = [100, 150, 255, 255];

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

/// Spawn the minimap panel, the picture its dots are drawn into and its
/// (initially empty) viewport rectangle.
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
        // The picture first, so that the rectangle is drawn over it. It is
        // given its image on the first frame `update_minimap` draws one.
        children![
            (
                MinimapDots,
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(0.0),
                    top: Val::Px(0.0),
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    ..default()
                },
                ImageNode::default(),
            ),
            (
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
            )
        ],
    ));
}

/// How big the picture of the dots is, in pixels: what is inside the panel's
/// border, one pixel to a logical pixel.
fn picture_size(viewport: &MinimapViewport) -> UVec2 {
    (Vec2::new(viewport.width, viewport.height) - 2.0 * BORDER)
        .round()
        .max(Vec2::ONE)
        .as_uvec2()
}

/// Fill the pixels of `rgba`, a picture `size` across, whose middles are in
/// the square `dot` pixels across with its top left corner at `at`. Whatever
/// of it is off the picture is left out.
fn draw_dot(rgba: &mut [u8], size: UVec2, at: Vec2, dot: f32) {
    // The first pixel whose middle is at or past `edge`, on the picture.
    let first = |edge: f32, limit: u32| (edge - 0.5).ceil().clamp(0.0, limit as f32) as usize;
    let (left, right) = (first(at.x, size.x), first(at.x + dot, size.x));
    let (top, bottom) = (first(at.y, size.y), first(at.y + dot, size.y));
    for y in top..bottom {
        let row = y * size.x as usize;
        rgba[(row + left) * 4..(row + right) * 4]
            .as_chunks_mut::<4>()
            .0
            .fill(DOT_COLOR);
    }
}

/// A picture of the dots, `size` across, for an [`ImageNode`].
fn dots_image(size: UVec2, rgba: Vec<u8>) -> Image {
    let mut image = Image::new(
        Extent3d {
            width: size.x,
            height: size.y,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        rgba,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD | RenderAssetUsages::MAIN_WORLD,
    );
    // A window with more than one pixel to a logical one shows each of the
    // picture's pixels as a block, and the dots keep their edges.
    image.sampler = ImageSampler::nearest();
    image
}

/// Draw a dot on every visible node and keep the viewport rectangle on the
/// camera.
pub fn update_minimap(
    viewport: Res<MinimapViewport>,
    mut images: ResMut<Assets<Image>>,
    mut picture_query: Query<&mut ImageNode, With<MinimapDots>>,
    nodes_query: Query<(&Transform, Option<&Visibility>), With<NodeId>>,
    camera_query: Query<(&Transform, &Projection), With<WorldView>>,
    mut rect_query: Query<&mut Node, With<MinimapViewportRect>>,
) {
    let Ok(mut picture) = picture_query.single_mut() else {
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
    let size = picture_size(&viewport);
    let mut rgba = vec![0; size.x as usize * size.y as usize * 4];
    for (transform, visibility) in nodes_query.iter() {
        // Hidden nodes get no dot either.
        if visibility == Some(&Visibility::Hidden) {
            continue;
        }
        let pos = transform.translation;
        let (lx, ly) = to_local(pos.x, pos.y);
        draw_dot(&mut rgba, size, Vec2::new(lx, ly) - dot / 2.0, dot);
    }
    // Handing the renderer a picture is a copy to the GPU, so the one it has
    // is kept if this one came out the same.
    match images.get(&picture.image) {
        Some(image) if image.data.as_ref() == Some(&rgba) => {}
        Some(image) if image.size() == size => {
            if let Some(mut image) = images.get_mut(&picture.image) {
                image.data = Some(rgba);
            }
        }
        // The first picture, or the panel changed size.
        _ => picture.image = images.add(dots_image(size, rgba)),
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

    /// How many times the picture of the dots was made or redrawn in the last
    /// frame.
    #[derive(Resource, Default)]
    struct Drawn(usize);

    fn count_drawn(mut drawn: ResMut<Drawn>, mut events: MessageReader<AssetEvent<Image>>) {
        drawn.0 = events
            .read()
            .filter(|event| {
                matches!(
                    event,
                    AssetEvent::Added { .. } | AssetEvent::Modified { .. }
                )
            })
            .count();
    }

    /// What every app here needs for the minimap to have a picture to draw.
    fn with_assets(app: &mut App) -> &mut App {
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Image>()
            .init_resource::<Drawn>()
            .add_systems(Last, count_drawn)
    }

    /// A minimap panel in a world with nothing else in it.
    fn app() -> App {
        let mut app = App::new();
        with_assets(&mut app)
            .init_resource::<MinimapViewport>()
            .add_systems(Startup, spawn_minimap)
            .add_systems(Update, update_minimap);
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

    /// The middle of every dot in the picture and how big the dot is, from
    /// left to right. The dots have to be apart to be told apart.
    fn dot_boxes(app: &mut App) -> Vec<(Vec2, Vec2)> {
        let world = app.world_mut();
        let handle = world
            .query_filtered::<&ImageNode, With<MinimapDots>>()
            .single(world)
            .unwrap()
            .image
            .clone();
        let image = world.resource::<Assets<Image>>().get(&handle).unwrap();
        let (width, height) = (image.width() as usize, image.height() as usize);
        let data = image.data.as_ref().unwrap();
        let lit: Vec<bool> = data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|pixel| match *pixel {
                [0, 0, 0, 0] => false,
                pixel if pixel == DOT_COLOR => true,
                other => panic!("a pixel is neither empty nor a dot: {other:?}"),
            })
            .collect();

        // Each run of lit pixels joined side by side or above and below is a
        // dot, and its box is from its first pixel to past its last.
        let mut seen = vec![false; lit.len()];
        let mut boxes = Vec::new();
        for start in 0..lit.len() {
            if !lit[start] || seen[start] {
                continue;
            }
            seen[start] = true;
            let (mut from, mut to) = (UVec2::MAX, UVec2::ZERO);
            let mut stack = vec![start];
            while let Some(at) = stack.pop() {
                let (x, y) = (at % width, at / width);
                from = from.min(UVec2::new(x as u32, y as u32));
                to = to.max(UVec2::new(x as u32 + 1, y as u32 + 1));
                let mut next = Vec::new();
                if x > 0 {
                    next.push(at - 1);
                }
                if x + 1 < width {
                    next.push(at + 1);
                }
                if y > 0 {
                    next.push(at - width);
                }
                if y + 1 < height {
                    next.push(at + width);
                }
                for near in next {
                    if lit[near] && !seen[near] {
                        seen[near] = true;
                        stack.push(near);
                    }
                }
            }
            let (from, to) = (from.as_vec2(), to.as_vec2());
            boxes.push(((from + to) / 2.0, to - from));
        }
        boxes.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
        boxes
    }

    /// Just where the dots are, from left to right.
    fn dots(app: &mut App) -> Vec<Vec2> {
        dot_boxes(app)
            .into_iter()
            .map(|(middle, _)| middle)
            .collect()
    }

    /// Whether the dots are where `wanted` says, to the pixel they are drawn
    /// to.
    fn dots_at(dots: &[Vec2], wanted: &[[f32; 2]]) -> bool {
        dots.len() == wanted.len()
            && dots
                .iter()
                .zip(wanted)
                .all(|(dot, &wanted)| dot.distance(Vec2::from(wanted)) <= 0.75)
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

        let boxes = dot_boxes(&mut app);
        let places: Vec<Vec2> = boxes.iter().map(|(middle, _)| *middle).collect();
        assert!(
            dots_at(&places, &[local(-1000.0, 0.0), local(0.0, 500.0)]),
            "{places:?}"
        );
        // Six pixels across in the default panel.
        for (_, size) in boxes {
            assert_eq!(size, Vec2::splat(6.0));
        }
    }

    #[test]
    fn a_world_at_rest_leaves_its_picture_alone() {
        let mut app = app();
        let node = spawn_node(&mut app, 1, -1000.0, 0.0);
        spawn_node(&mut app, 2, 0.0, 500.0);
        app.update();
        assert_eq!(app.world().resource::<Drawn>().0, 1);
        let before = dots(&mut app);

        // Nothing moved, so the renderer isn't handed the same picture again.
        app.update();
        app.update();
        assert_eq!(app.world().resource::<Drawn>().0, 0);
        assert_eq!(dots(&mut app), before);

        // A node that moves takes its dot with it, and only its own, in the
        // picture there already was.
        app.world_mut()
            .entity_mut(node)
            .get_mut::<Transform>()
            .unwrap()
            .translation
            .x = -500.0;
        app.update();
        assert_eq!(app.world().resource::<Drawn>().0, 1);
        let after = dots(&mut app);
        assert!(
            dots_at(&after, &[local(-500.0, 0.0), before[1].to_array()]),
            "{after:?}"
        );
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
        assert!(dots_at(&dots(&mut app), &[local(0.0, 500.0)]));

        app.world_mut().entity_mut(second).despawn();
        app.update();
        assert!(dots(&mut app).is_empty());

        // And a node that appears gets one.
        spawn_node(&mut app, 3, 1000.0, -500.0);
        app.world_mut()
            .entity_mut(first)
            .insert(Visibility::Inherited);
        app.update();
        assert!(dots_at(
            &dots(&mut app),
            &[local(-1000.0, 0.0), local(1000.0, -500.0)]
        ));
    }

    #[test]
    fn a_dot_off_the_edge_of_the_picture_is_cut_off() {
        let size = UVec2::new(4, 3);
        let mut rgba = vec![0; 4 * 3 * 4];
        // Two pixels across, half of it off the left and a pixel off the top.
        draw_dot(&mut rgba, size, Vec2::new(-1.0, -1.0), 2.0);
        // And one wholly off the bottom right.
        draw_dot(&mut rgba, size, Vec2::new(5.0, 4.0), 2.0);
        let lit: Vec<bool> = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|pixel| pixel[3] != 0)
            .collect();
        assert_eq!(
            lit,
            [[true, false, false, false], [false; 4], [false; 4],].concat()
        );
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
        with_assets(&mut app)
            .add_plugins(MinimapPlugin)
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

    #[test]
    fn dots_are_scaled_with_the_panel() {
        // Two nodes as far apart as two dots are wide in the default panel,
        // so that there is a dot's width between them.
        let apart = 12.0 / (150.0 / (FIXED_WORLD * 2.0) * 0.9);
        let (mut app, window) = app_in_window(1280, 720);
        spawn_node(&mut app, 1, 0.0, 0.0);
        spawn_node(&mut app, 2, apart, 0.0);
        app.update();
        // How far apart the dots are, and how big they are, as many dots
        // across as `dot` pixels each. A dot is drawn to whole pixels, so one
        // that isn't a whole number of them across comes out a pixel either
        // way of it.
        let gap = |app: &mut App, dot: f32| {
            let boxes = dot_boxes(app);
            assert_eq!(boxes.len(), 2, "{boxes:?}");
            for (_, size) in &boxes {
                assert!((*size - dot).abs().max_element() <= 0.5, "{size} for {dot}");
            }
            (boxes[1].0.x - boxes[0].0.x) / dot
        };
        assert!((gap(&mut app, 6.0) - 2.0).abs() < 0.2);

        // In the smallest panel the dots are as much smaller as the distance
        // between them is, so they are still a dot apart.
        app.world_mut()
            .get_mut::<Window>(window)
            .unwrap()
            .resolution
            .set(400.0, 800.0);
        app.update();
        assert!((gap(&mut app, 90.0 / DOTS_ACROSS) - 2.0).abs() < 0.35);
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
            let dots = dots(&mut app);
            assert!(
                dots[1].distance(inside / 2.0) <= 0.75,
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
                before.distance(after) <= 1.5,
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
            // Every dot is whole, not cut off by the edge of the picture, and
            // the origin is still in its middle.
            let dot = panel.width.min(panel.height) / DOTS_ACROSS;
            for (middle, size) in &boxes {
                assert!(
                    (*size - dot).abs().max_element() <= 0.5,
                    "a dot of {size} around {middle} is cut off in a {width} by {height} window"
                );
            }
            assert!(
                boxes
                    .iter()
                    .any(|(middle, _)| middle.distance(inside / 2.0) <= 0.75),
                "no dot in the middle of {inside}: {boxes:?}"
            );
            // Scaled so that what it reaches fills nine tenths of the panel
            // along whichever side it is tighter on.
            let reach = Vec2::new(3.0, 2.0) * FIXED_WORLD;
            let scale = (panel.width / (reach.x * 2.0)).min(panel.height / (reach.y * 2.0)) * 0.9;
            let left = boxes[0].0.x;
            assert!(
                (left - (inside.x / 2.0 - reach.x * scale)).abs() <= 0.75,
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
