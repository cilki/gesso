//! Draws a [`Graph`] in the world view, one depth at a time.
//!
//! [`EstatePlugin`] is the only part of this crate that decides _what_ is in
//! the world: it turns the [`EstateGraph`] resource into nodes, links and
//! terrain memberships, and the rest of gesso draws them. It is not part of
//! [`GessoPlugins`](crate::GessoPlugins); an application that spawns its own
//! nodes leaves it out.
//!
//! A node with children is a _composite_, and starts out closed: one node, with
//! a badge counting what is inside. Opening it replaces the node with a terrain
//! holding its children, and the children can be opened in turn. Which
//! composites are open is the [`Opened`] resource, so an application can drive
//! it; the user drives it by
//!
//! - double-clicking a composite, or scrolling in on one when the view is
//!   already as close as zoom goes, to open it, and
//! - scrolling out when the view is already as far as zoom goes, or pressing
//!   Backspace, to close the one opened last.
//!
//! A link is drawn whenever both of its ends are on screen. An open composite
//! counts: its links run to the middle of its terrain.
//!
//! Estate nodes are arranged by [`crate::estate_layout`] rather than by the
//! layouts in [`crate::layout`] and [`crate::terrain_layout`], which this
//! plugin switches off.

use crate::drag::{
    DragState, SelectionSet, cursor_world_position, is_visible, node_at, update_node_drag,
};
use crate::estate_layout::{LayoutHeat, relax_estate_layout};
use crate::graph::{Graph, GraphNode};
use crate::input::{CAMERA_ZOOM_RANGE, PanningState, ZoomLevel, handle_camera, handle_zoom};
use crate::layout::LayoutConfig;
use crate::link::{Link, render_links};
use crate::model::generic::DEFAULT_ICON;
use crate::node::{NodeHitbox, NodeId, NodeIdentity, WorldView, scale_node_svgs, spawn_node};
use crate::node_panel::ActiveNodePanel;
use crate::terrain::{TerrainLevels, TerrainMember, rebuild_terrains};
use crate::terrain_layout::{TerrainLayoutConfig, relax_terrain_overlap};
use crate::ui::gating::UiPointerState;
use crate::ui::node_panel::{NodePanel, PanelCtx, PanelTarget};
use crate::ui::theme::Role;
use crate::ui::widgets::text;
use bevy::input::mouse::MouseWheel;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// How far apart the children of a composite appear when it is opened, each
/// from the next around the ring they appear on. The gap the layout settles
/// siblings to, so opening doesn't start with a scramble.
const OPEN_RING_SPACING: f32 = 240.0;

/// The smallest ring children appear on, however few they are.
const OPEN_RING_MIN_RADIUS: f32 = 130.0;

/// How far from the middle of the view a composite may be and still be the one
/// a scroll opens, when the cursor isn't over one.
const DIVE_REACH: f32 = 220.0;

/// How long the camera takes to settle on what was opened or closed.
const FLIGHT_SECS: f32 = 0.35;

/// How close together two clicks have to be to open a composite.
const DOUBLE_CLICK_SECS: f32 = 0.4;

/// Slack when asking whether the zoom is at one of its limits.
const ZOOM_EPSILON: f32 = 1e-3;

/// Room left around the nodes when the view is fitted to them, in world units.
const FIT_MARGIN: f32 = 260.0;

const LINK_COLOR: Color = Color::srgb(0.6, 0.6, 0.6);
const LINK_LABEL_COLOR: Color = Color::srgb(0.75, 0.75, 0.75);

/// The graph being drawn. Replace it to draw another; nodes that are in both
/// stay where they are.
#[derive(Resource, Default, Clone)]
pub struct EstateGraph(pub Arc<Graph>);

impl EstateGraph {
    pub fn new(graph: Graph) -> Self {
        Self(Arc::new(graph))
    }
}

/// The paths of the composites that are open, in the order they were opened.
#[derive(Resource, Default, Debug, Clone, PartialEq, Eq)]
pub struct Opened(Vec<String>);

impl Opened {
    /// Open the composite at `path`, and everything it is inside. Returns
    /// whether anything changed: a node that doesn't exist, has nothing inside
    /// or is already open changes nothing.
    pub fn open(&mut self, graph: &Graph, path: &str) -> bool {
        let Some(index) = graph.index_of(path) else {
            return false;
        };
        if graph.nodes[index].children.is_empty() || self.is_open(path) {
            return false;
        }
        for ancestor in graph.ancestors(index) {
            let ancestor = &graph.nodes[ancestor].path;
            if !self.is_open(ancestor) {
                self.0.push(ancestor.clone());
            }
        }
        self.0.push(path.to_string());
        true
    }

    /// Open every composite in the graph.
    pub fn open_all(&mut self, graph: &Graph) {
        for node in &graph.nodes {
            if !node.children.is_empty() && !self.is_open(&node.path) {
                self.0.push(node.path.clone());
            }
        }
    }

    /// Close the composite at `path`, and every composite inside it.
    pub fn close(&mut self, path: &str) {
        let inside = format!("{path}/");
        self.0
            .retain(|open| open != path && !open.starts_with(&inside));
    }

    /// Close the composite opened last, returning its path.
    pub fn close_last(&mut self) -> Option<String> {
        let path = self.0.last()?.clone();
        self.close(&path);
        Some(path)
    }

    pub fn is_open(&self, path: &str) -> bool {
        self.0.iter().any(|open| open == path)
    }

    /// The open composites, in the order they were opened.
    pub fn paths(&self) -> &[String] {
        &self.0
    }

    /// The first open path that no longer names a composite of `graph` that can
    /// be seen, which is what a reload can leave behind.
    fn stale(&self, graph: &Graph) -> Option<&String> {
        self.0.iter().find(|path| {
            graph.index_of(path).is_none_or(|index| {
                graph.nodes[index].children.is_empty()
                    || graph
                        .ancestors(index)
                        .into_iter()
                        .any(|ancestor| !self.is_open(&graph.nodes[ancestor].path))
            })
        })
    }

    /// Whether everything open is still there to be open in `graph`.
    fn fits(&self, graph: &Graph) -> bool {
        self.stale(graph).is_none()
    }

    /// Close whatever doesn't fit `graph`.
    fn retain_fitting(&mut self, graph: &Graph) {
        // Closing one path can strand another that was inside it, hence the
        // loop.
        while let Some(stale) = self.stale(graph).cloned() {
            self.0.retain(|path| *path != stale);
        }
    }
}

/// How a node of the graph is on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presence {
    /// Not at all: something it is inside is closed.
    Hidden,
    /// As a node.
    Node,
    /// As a terrain around its children, because it is open.
    Terrain,
}

/// How each node of `graph` is on screen with these composites open, by index.
pub fn presence(graph: &Graph, opened: &Opened) -> Vec<Presence> {
    let mut presence = Vec::with_capacity(graph.nodes.len());
    // A node always follows its parent in the graph, so the parent's answer is
    // already there when the child asks.
    for node in &graph.nodes {
        let visible = node
            .parent
            .is_none_or(|parent| presence[parent] == Presence::Terrain);
        presence.push(if !visible {
            Presence::Hidden
        } else if !node.children.is_empty() && opened.is_open(&node.path) {
            Presence::Terrain
        } else {
            Presence::Node
        });
    }
    presence
}

/// The [`NodeId`] the node at `path` is drawn under.
///
/// A hash of the path (FNV-1a), so a node keeps its id across reloads.
pub fn node_id(path: &str) -> NodeId {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in path.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    NodeId(hash)
}

/// Marks a world node drawn from the graph.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct EstateNode {
    /// The graph node this stands for.
    pub path: String,
    /// What it was drawn with, to tell when a reload changed how it looks.
    icon: String,
    children: usize,
}

/// Marks the stand-in for an open composite: an invisible point in the middle
/// of its terrain, carrying the composite's [`NodeId`] so its links have
/// somewhere to go.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct EstateTerrain {
    /// The graph node this stands for.
    pub path: String,
}

/// Marks a link drawn from the graph.
#[derive(Component)]
pub struct EstateLink;

/// The label along a link.
#[derive(Component)]
pub struct EstateLinkLabel {
    from: NodeId,
    to: NodeId,
}

/// Where the camera is headed. Set a target with [`CameraFlight::to`] and the
/// camera eases there; the user taking hold of the view cancels it.
#[derive(Resource, Default)]
pub struct CameraFlight {
    target: Option<(Vec2, f32)>,
    start: Option<(Vec2, f32)>,
    elapsed: f32,
}

impl CameraFlight {
    /// Fly to `center` at orthographic `scale` (smaller is closer).
    pub fn to(&mut self, center: Vec2, scale: f32) {
        self.target = Some((center, scale));
        self.start = None;
        self.elapsed = 0.0;
    }

    pub fn is_active(&self) -> bool {
        self.target.is_some()
    }
}

/// The view that takes in all of `points`: where to center, and the scale that
/// fits them in a window of `window` logical pixels, held within `scale_range`.
pub fn fit_view(
    points: impl Iterator<Item = Vec2>,
    window: Vec2,
    scale_range: std::ops::Range<f32>,
) -> Option<(Vec2, f32)> {
    let mut bounds: Option<(Vec2, Vec2)> = None;
    for point in points {
        bounds = Some(match bounds {
            Some((min, max)) => (min.min(point), max.max(point)),
            None => (point, point),
        });
    }
    let (min, max) = bounds?;
    let size = max - min + Vec2::splat(FIT_MARGIN * 2.0);
    let scale = (size.x / window.x.max(1.0)).max(size.y / window.y.max(1.0));
    Some((
        (min + max) / 2.0,
        scale.clamp(scale_range.start, scale_range.end),
    ))
}

/// Installs the estate view. Add after [`GessoPlugins`](crate::GessoPlugins),
/// then insert an [`EstateGraph`].
///
/// It takes over [`ActiveNodePanel`], filling every node's panel from the
/// graph.
pub struct EstatePlugin;

impl Plugin for EstatePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<EstateGraph>()
            .init_resource::<Opened>()
            .init_resource::<CameraFlight>()
            .init_resource::<LayoutHeat>()
            // The estate layout arranges every node this plugin spawns. Left
            // on, the force layout would slowly pull that arrangement apart.
            .insert_resource(LayoutConfig {
                repulsion_strength: 0.0,
                spring_strength: 0.0,
                ..default()
            })
            // The same goes for the terrain layout, which would pull the
            // children of a composite in closer than the estate layout lets
            // them be and so never come to rest.
            .insert_resource(TerrainLayoutConfig {
                separation: false,
                cohesion: false,
            })
            // Like the terrain layout it runs ahead of, it writes transforms,
            // so it follows the drag systems placing the held node.
            .add_systems(
                Update,
                relax_estate_layout
                    .after(update_node_drag)
                    .before(relax_terrain_overlap),
            )
            .add_systems(
                Update,
                (
                    (
                        open_on_scroll,
                        open_on_double_click,
                        close_on_key,
                        fit_on_key,
                    ),
                    fly_camera,
                )
                    .chain()
                    .after(handle_zoom)
                    .after(handle_camera),
            )
            .add_systems(
                PostUpdate,
                (
                    sync_estate.before(rebuild_terrains).before(scale_node_svgs),
                    follow_open_composites.before(render_links),
                    place_link_labels,
                )
                    .chain(),
            );
    }
}

/// Where a composite's `index`th child of `count` appears around `center`.
fn ring_position(center: Vec2, index: usize, count: usize) -> Vec2 {
    if count <= 1 {
        // Off-center, so a lone child doesn't sit exactly on the stand-in.
        return center + Vec2::new(0.0, -1.0);
    }
    // The ring on which neighbors are exactly the spacing apart.
    let radius = (OPEN_RING_SPACING / (2.0 * (std::f32::consts::PI / count as f32).sin()))
        .max(OPEN_RING_MIN_RADIUS);
    // Half a step round from the top, which is where the terrain's name goes.
    let angle =
        (index as f32 + 0.5) / count as f32 * std::f32::consts::TAU + std::f32::consts::FRAC_PI_2;
    center + Vec2::new(angle.cos(), angle.sin()) * radius
}

/// The terrains a node sits in: one per thing it is inside, outermost first.
fn terrain_member(graph: &Graph, index: usize) -> TerrainMember {
    TerrainMember {
        segments: graph
            .ancestors(index)
            .into_iter()
            .map(|ancestor| {
                let ancestor = &graph.nodes[ancestor];
                (ancestor.path.clone(), ancestor.name.clone())
            })
            .collect(),
    }
}

/// Make the world match the graph and what is open in it.
///
/// Runs in `PostUpdate`, and never while the left button is down: the selection
/// and drag systems hold on to the node under a press until it is released, so
/// despawning a node mid-press would leave them acting on an entity that is
/// gone.
#[allow(clippy::too_many_arguments)]
pub fn sync_estate(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    mouse: Res<ButtonInput<MouseButton>>,
    graph: Res<EstateGraph>,
    mut opened: ResMut<Opened>,
    mut levels: ResMut<TerrainLevels>,
    mut selection: ResMut<SelectionSet>,
    mut drag: ResMut<DragState>,
    mut active: ResMut<ActiveNodePanel>,
    mut heat: ResMut<LayoutHeat>,
    nodes: Query<(Entity, &EstateNode, &Transform)>,
    terrains: Query<(Entity, &EstateTerrain, &Transform)>,
    links: Query<Entity, Or<(With<EstateLink>, With<EstateLinkLabel>)>>,
    mut pending: Local<Option<bool>>,
    mut generation: Local<u64>,
) {
    // `Some(true)` when the graph itself changed, `Some(false)` when only what
    // is open did.
    if graph.is_changed() {
        *pending = Some(true);
    } else if opened.is_changed() && pending.is_none() {
        *pending = Some(false);
    }
    let Some(graph_changed) = *pending else {
        return;
    };
    if mouse.pressed(MouseButton::Left) {
        return;
    }
    *pending = None;
    // Whatever changed, it is worth arranging again.
    heat.0 = 1.0;

    let graph = &graph.0;

    if graph_changed {
        if !opened.fits(graph) {
            opened.bypass_change_detection().retain_fitting(graph);
        }

        // A new key retires every panel built from the old graph.
        *generation += 1;
        let panel = EstatePanel::new(graph.clone());
        let icons = panel.clone();
        *active = ActiveNodePanel {
            key: format!("estate-{}", *generation),
            panel: Some(Arc::new(panel)),
            fallback_icon: Some(Arc::new(move |target| {
                icons
                    .node(target)
                    .map_or(DEFAULT_ICON, |node| node.icon.as_str())
                    .to_string()
            })),
        };

        for entity in &links {
            commands.entity(entity).despawn();
        }
        for link in &graph.links {
            let (from, to) = (
                node_id(&graph.nodes[link.from].path),
                node_id(&graph.nodes[link.to].path),
            );
            commands.spawn((
                EstateLink,
                Link {
                    from,
                    to,
                    color: LINK_COLOR,
                },
            ));
            if !link.label.is_empty() {
                commands.spawn((
                    EstateLinkLabel { from, to },
                    Text2d::new(link.label.clone()),
                    TextFont::from_font_size(13.0),
                    TextColor(LINK_LABEL_COLOR),
                    Transform::from_xyz(0.0, 0.0, -0.5),
                    Visibility::Hidden,
                ));
            }
        }
    }

    let presence = presence(graph, &opened);

    // Where everything on screen is now, which is where whatever replaces it
    // should appear.
    let mut positions: HashMap<&str, Vec2> = HashMap::new();
    let mut kept_nodes: HashSet<&str> = HashSet::new();
    let mut kept_terrains: HashSet<&str> = HashSet::new();
    let mut despawned: HashSet<Entity> = HashSet::new();

    for (entity, node, transform) in &nodes {
        positions.insert(node.path.as_str(), transform.translation.truncate());
        let index = graph.index_of(&node.path);
        let wanted = index.is_some_and(|index| {
            let graph_node = &graph.nodes[index];
            presence[index] == Presence::Node
                // A node that looks different now is drawn afresh.
                && graph_node.icon == node.icon
                && graph_node.children.len() == node.children
        });
        if let (true, Some(index)) = (wanted, index) {
            kept_nodes.insert(node.path.as_str());
            if graph_changed {
                commands.entity(entity).insert((
                    NodeIdentity(graph.nodes[index].name.clone()),
                    terrain_member(graph, index),
                ));
            }
        } else {
            commands.entity(entity).despawn();
            despawned.insert(entity);
        }
    }
    for (entity, terrain, transform) in &terrains {
        positions.insert(terrain.path.as_str(), transform.translation.truncate());
        let wanted = graph
            .index_of(&terrain.path)
            .is_some_and(|index| presence[index] == Presence::Terrain);
        if wanted {
            kept_terrains.insert(terrain.path.as_str());
        } else {
            commands.entity(entity).despawn();
        }
    }

    if !despawned.is_empty() {
        selection
            .selected_nodes
            .retain(|entity| !despawned.contains(entity));
        if drag
            .dragging_entity
            .is_some_and(|entity| despawned.contains(&entity))
        {
            drag.dragging_entity = None;
            drag.drag_offset = Vec2::ZERO;
        }
    }

    // Spread new top-level nodes over an area that grows with how many there
    // are, so a large estate doesn't start as a pile.
    let roots = graph.nodes.iter().filter(|node| node.parent.is_none());
    let spread = 260.0 * (roots.count() as f32).sqrt();

    let mut deepest = 0;
    for (index, node) in graph.nodes.iter().enumerate() {
        if presence[index] == Presence::Hidden {
            continue;
        }

        // Parents come first in the graph, so a parent placed by this loop is
        // already in `positions` when its children ask.
        let position = positions
            .get(node.path.as_str())
            .copied()
            .unwrap_or_else(|| match node.parent {
                Some(parent) => {
                    let parent = &graph.nodes[parent];
                    let center = positions
                        .get(parent.path.as_str())
                        .copied()
                        .unwrap_or(Vec2::ZERO);
                    let place = parent.children.iter().position(|&child| child == index);
                    ring_position(center, place.unwrap_or(0), parent.children.len())
                }
                None => Vec2::new(
                    (rand::random::<f32>() - 0.5) * spread,
                    (rand::random::<f32>() - 0.5) * spread,
                ),
            });
        positions.insert(node.path.as_str(), position);

        match presence[index] {
            Presence::Hidden => {}
            Presence::Node => {
                deepest = deepest.max(node.depth);
                if kept_nodes.contains(node.path.as_str()) {
                    continue;
                }
                let entity = spawn_node(
                    &asset_server,
                    &mut commands,
                    node_id(&node.path),
                    node.icon.clone(),
                    Some(position.extend(0.0)),
                    (
                        EstateNode {
                            path: node.path.clone(),
                            icon: node.icon.clone(),
                            children: node.children.len(),
                        },
                        NodeIdentity(node.name.clone()),
                        terrain_member(graph, index),
                    ),
                );
                if !node.children.is_empty() {
                    commands.entity(entity).with_children(|parent| {
                        parent.spawn((
                            Text2d::new(format!("+{}", node.children.len())),
                            TextFont::from_font_size(18.0),
                            TextColor(Color::WHITE),
                            Transform::from_xyz(44.0, 40.0, 1.0),
                        ));
                    });
                }
            }
            Presence::Terrain => {
                if kept_terrains.contains(node.path.as_str()) {
                    continue;
                }
                commands.spawn((
                    EstateTerrain {
                        path: node.path.clone(),
                    },
                    node_id(&node.path),
                    Transform::from_translation(position.extend(0.0)),
                    // Hidden so nothing draws it; links ask only where it is.
                    Visibility::Hidden,
                ));
            }
        }
    }

    // Outer terrains are padded by how far above the deepest level they sit.
    let wanted_levels = TerrainLevels(deepest.max(1));
    if *levels != wanted_levels {
        *levels = wanted_levels;
    }
}

/// Keep each open composite's stand-in in the middle of what is inside it.
pub fn follow_open_composites(
    mut terrains: Query<(&EstateTerrain, &mut Transform), Without<EstateNode>>,
    nodes: Query<(&EstateNode, &Transform)>,
) {
    for (terrain, mut transform) in &mut terrains {
        let inside = format!("{}/", terrain.path);
        let (sum, count) = nodes
            .iter()
            .filter(|(node, _)| node.path.starts_with(&inside))
            .fold((Vec2::ZERO, 0), |(sum, count), (_, transform)| {
                (sum + transform.translation.truncate(), count + 1)
            });
        if count > 0 {
            let middle = sum / count as f32;
            transform.translation.x = middle.x;
            transform.translation.y = middle.y;
        }
    }
}

/// Put each link's label at its midpoint, or hide it with the link.
///
/// Labels are scaled against the camera so they stay the same size on screen:
/// a label is only worth drawing if it can be read.
pub fn place_link_labels(
    mut labels: Query<(&EstateLinkLabel, &mut Transform, &mut Visibility)>,
    ends: Query<(&NodeId, &Transform), Without<EstateLinkLabel>>,
    view: Query<&Projection, With<WorldView>>,
) {
    if labels.is_empty() {
        return;
    }
    let scale = match view.single() {
        Ok(Projection::Orthographic(ortho)) => ortho.scale,
        _ => 1.0,
    };
    let positions: HashMap<NodeId, Vec2> = ends
        .iter()
        .map(|(id, transform)| (*id, transform.translation.truncate()))
        .collect();

    for (label, mut transform, mut visibility) in &mut labels {
        let wanted = match (positions.get(&label.from), positions.get(&label.to)) {
            (Some(from), Some(to)) => {
                let middle = from.midpoint(*to);
                transform.translation.x = middle.x;
                transform.translation.y = middle.y;
                if transform.scale.x != scale {
                    transform.scale = Vec3::splat(scale);
                }
                Visibility::Inherited
            }
            _ => Visibility::Hidden,
        };
        if *visibility != wanted {
            *visibility = wanted;
        }
    }
}

/// The composites on screen that could be opened: entity, path and position.
type Composites<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static EstateNode,
        &'static Transform,
        &'static NodeHitbox,
        Option<&'static Visibility>,
    ),
>;

/// The composite under `world_position`, if there is one.
fn composite_at(world_position: Vec2, nodes: &Composites) -> Option<(String, Vec2)> {
    let hit = node_at(
        world_position,
        nodes.iter().map(|(entity, _, transform, hitbox, vis)| {
            (
                entity,
                transform.translation.truncate(),
                hitbox.radius,
                is_visible(vis),
            )
        }),
    )?;
    let (_, node, transform, _, _) = nodes.get(hit).ok()?;
    (node.children > 0).then(|| (node.path.clone(), transform.translation.truncate()))
}

/// Open the composite the user is scrolling in on, or close the last one when
/// they scroll out, once the zoom has nowhere further to go.
///
/// The zoom has to be at its limit _before_ the scroll, so reaching the limit
/// and pushing past it are two separate gestures.
#[allow(clippy::too_many_arguments)]
pub fn open_on_scroll(
    ui_pointer: Res<UiPointerState>,
    mouse: Res<ButtonInput<MouseButton>>,
    mut wheel: MessageReader<MouseWheel>,
    zoom: Res<ZoomLevel>,
    graph: Res<EstateGraph>,
    mut opened: ResMut<Opened>,
    mut flight: ResMut<CameraFlight>,
    windows: Query<&Window, With<PrimaryWindow>>,
    cameras: Query<(&Camera, &GlobalTransform), With<WorldView>>,
    view: Query<&Transform, With<WorldView>>,
    nodes: Composites,
    terrains: Query<(&EstateTerrain, &Transform)>,
    mut zoom_before: Local<Option<f32>>,
) {
    let scrolled: f32 = wheel.read().map(|event| event.y).sum();
    let before = zoom_before.replace(zoom.0).unwrap_or(zoom.0);

    if scrolled == 0.0
        || ui_pointer.over_ui_blocking
        || flight.is_active()
        || mouse.pressed(MouseButton::Left)
    {
        return;
    }

    if scrolled > 0.0 && before <= CAMERA_ZOOM_RANGE.start + ZOOM_EPSILON {
        // The one under the cursor, or failing that the one nearest the middle
        // of the view, which is what the zoom has been closing in on.
        let target = cursor_world_position(&windows, &cameras)
            .and_then(|cursor| composite_at(cursor, &nodes))
            .or_else(|| {
                let center = view.single().ok()?.translation.truncate();
                nodes
                    .iter()
                    .filter(|(_, node, _, _, vis)| node.children > 0 && is_visible(*vis))
                    .map(|(_, node, transform, _, _)| {
                        let position = transform.translation.truncate();
                        (node, position, position.distance(center))
                    })
                    .filter(|(_, _, distance)| *distance <= DIVE_REACH)
                    .min_by(|(_, _, a), (_, _, b)| a.total_cmp(b))
                    .map(|(node, position, _)| (node.path.clone(), position))
            });
        if let Some((path, position)) = target
            && opened.open(&graph.0, &path)
        {
            flight.to(position, 1.0);
        }
    } else if scrolled < 0.0 && before >= CAMERA_ZOOM_RANGE.end - ZOOM_EPSILON {
        close_last(&mut opened, &mut flight, &terrains);
    }
}

/// Close the composite opened last and fly to where it reappears.
fn close_last(
    opened: &mut Opened,
    flight: &mut CameraFlight,
    terrains: &Query<(&EstateTerrain, &Transform)>,
) {
    let Some(path) = opened.close_last() else {
        return;
    };
    if let Some((_, transform)) = terrains.iter().find(|(terrain, _)| terrain.path == path) {
        flight.to(transform.translation.truncate(), 1.0);
    }
}

/// Open a composite when it is double-clicked.
#[allow(clippy::too_many_arguments)]
pub fn open_on_double_click(
    ui_pointer: Res<UiPointerState>,
    mouse: Res<ButtonInput<MouseButton>>,
    time: Res<Time<Real>>,
    graph: Res<EstateGraph>,
    mut opened: ResMut<Opened>,
    mut flight: ResMut<CameraFlight>,
    windows: Query<&Window, With<PrimaryWindow>>,
    cameras: Query<(&Camera, &GlobalTransform), With<WorldView>>,
    nodes: Composites,
    mut last_click: Local<Option<(f32, String)>>,
) {
    if !mouse.just_pressed(MouseButton::Left) {
        return;
    }
    let hit = (!ui_pointer.over_ui_blocking)
        .then(|| cursor_world_position(&windows, &cameras))
        .flatten()
        .and_then(|cursor| composite_at(cursor, &nodes));
    let Some((path, position)) = hit else {
        *last_click = None;
        return;
    };

    let now = time.elapsed_secs();
    let double = last_click
        .as_ref()
        .is_some_and(|(at, last)| *last == path && now - at <= DOUBLE_CLICK_SECS);
    if double {
        *last_click = None;
        if opened.open(&graph.0, &path) {
            flight.to(position, 1.0);
        }
    } else {
        *last_click = Some((now, path));
    }
}

/// Close the composite opened last with Backspace.
pub fn close_on_key(
    ui_pointer: Res<UiPointerState>,
    keyboard: Res<ButtonInput<KeyCode>>,
    mut opened: ResMut<Opened>,
    mut flight: ResMut<CameraFlight>,
    terrains: Query<(&EstateTerrain, &Transform)>,
) {
    if ui_pointer.wants_keyboard || !keyboard.just_pressed(KeyCode::Backspace) {
        return;
    }
    close_last(&mut opened, &mut flight, &terrains);
}

/// Fit the view to everything on screen with Home.
pub fn fit_on_key(
    ui_pointer: Res<UiPointerState>,
    keyboard: Res<ButtonInput<KeyCode>>,
    mut flight: ResMut<CameraFlight>,
    windows: Query<&Window, With<PrimaryWindow>>,
    nodes: Query<&Transform, With<EstateNode>>,
) {
    if ui_pointer.wants_keyboard || !keyboard.just_pressed(KeyCode::Home) {
        return;
    }
    let Ok(window) = windows.single() else {
        return;
    };
    if let Some((center, scale)) = fit_view(
        nodes
            .iter()
            .map(|transform| transform.translation.truncate()),
        Vec2::new(window.width(), window.height()),
        CAMERA_ZOOM_RANGE,
    ) {
        flight.to(center, scale);
    }
}

/// Ease the camera toward where [`CameraFlight`] is headed.
pub fn fly_camera(
    time: Res<Time>,
    panning: Res<PanningState>,
    mut flight: ResMut<CameraFlight>,
    mut zoom: ResMut<ZoomLevel>,
    mut cameras: Query<(&mut Transform, &mut Projection), With<WorldView>>,
) {
    let Some((target_center, target_scale)) = flight.target else {
        return;
    };
    let Ok((mut transform, mut projection)) = cameras.single_mut() else {
        return;
    };
    let Projection::Orthographic(ortho) = projection.as_mut() else {
        return;
    };
    // The user has taken hold of the view; it is theirs.
    if panning.is_panning {
        flight.target = None;
        return;
    }

    let (start_center, start_scale) = *flight
        .start
        .get_or_insert((transform.translation.truncate(), ortho.scale));
    flight.elapsed += time.delta_secs();
    let progress = (flight.elapsed / FLIGHT_SECS).clamp(0.0, 1.0);
    let eased = 1.0 - (1.0 - progress).powi(3);

    let center = start_center.lerp(target_center, eased);
    transform.translation.x = center.x;
    transform.translation.y = center.y;
    // Scrolling during the flight is overridden rather than fought: the zoom
    // level is rewritten along with the projection every frame.
    ortho.scale = start_scale + (target_scale - start_scale) * eased;
    zoom.0 = ortho.scale;

    if progress >= 1.0 {
        flight.target = None;
    }
}

/// Fills node panels from the graph.
#[derive(Clone)]
struct EstatePanel {
    graph: Arc<Graph>,
    by_id: Arc<HashMap<NodeId, usize>>,
}

impl EstatePanel {
    fn new(graph: Arc<Graph>) -> Self {
        let by_id = graph
            .nodes
            .iter()
            .enumerate()
            .map(|(index, node)| (node_id(&node.path), index))
            .collect();
        Self {
            graph,
            by_id: Arc::new(by_id),
        }
    }

    fn node(&self, target: PanelTarget) -> Option<&GraphNode> {
        self.by_id
            .get(&target.node?)
            .map(|&index| &self.graph.nodes[index])
    }
}

/// What a composite says about what is inside it.
fn contents_line(graph: &Graph, node: &GraphNode) -> Option<String> {
    if node.children.is_empty() {
        return None;
    }
    let names: Vec<&str> = node
        .children
        .iter()
        .map(|&child| graph.nodes[child].name.as_str())
        .collect();
    Some(format!("Contains {}", names.join(", ")))
}

impl NodePanel for EstatePanel {
    fn build_summary(&self, ctx: &mut PanelCtx) {
        if !ctx.verbosity.shows_summary() {
            return;
        }
        let Some(node) = self.node(ctx.target) else {
            return;
        };
        let theme = ctx.theme;
        let size = theme.metrics.font_sm;

        let mut lines = vec![node.kind.clone()];
        if ctx.verbosity.is_detailed() {
            lines.extend(
                node.details
                    .iter()
                    .map(|(label, value)| format!("{label}: {value}")),
            );
        }
        ctx.children(|body| {
            for line in lines {
                body.spawn(text(theme, line, size, Role::TextMuted));
            }
        });
    }

    fn build_detail(&self, ctx: &mut PanelCtx) {
        let Some(node) = self.node(ctx.target) else {
            return;
        };
        let theme = ctx.theme;
        let size = theme.metrics.font_md;
        let contents = contents_line(&self.graph, node);

        ctx.children(|body| {
            body.spawn(text(theme, node.kind.clone(), size, Role::TextMuted));
            if !node.description.is_empty() {
                body.spawn(text(theme, node.description.clone(), size, Role::Text));
            }
            for (label, value) in &node.details {
                body.spawn(text(theme, format!("{label}: {value}"), size, Role::Text));
            }
            if let Some(contents) = contents {
                body.spawn(text(theme, contents, size, Role::Text));
                body.spawn(text(
                    theme,
                    "Double-click the node to open it.",
                    theme.metrics.font_sm,
                    Role::TextMuted,
                ));
            }
        });
    }
}

#[cfg(test)]
mod test_estate {
    use super::*;
    use crate::model::Estate;

    fn graph() -> Graph {
        let estate = Estate::from_ron(
            r#"Estate([
                Host(id: "web", services: [Http(), Ssh()]),
                Repository(id: "shop", components: [
                    Component(id: "api", components: [Component(id: "auth")]),
                    Component(id: "worker"),
                ]),
                Bucket(id: "assets"),
            ])"#,
        )
        .unwrap();
        let (graph, problems) = Graph::build(&estate);
        assert!(problems.is_empty(), "{problems:?}");
        graph
    }

    fn shown(graph: &Graph, opened: &Opened) -> Vec<(String, Presence)> {
        presence(graph, opened)
            .into_iter()
            .enumerate()
            .filter(|(_, presence)| *presence != Presence::Hidden)
            .map(|(index, presence)| (graph.nodes[index].path.clone(), presence))
            .collect()
    }

    fn pairs(shown: &[(&str, Presence)]) -> Vec<(String, Presence)> {
        shown
            .iter()
            .map(|(path, presence)| (path.to_string(), *presence))
            .collect()
    }

    #[test]
    fn everything_starts_closed() {
        let graph = graph();
        assert_eq!(
            shown(&graph, &Opened::default()),
            pairs(&[
                ("web", Presence::Node),
                ("shop", Presence::Node),
                ("assets", Presence::Node),
            ])
        );
    }

    #[test]
    fn opening_a_composite_swaps_it_for_its_children() {
        let graph = graph();
        let mut opened = Opened::default();
        assert!(opened.open(&graph, "shop"));
        assert_eq!(
            shown(&graph, &opened),
            pairs(&[
                ("web", Presence::Node),
                ("shop", Presence::Terrain),
                ("shop/api", Presence::Node),
                ("shop/worker", Presence::Node),
                ("assets", Presence::Node),
            ])
        );
    }

    #[test]
    fn opening_something_deep_opens_the_way_to_it() {
        let graph = graph();
        let mut opened = Opened::default();
        assert!(opened.open(&graph, "shop/api"));
        assert_eq!(opened.paths(), ["shop", "shop/api"]);
        assert!(shown(&graph, &opened).contains(&("shop/api/auth".to_string(), Presence::Node)));
    }

    #[test]
    fn only_composites_open() {
        let graph = graph();
        let mut opened = Opened::default();
        assert!(!opened.open(&graph, "assets"));
        assert!(!opened.open(&graph, "nowhere"));
        assert!(opened.open(&graph, "web"));
        assert!(!opened.open(&graph, "web"));
        assert_eq!(opened.paths(), ["web"]);
    }

    #[test]
    fn closing_takes_what_is_inside_with_it() {
        let graph = graph();
        let mut opened = Opened::default();
        opened.open_all(&graph);
        assert_eq!(opened.paths(), ["web", "shop", "shop/api"]);

        opened.close("shop");
        assert_eq!(opened.paths(), ["web"]);
    }

    #[test]
    fn the_last_one_opened_closes_first() {
        let graph = graph();
        let mut opened = Opened::default();
        opened.open(&graph, "web");
        opened.open(&graph, "shop/api");

        assert_eq!(opened.close_last().as_deref(), Some("shop/api"));
        assert_eq!(opened.close_last().as_deref(), Some("shop"));
        assert_eq!(opened.close_last().as_deref(), Some("web"));
        assert_eq!(opened.close_last(), None);
    }

    #[test]
    fn a_reload_forgets_what_is_no_longer_there_to_open() {
        let mut opened = Opened::default();
        opened.open_all(&graph());

        // `shop/api` lost its only component and `web` is gone.
        let estate = Estate::from_ron(
            r#"Estate([Repository(id: "shop", components: [Component(id: "api")])])"#,
        )
        .unwrap();
        let (reloaded, _) = Graph::build(&estate);
        assert!(!opened.fits(&reloaded));
        opened.retain_fitting(&reloaded);
        assert_eq!(opened.paths(), ["shop"]);
    }

    #[test]
    fn node_ids_are_stable_and_distinct() {
        assert_eq!(node_id("web/http"), node_id("web/http"));
        assert_ne!(node_id("web/http"), node_id("web/ssh"));
        assert_ne!(node_id("web"), node_id("web/"));
    }

    #[test]
    fn children_open_around_their_composite() {
        let center = Vec2::new(100.0, -50.0);
        let ring: Vec<Vec2> = (0..4).map(|i| ring_position(center, i, 4)).collect();
        // Each is the spacing from the next, all the way round.
        for i in 0..4 {
            let distance = ring[i].distance(ring[(i + 1) % 4]);
            assert!((distance - OPEN_RING_SPACING).abs() < 1e-2, "{distance}");
        }
        // Nothing lands at the top, where the terrain's name is drawn.
        for count in 1..9 {
            for index in 0..count {
                let offset = ring_position(center, index, count) - center;
                assert!(
                    count == 1 || offset.x.abs() > 1.0 || offset.y < 0.0,
                    "child {index} of {count} is at the top"
                );
            }
        }
        // A couple of children still open onto a ring worth the name.
        assert!(ring_position(center, 0, 2).distance(center) >= OPEN_RING_MIN_RADIUS);
    }

    #[test]
    fn the_view_fits_what_it_is_given() {
        let window = Vec2::new(1000.0, 500.0);
        let points = [Vec2::new(-500.0, 0.0), Vec2::new(500.0, 100.0)];

        let (center, scale) = fit_view(points.into_iter(), window, 0.5..4.0).unwrap();
        assert_eq!(center, Vec2::new(0.0, 50.0));
        // 1000 wide plus the margin on both sides, in a 1000px window.
        assert!((scale - (1000.0 + 2.0 * FIT_MARGIN) / 1000.0).abs() < 1e-3);

        // Never closer or further than the range allows.
        let (_, scale) = fit_view(points.into_iter(), window, 0.5..1.0).unwrap();
        assert_eq!(scale, 1.0);
        assert_eq!(fit_view(std::iter::empty(), window, 0.5..2.0), None);
    }

    /// The plugin in a windowless app, drawing `text`.
    mod in_an_app {
        use super::*;
        use bevy::input::mouse::MouseScrollUnit;
        use bevy::input::touch::TouchPhase;
        use bevy_svg::prelude::Svg;

        const SHOP: &str = r#"Estate([
            Host(id: "web", services: [Http(), Ssh()]),
            Repository(id: "shop", name: "Shop", components: [
                Component(id: "api", components: [Component(id: "auth")]),
                Component(id: "worker"),
            ]),
            Bucket(id: "assets"),
            Link(from: "shop", to: "assets", label: "uploads"),
            Link(from: "shop", to: "web"),
            Link(from: "shop/api", to: "shop/worker", label: "enqueues"),
        ])"#;

        fn graph(text: &str) -> Graph {
            let (graph, problems) = Graph::build(&Estate::from_ron(text).unwrap());
            assert!(problems.is_empty(), "{problems:?}");
            graph
        }

        fn app(text: &str) -> App {
            let mut app = App::new();
            app.add_plugins((MinimalPlugins, AssetPlugin::default()))
                .init_asset::<Svg>()
                .add_message::<MouseWheel>()
                .init_resource::<UiPointerState>()
                .init_resource::<ButtonInput<MouseButton>>()
                .init_resource::<ButtonInput<KeyCode>>()
                .init_resource::<ZoomLevel>()
                .init_resource::<PanningState>()
                .init_resource::<TerrainLevels>()
                .init_resource::<SelectionSet>()
                .init_resource::<DragState>()
                .init_resource::<ActiveNodePanel>()
                .add_plugins(EstatePlugin)
                .insert_resource(EstateGraph::new(graph(text)));
            app.update();
            app
        }

        /// What is on screen, as sorted `(path, presence)` pairs.
        fn on_screen(app: &mut App) -> Vec<(String, Presence)> {
            let world = app.world_mut();
            let mut shown: Vec<(String, Presence)> = world
                .query::<&EstateNode>()
                .iter(world)
                .map(|node| (node.path.clone(), Presence::Node))
                .collect();
            shown.extend(
                world
                    .query::<&EstateTerrain>()
                    .iter(world)
                    .map(|terrain| (terrain.path.clone(), Presence::Terrain)),
            );
            shown.sort_by(|a, b| a.0.cmp(&b.0));
            shown
        }

        fn node(app: &mut App, path: &str) -> Entity {
            let world = app.world_mut();
            world
                .query::<(Entity, &EstateNode)>()
                .iter(world)
                .find(|(_, node)| node.path == path)
                .map(|(entity, _)| entity)
                .unwrap_or_else(|| panic!("{path} is not on screen as a node"))
        }

        fn terrain(app: &mut App, path: &str) -> Entity {
            let world = app.world_mut();
            world
                .query::<(Entity, &EstateTerrain)>()
                .iter(world)
                .find(|(_, terrain)| terrain.path == path)
                .map(|(entity, _)| entity)
                .unwrap_or_else(|| panic!("{path} is not on screen as a terrain"))
        }

        fn position(app: &App, entity: Entity) -> Vec2 {
            app.world()
                .get::<Transform>(entity)
                .unwrap()
                .translation
                .truncate()
        }

        fn where_node(app: &mut App, path: &str) -> Vec2 {
            let entity = node(app, path);
            position(app, entity)
        }

        fn where_terrain(app: &mut App, path: &str) -> Vec2 {
            let entity = terrain(app, path);
            position(app, entity)
        }

        fn open(app: &mut App, path: &str) {
            let graph = app.world().resource::<EstateGraph>().0.clone();
            assert!(app.world_mut().resource_mut::<Opened>().open(&graph, path));
            app.update();
        }

        fn scroll(app: &mut App, y: f32) {
            app.world_mut().write_message(MouseWheel {
                unit: MouseScrollUnit::Line,
                x: 0.0,
                y,
                window: Entity::PLACEHOLDER,
                phase: TouchPhase::Moved,
            });
            app.update();
        }

        #[test]
        fn the_top_level_is_drawn_first() {
            let mut app = app(SHOP);
            assert_eq!(
                on_screen(&mut app),
                pairs(&[
                    ("assets", Presence::Node),
                    ("shop", Presence::Node),
                    ("web", Presence::Node),
                ])
            );

            let shop = node(&mut app, "shop");
            let world = app.world_mut();
            assert_eq!(world.get::<NodeId>(shop), Some(&node_id("shop")));
            assert_eq!(world.get::<NodeIdentity>(shop).unwrap().0, "Shop");
            assert!(
                world
                    .get::<TerrainMember>(shop)
                    .unwrap()
                    .segments
                    .is_empty()
            );

            // Every link is there from the start, whether or not its ends are.
            assert_eq!(world.query::<&EstateLink>().iter(world).count(), 3);
            assert_eq!(world.query::<&EstateLinkLabel>().iter(world).count(), 2);
            assert!(
                world
                    .resource::<ActiveNodePanel>()
                    .key
                    .starts_with("estate-")
            );
        }

        #[test]
        fn opening_swaps_a_node_for_a_terrain_of_its_children() {
            let mut app = app(SHOP);
            let was_at = where_node(&mut app, "shop");
            open(&mut app, "shop");

            assert_eq!(
                on_screen(&mut app),
                pairs(&[
                    ("assets", Presence::Node),
                    ("shop", Presence::Terrain),
                    ("shop/api", Presence::Node),
                    ("shop/worker", Presence::Node),
                    ("web", Presence::Node),
                ])
            );

            // The children appear around where the node was, in its terrain.
            let api = node(&mut app, "shop/api");
            assert!(position(&app, api).distance(was_at) < 200.0);
            assert_eq!(
                app.world().get::<TerrainMember>(api).unwrap().segments,
                [("shop".to_string(), "Shop".to_string())]
            );

            // The stand-in answers to the node's id, so links to it still
            // have an end, but it is not something to click on.
            let stand_in = terrain(&mut app, "shop");
            assert_eq!(app.world().get::<NodeId>(stand_in), Some(&node_id("shop")));
            assert!(app.world().get::<NodeHitbox>(stand_in).is_none());
        }

        #[test]
        fn terrains_nest_as_deep_as_what_is_open() {
            let mut app = app(SHOP);
            assert_eq!(app.world().resource::<TerrainLevels>().0, 1);

            open(&mut app, "shop/api");
            assert_eq!(app.world().resource::<TerrainLevels>().0, 2);
            let auth = node(&mut app, "shop/api/auth");
            assert_eq!(
                app.world().get::<TerrainMember>(auth).unwrap().keys(),
                ["shop", "shop/api"]
            );
        }

        #[test]
        fn closing_puts_the_node_back_where_its_terrain_was() {
            let mut app = app(SHOP);
            open(&mut app, "shop");
            app.update();
            let was_at = where_terrain(&mut app, "shop");

            app.world_mut().resource_mut::<Opened>().close("shop");
            app.update();

            assert_eq!(
                on_screen(&mut app),
                pairs(&[
                    ("assets", Presence::Node),
                    ("shop", Presence::Node),
                    ("web", Presence::Node),
                ])
            );
            assert!(where_node(&mut app, "shop").distance(was_at) < 1.0);
        }

        #[test]
        fn nothing_is_swapped_while_the_button_is_down() {
            let mut app = app(SHOP);
            app.world_mut()
                .resource_mut::<ButtonInput<MouseButton>>()
                .press(MouseButton::Left);
            open(&mut app, "shop");
            assert_eq!(on_screen(&mut app).len(), 3);

            app.world_mut()
                .resource_mut::<ButtonInput<MouseButton>>()
                .release(MouseButton::Left);
            app.update();
            assert_eq!(on_screen(&mut app).len(), 5);
        }

        #[test]
        fn a_node_that_goes_takes_its_selection_with_it() {
            let mut app = app(SHOP);
            let shop = node(&mut app, "shop");
            let web = node(&mut app, "web");
            app.world_mut()
                .resource_mut::<SelectionSet>()
                .selected_nodes
                .extend([shop, web]);
            app.world_mut().resource_mut::<DragState>().dragging_entity = Some(shop);

            open(&mut app, "shop");

            assert_eq!(app.world().resource::<SelectionSet>().selected_nodes, [web]);
            assert_eq!(app.world().resource::<DragState>().dragging_entity, None);
        }

        #[test]
        fn a_reload_keeps_what_is_unchanged_in_place() {
            let mut app = app(SHOP);
            open(&mut app, "shop/api");
            let assets = node(&mut app, "assets");
            let worker = node(&mut app, "shop/worker");
            let key = app.world().resource::<ActiveNodePanel>().key.clone();

            // `web` is gone, `api` has nothing inside it any more, `assets`
            // has a name, and `worker` is as it was.
            let reloaded = graph(
                r#"Estate([
                    Repository(id: "shop", components: [
                        Component(id: "api"),
                        Component(id: "worker"),
                    ]),
                    Bucket(id: "assets", name: "Asset bucket"),
                ])"#,
            );
            app.world_mut().insert_resource(EstateGraph::new(reloaded));
            app.update();

            assert_eq!(
                on_screen(&mut app),
                pairs(&[
                    ("assets", Presence::Node),
                    ("shop", Presence::Terrain),
                    ("shop/api", Presence::Node),
                    ("shop/worker", Presence::Node),
                ])
            );
            // Still the same entities, so they are where they were.
            assert_eq!(node(&mut app, "assets"), assets);
            assert_eq!(node(&mut app, "shop/worker"), worker);
            assert_eq!(
                app.world().get::<NodeIdentity>(assets).unwrap().0,
                "Asset bucket"
            );
            // What can no longer be open isn't, and the panels are rebuilt.
            assert_eq!(app.world().resource::<Opened>().paths(), ["shop"]);
            assert_ne!(app.world().resource::<ActiveNodePanel>().key, key);
            let world = app.world_mut();
            assert_eq!(world.query::<&EstateLink>().iter(world).count(), 0);
        }

        #[test]
        fn scrolling_past_the_closest_zoom_opens_what_is_in_view() {
            let mut app = app(SHOP);
            let shop_at = where_node(&mut app, "shop");
            app.world_mut()
                .spawn((WorldView, Transform::from_translation(shop_at.extend(0.0))));

            // Not yet as close as zoom goes: scrolling in is only zooming.
            scroll(&mut app, 1.0);
            assert!(app.world().resource::<Opened>().paths().is_empty());

            // The zoom reaches its limit, and the next scroll pushes past it.
            app.world_mut().resource_mut::<ZoomLevel>().0 = CAMERA_ZOOM_RANGE.start;
            app.update();
            scroll(&mut app, 1.0);
            assert_eq!(app.world().resource::<Opened>().paths(), ["shop"]);
            assert!(app.world().resource::<CameraFlight>().is_active());
        }

        #[test]
        fn scrolling_past_the_furthest_zoom_closes_the_last_one_opened() {
            let mut app = app(SHOP);
            open(&mut app, "web");
            open(&mut app, "shop");

            app.world_mut().resource_mut::<ZoomLevel>().0 = CAMERA_ZOOM_RANGE.end;
            app.update();
            scroll(&mut app, -1.0);
            assert_eq!(app.world().resource::<Opened>().paths(), ["web"]);
        }

        #[test]
        fn backspace_closes_the_last_one_opened() {
            let mut app = app(SHOP);
            open(&mut app, "shop/api");

            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::Backspace);
            app.update();
            assert_eq!(app.world().resource::<Opened>().paths(), ["shop"]);
        }

        #[test]
        fn an_open_composite_stands_in_the_middle_of_its_children() {
            let mut app = app(SHOP);
            open(&mut app, "shop");
            app.update();

            let api = where_node(&mut app, "shop/api");
            let worker = where_node(&mut app, "shop/worker");
            let stand_in = where_terrain(&mut app, "shop");
            assert!(stand_in.distance(api.midpoint(worker)) < 1.0);
        }
    }
}
