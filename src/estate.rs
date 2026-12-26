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
//! - double-clicking a composite or its card, or scrolling in on one when the
//!   view is already as close as zoom goes, to open it, and
//! - scrolling out when the view is already as far as zoom goes, or pressing
//!   Backspace, to close the one opened last.
//!
//! The keyboard moves the selection the way vim moves its cursor, and opens
//! and closes on the way: see [`crate::motion`]. [`crate::menu`] offers the same
//! motions to a finger. On a narrow window the panel of what it selects covers
//! everything, and takes the keys with it: Escape puts the panel away, and leaves
//! the node selected for the next motion to start from.
//!
//! An application takes the view to any node, however deep, with [`GoTo`]:
//! what the node is inside is opened, and the camera flies to it and selects
//! it. [`Graph::find`] is the other half of a search box.
//!
//! A link is drawn whenever both of its ends are on screen, as an arrow from
//! the edge of one to the edge of the other, routed by
//! [`crate::estate_route`]: across and up and down, turning at right angles,
//! around everything else on screen. It arrives at a node's side or top,
//! never from underneath, where the node's card would hide the arrowhead. An
//! open composite counts as an end: its links stop at the edge of its
//! terrain, so they read as being about the whole of it rather than about
//! whichever child is nearest the middle.
//!
//! Estate nodes are arranged by [`crate::estate_layout`] rather than by the
//! layouts in [`crate::layout`] and [`crate::terrain_layout`], which this
//! plugin switches off.

use crate::drag::{
    Cards, Clickable, cursor_world_position, is_drag, is_visible, node_at, node_under, select_only,
    update_node_drag,
};
use crate::estate_layout::{
    Moved, Slot, TERRAIN_NAME_ROOM, arrange, glide_to_slots, terrain_levels,
};
use crate::estate_route::{End, Port, Request, Side, route_all};
use crate::graph::{Graph, GraphNode};
use crate::input::{
    CAMERA_ZOOM_RANGE, PanningState, ZoomAnchor, handle_camera, handle_zoom, view_scale,
    wheel_notches,
};
use crate::layout::AutoLayout;
use crate::model::generic::DEFAULT_ICON;
use crate::motion::{MotionRequest, move_selection};
use crate::node::{
    NodeHitbox, NodeId, NodeIdentity, PanelPinned, Selected, WorldView, scale_node_svgs, spawn_node,
};
use crate::node_panel::{
    ActiveNodePanel, NodePanelUi, PanelState, SheetPutAway, manage_node_panels,
};
use crate::terrain::{
    RIM, TerrainLabelPlacement, TerrainLevels, TerrainMember, TerrainRegion, rebuild_terrains,
    rim_bounds, update_terrain_bounds,
};
use crate::ui::anchored::{WorldAnchored, top_under};
use crate::ui::gating::{ModalRoot, UiPointerState};
use crate::ui::node_panel::{NodePanel, PanelCtx, PanelTarget};
use crate::ui::theme::Role;
use crate::ui::widgets::text;
use bevy::ecs::system::SystemParam;
use bevy::gizmos::config::GizmoConfigStore;
use bevy::input::mouse::MouseWheel;
use bevy::prelude::*;
use bevy::ui::ComputedStackIndex;
use bevy::window::PrimaryWindow;
use bevy_rapier2d::prelude::RigidBody;
use std::collections::HashMap;
use std::sync::Arc;

/// How far from what the zoom closes in on a composite may be and still be the
/// one a scroll opens, when the cursor isn't over one.
const DIVE_REACH: f32 = 220.0;

/// How long the camera takes to settle on what was opened or closed.
const FLIGHT_SECS: f32 = 0.35;

/// How close together two clicks have to be to open a composite.
const DOUBLE_CLICK_SECS: f32 = 0.4;

/// Slack when asking whether the zoom is at one of its limits.
const ZOOM_EPSILON: f32 = 1e-3;

/// Room left around the nodes when the view is fitted to them, in world units.
const FIT_MARGIN: f32 = 260.0;

/// Room left around a terrain when the view is fitted to it. Less than a node
/// is given, which has a card under it and links around it: nothing of a
/// terrain is drawn past its rim and its name.
const FIT_TERRAIN_MARGIN: f32 = 40.0;

/// How far short of a node's edge its links stop.
const LINK_NODE_GAP: f32 = 8.0;

/// How far under a node's icon its card reaches, which links are kept out of.
/// The card is sized in screen pixels, so this is about how far it reaches at
/// the usual zoom.
const CARD_ROOM: f32 = 40.0;

/// How long the two strokes of a link's arrowhead are, and how far each is
/// turned from the link, in radians.
const ARROW_LENGTH: f32 = 16.0;
const ARROW_SPREAD: f32 = 0.45;

/// The size of a link label's text, and roughly how wide each character of it
/// is drawn, as a fraction of that.
const LINK_LABEL_SIZE: f32 = 13.0;
const LINK_LABEL_ADVANCE: f32 = 0.62;

const LINK_COLOR: Color = Color::srgb(0.6, 0.6, 0.6);
const LINK_LABEL_COLOR: Color = Color::srgb(0.75, 0.75, 0.75);

/// The `+N` on a closed composite's top-right corner, which overlaps the
/// icon. It sits on a backing the colour of a node's card, so it reads over
/// a light icon as well as a dark one.
const BADGE_SIZE: f32 = 18.0;
/// The width of each character, as a fraction of the size (Fira Mono's).
const BADGE_ADVANCE: f32 = 0.6;
const BADGE_PADDING: Vec2 = Vec2::new(5.0, 2.0);
const BADGE_OFFSET: Vec2 = Vec2::new(44.0, 40.0);
const BADGE_BACKING: Color = Color::srgb_u8(32, 34, 42);

/// The graph being drawn. Replace it to draw another; nodes that are in both
/// are kept, and glide to wherever the new arrangement puts them.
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
        self.reveal(graph, path);
        self.0.push(path.to_string());
        true
    }

    /// Open everything the node at `path` is inside, so it is on screen, but
    /// not the node itself. Returns whether anything changed.
    pub fn reveal(&mut self, graph: &Graph, path: &str) -> bool {
        let Some(index) = graph.index_of(path) else {
            return false;
        };
        let mut changed = false;
        for ancestor in graph.ancestors(index) {
            let ancestor = &graph.nodes[ancestor].path;
            if !self.is_open(ancestor) {
                self.0.push(ancestor.clone());
                changed = true;
            }
        }
        changed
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

/// A link drawn from the graph. The entity is the link's label, a [`Text2d`]
/// that [`place_links`] puts along the link; the line itself is drawn from
/// [`LinkRoutes`].
#[derive(Component)]
pub struct EstateLink {
    pub from: NodeId,
    pub to: NodeId,
    pub color: Color,
    /// How many characters the label is, which is how much of the link it
    /// covers: none for a link without one.
    chars: usize,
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

/// Where the view is on its way to: the path of a node to show, fly to and
/// select. Set it with [`GoTo::path`]; [`go_to`] opens whatever the node is
/// inside, and once the node is on screen flies the camera to it, makes it the
/// selection and clears this again.
///
/// An open composite has no node to select: the camera flies to the middle of
/// its terrain and the selection is left alone. A path that isn't in the graph,
/// or no longer is after a reload, is dropped.
#[derive(Resource, Default, Debug, Clone, PartialEq, Eq)]
pub struct GoTo(Option<String>);

impl GoTo {
    /// Go to the node at `path`.
    pub fn path(&mut self, path: impl Into<String>) {
        self.0 = Some(path.into());
    }

    /// The path still being gone to, if any.
    pub fn pending(&self) -> Option<&str> {
        self.0.as_deref()
    }
}

/// The view that takes in all of `boxes`: where to center, and the scale that
/// fits them in a window of `window` logical pixels, held within `scale_range`.
pub fn fit_view(
    boxes: impl Iterator<Item = Rect>,
    window: Vec2,
    scale_range: std::ops::Range<f32>,
) -> Option<(Vec2, f32)> {
    let bounds = boxes.reduce(|all, next| all.union(next))?;
    let size = bounds.size();
    let scale = (size.x / window.x.max(1.0)).max(size.y / window.y.max(1.0));
    Some((
        bounds.center(),
        scale.clamp(scale_range.start, scale_range.end),
    ))
}

/// The box around a terrain as it is drawn: its rim, and its name above it.
fn terrain_box(region: &TerrainRegion) -> Rect {
    let rim = rim_bounds(region.centroid, &region.radii);
    Rect::from_corners(rim.min, rim.max + Vec2::Y * TERRAIN_NAME_ROOM)
}

/// What the estate has on screen, for the view to be fitted to.
///
/// That is more than the nodes. A terrain is rounder than the group of nodes
/// inside it, so it reaches well past the outermost of them wherever the group
/// has a corner, and an outer terrain is padded further again for every level
/// inside it. A view fitted to the nodes alone cuts such a terrain off.
#[derive(SystemParam)]
pub struct EstateExtent<'w, 's> {
    nodes: Query<'w, 's, &'static Transform, (With<EstateNode>, Without<WorldView>)>,
    regions: Query<'w, 's, (&'static TerrainRegion, &'static Visibility)>,
}

impl EstateExtent<'_, '_> {
    /// The view that takes all of it in: see [`fit_view`]. `None` while there
    /// is nothing on screen.
    pub fn fit(&self, window: Vec2, scale_range: std::ops::Range<f32>) -> Option<(Vec2, f32)> {
        let nodes = self.nodes.iter().map(|transform| {
            Rect::from_center_half_size(transform.translation.truncate(), Vec2::splat(FIT_MARGIN))
        });
        let terrains = self
            .regions
            .iter()
            // A terrain with nothing on screen inside it isn't drawn.
            .filter(|(_, visibility)| **visibility != Visibility::Hidden)
            .map(|(region, _)| terrain_box(region).inflate(FIT_TERRAIN_MARGIN));
        fit_view(nodes.chain(terrains), window, scale_range)
    }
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
            .init_resource::<GoTo>()
            .init_resource::<MotionRequest>()
            .init_resource::<LinkRoutes>()
            .init_resource::<Moved>()
            // The estate layout gives every node this plugin spawns its place.
            // Left on, the force layout would push them all off it again, and
            // the terrain layout would pull the children of a composite in
            // closer than that.
            .configure_sets(Update, AutoLayout.run_if(|| false))
            // A composite's children are arranged in rows, so one of them is
            // usually in the top of the terrain, where its name would go. The
            // layout leaves room above every terrain, so the name goes there.
            .insert_resource(TerrainLabelPlacement::ABOVE)
            // Scrolling in on a composite opens it in the end, so it has to
            // still be under the pointer by then.
            .insert_resource(ZoomAnchor::Pointer)
            // Before the sheets of this frame are built: the Escape that closes
            // the motion menu lets one up, and isn't meant for it.
            .add_systems(Update, put_sheet_away.before(manage_node_panels))
            // It writes transforms, so it follows the drag systems placing the
            // held node.
            .add_systems(Update, glide_to_slots.after(update_node_drag))
            .add_systems(
                Update,
                (
                    (
                        open_on_scroll,
                        open_on_double_click,
                        close_on_key,
                        fit_on_key,
                        move_selection.before(go_to),
                        go_to,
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
                    // Terrain edges are where links to open composites stop.
                    place_links.after(update_terrain_bounds),
                    // Skipped where there is nothing to draw with, which is
                    // how the plugin runs without a renderer.
                    draw_links.run_if(resource_exists::<GizmoConfigStore>),
                )
                    .chain(),
            );
    }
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
    mut active: ResMut<ActiveNodePanel>,
    mut moved: ResMut<Moved>,
    nodes: Query<(
        Entity,
        &EstateNode,
        &Transform,
        Has<Selected>,
        Has<PanelPinned>,
    )>,
    links: Query<Entity, With<EstateLink>>,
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

    let graph = &graph.0;

    if graph_changed {
        if !opened.fits(graph) {
            opened.bypass_change_detection().retain_fitting(graph);
        }
        moved.retain_in(graph);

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
            commands.spawn((
                EstateLink {
                    from: node_id(&graph.nodes[link.from].path),
                    to: node_id(&graph.nodes[link.to].path),
                    color: LINK_COLOR,
                    chars: link.label.chars().count(),
                },
                Text2d::new(link.label.clone()),
                TextFont::from_font_size(LINK_LABEL_SIZE),
                TextColor(LINK_LABEL_COLOR),
                Transform::from_xyz(0.0, 0.0, -0.5),
                // Until `place_links` finds both of its ends on screen.
                Visibility::Hidden,
            ));
        }
    }

    let presence = presence(graph, &opened);
    let moved = &*moved;

    // Where everything on screen is now, and as what.
    let places_now = nodes
        .iter()
        .map(|(_, node, transform, ..)| place_of(node, transform));
    let was_terrain = middles(places_now.clone());
    let was_node: HashMap<&str, Vec2> = places_now.collect();
    let mut kept_nodes: HashMap<&str, Entity> = HashMap::new();
    // Whether each node was selected, and whether its panel was pinned.
    let mut was_marked: HashMap<&str, (bool, bool)> = HashMap::new();

    for (entity, node, _, selected, pinned) in &nodes {
        was_marked.insert(node.path.as_str(), (selected, pinned));
        let index = graph.index_of(&node.path);
        let wanted = index.is_some_and(|index| {
            let graph_node = &graph.nodes[index];
            presence[index] == Presence::Node
                // A node that looks different now is drawn afresh.
                && graph_node.icon == node.icon
                && graph_node.children.len() == node.children
        });
        if let (true, Some(index)) = (wanted, index) {
            kept_nodes.insert(node.path.as_str(), entity);
            if graph_changed {
                commands.entity(entity).insert((
                    NodeIdentity(graph.nodes[index].name.clone()),
                    terrain_member(graph, index),
                ));
            }
        } else {
            commands.entity(entity).despawn();
        }
    }

    // Where everything on screen goes, relative to everything else. A node
    // goes where the layout puts it, moved by as much as the user moved it
    // and everything it is inside. An open composite, which the layout has
    // no place for, is in the middle of the nodes inside it, as in `middles`.
    let mut places = arrange(graph, &presence);
    let mut inside: Vec<(Vec2, usize)> = vec![(Vec2::ZERO, 0); graph.nodes.len()];
    for (index, place) in places.iter_mut().enumerate() {
        if let Some(place) = place {
            *place += moved.offset(graph, index);
            for ancestor in graph.ancestors(index) {
                inside[ancestor].0 += *place;
                inside[ancestor].1 += 1;
            }
        }
    }
    for (place, (sum, count)) in places.iter_mut().zip(inside) {
        if count > 0 {
            *place = Some(sum / count as f32);
        }
    }

    // The arrangement says nothing about where in the world it is, so it is
    // put where it disturbs the least. What was just opened or closed is what
    // the user is looking at, and stays exactly where it is while everything
    // else makes room. Failing that (a reload), the whole stays where it was
    // on average.
    let mut turned = (Vec2::ZERO, 0);
    let mut stayed = (Vec2::ZERO, 0);
    for (index, node) in graph.nodes.iter().enumerate() {
        let Some(to) = places[index] else {
            continue;
        };
        let (as_node, as_terrain) = (
            was_node.get(node.path.as_str()),
            was_terrain.get(node.path.as_str()),
        );
        let (same, other) = match presence[index] {
            Presence::Node => (as_node, as_terrain),
            _ => (as_terrain, as_node),
        };
        if let Some(from) = other {
            turned = (turned.0 + (*from - to), turned.1 + 1);
        } else if let Some(from) = same {
            stayed = (stayed.0 + (*from - to), stayed.1 + 1);
        }
    }
    let origin = match (turned, stayed) {
        ((sum, count @ 1..), _) | (_, (sum, count @ 1..)) => sum / count as f32,
        _ => Vec2::ZERO,
    };

    for (index, node) in graph.nodes.iter().enumerate() {
        let Some(place) = places[index] else {
            continue;
        };
        let place = Slot(origin + place);
        let path = node.path.as_str();

        match presence[index] {
            // A terrain is drawn from the nodes in it, by `rebuild_terrains`.
            Presence::Hidden | Presence::Terrain => {}
            Presence::Node => {
                if let Some(&entity) = kept_nodes.get(path) {
                    commands.entity(entity).insert(place);
                    continue;
                }
                // It comes into view where it was, if it was there in some
                // form; out of whatever was opened to show it; or, when
                // nothing was there before, already in its place.
                let start = was_node
                    .get(path)
                    .or_else(|| was_terrain.get(path))
                    .copied()
                    .or_else(|| {
                        graph.ancestors(index).into_iter().rev().find_map(|above| {
                            was_node.get(graph.nodes[above].path.as_str()).copied()
                        })
                    })
                    .unwrap_or(place.0);
                let entity = spawn_node(
                    &asset_server,
                    &mut commands,
                    node_id(&node.path),
                    node.icon.clone(),
                    Some(start.extend(0.0)),
                    (
                        EstateNode {
                            path: node.path.clone(),
                            icon: node.icon.clone(),
                            children: node.children.len(),
                        },
                        NodeIdentity(node.name.clone()),
                        terrain_member(graph, index),
                        place,
                    ),
                );
                // Only the layout and the user move an estate node. As the
                // dynamic body a node is by default, the physics moves it
                // too whenever it overlaps another, which the children of a
                // composite do for a moment as it opens.
                commands
                    .entity(entity)
                    .insert(RigidBody::KinematicPositionBased);
                // Drawn afresh, it is still the node the user picked.
                let (selected, pinned) = was_marked.get(path).copied().unwrap_or_default();
                if selected {
                    commands.entity(entity).insert(Selected);
                }
                if pinned {
                    commands.entity(entity).insert(PanelPinned);
                }
                if !node.children.is_empty() {
                    let count = format!("+{}", node.children.len());
                    let text = Vec2::new(
                        count.chars().count() as f32 * BADGE_SIZE * BADGE_ADVANCE,
                        BADGE_SIZE,
                    );
                    commands.entity(entity).with_children(|parent| {
                        parent
                            .spawn((
                                Sprite::from_color(BADGE_BACKING, text + 2.0 * BADGE_PADDING),
                                Transform::from_translation(BADGE_OFFSET.extend(1.0)),
                            ))
                            .with_child((
                                Text2d::new(count),
                                TextFont::from_font_size(BADGE_SIZE),
                                TextColor(Color::WHITE),
                                Transform::from_xyz(0.0, 0.0, 0.1),
                            ));
                    });
                }
            }
        }
    }

    // Outer terrains are padded by how far above the deepest level they sit.
    let wanted_levels = TerrainLevels(terrain_levels(graph, &presence));
    if *levels != wanted_levels {
        *levels = wanted_levels;
    }
}

/// The middle of what is inside each open composite, by path, given where every
/// node on screen is.
fn middles<'a>(nodes: impl Iterator<Item = (&'a str, Vec2)>) -> HashMap<&'a str, Vec2> {
    // Summed in an order of their own: floats added in another order add up
    // to another last bit, and a query's order changes whenever a node gains or
    // loses a marker (`Selected`, `Offline`).
    let mut sorted: Vec<(&str, Vec2)> = nodes.collect();
    sorted.sort_unstable_by_key(|(path, _)| node_id(path));
    let mut inside: HashMap<&str, (Vec2, f32)> = HashMap::new();
    for (path, at) in sorted {
        for (end, _) in path.match_indices('/') {
            let (sum, count) = inside.entry(&path[..end]).or_default();
            *sum += at;
            *count += 1.0;
        }
    }
    inside
        .into_iter()
        .map(|(path, (sum, count))| (path, sum / count))
        .collect()
}

/// Where a node on screen is, as [`middles`] takes it.
fn place_of<'a>(node: &'a EstateNode, transform: &Transform) -> (&'a str, Vec2) {
    (&node.path, transform.translation.truncate())
}

/// One end of a link, as something to draw a line up to.
#[derive(Clone, Copy)]
enum LinkEnd<'a> {
    /// A node: a disc.
    Node { center: Vec2, radius: f32 },
    /// An open composite, by the terrain drawn for it.
    Terrain(&'a TerrainRegion),
}

/// Where an end is and how big: its centre, a node's radius, and a terrain's
/// rim.
type EndShape = (Vec2, f32, Option<[f32; RIM]>);

impl LinkEnd<'_> {
    fn center(&self) -> Vec2 {
        match self {
            LinkEnd::Node { center, .. } => *center,
            LinkEnd::Terrain(region) => region.centroid,
        }
    }

    fn shape(&self) -> EndShape {
        match self {
            LinkEnd::Node { center, radius } => (*center, *radius, None),
            LinkEnd::Terrain(region) => (region.centroid, 0.0, Some(region.radii)),
        }
    }

    /// Where a line from this end toward `point` leaves it.
    fn edge_toward(&self, point: Vec2) -> Vec2 {
        let center = self.center();
        let reach = match self {
            LinkEnd::Node { radius, .. } => *radius,
            LinkEnd::Terrain(region) => region.radius_toward(point),
        };
        center + (point - center).normalize_or_zero() * reach
    }
}

/// The stretch of a link that is drawn: from the edge of one end to the edge
/// of the other. `None` when the two overlap and there is nothing between them
/// to draw.
fn link_segment(from: &LinkEnd, to: &LinkEnd) -> Option<(Vec2, Vec2)> {
    let start = from.edge_toward(to.center());
    let end = to.edge_toward(from.center());
    ((end - start).dot(to.center() - from.center()) > 0.0).then_some((start, end))
}

impl LinkEnd<'_> {
    /// The end as something to route to. A route may leave a node from
    /// underneath, but only `leaving` it: arriving there, the arrowhead would
    /// be under the node's card.
    fn routed(&self, leaving: bool) -> End {
        let port = |side, at, tip| Port { side, at, tip };
        match *self {
            LinkEnd::Node { center, radius } => {
                // `radius` already has the gap in it.
                let icon = radius - LINK_NODE_GAP;
                let bounds = Rect::from_corners(
                    center - Vec2::new(icon, icon + CARD_ROOM),
                    center + Vec2::splat(icon),
                );
                let left = center - Vec2::X * radius;
                let right = center + Vec2::X * radius;
                let top = center + Vec2::Y * radius;
                let mut ports = vec![
                    port(Side::Left, left, left),
                    port(Side::Right, right, right),
                    port(Side::Top, top, top),
                ];
                if leaving {
                    let bottom = Vec2::new(center.x, bounds.min.y - LINK_NODE_GAP);
                    ports.push(port(Side::Bottom, bottom, bottom));
                }
                End { bounds, ports }
            }
            LinkEnd::Terrain(region) => {
                let middle = region.centroid;
                let bounds = terrain_box(region);
                // Into the box and on to the rim, which is inside it. Not from
                // the top, where the terrain's name is.
                let rim = |direction: Vec2| {
                    middle + direction * (region.radius_toward(middle + direction) + LINK_NODE_GAP)
                };
                let left = Vec2::new(bounds.min.x - LINK_NODE_GAP, middle.y);
                let right = Vec2::new(bounds.max.x + LINK_NODE_GAP, middle.y);
                let bottom = Vec2::new(middle.x, bounds.min.y - LINK_NODE_GAP);
                End {
                    bounds,
                    ports: vec![
                        port(Side::Left, left, rim(-Vec2::X).max(left)),
                        port(Side::Right, right, rim(Vec2::X).min(right)),
                        port(Side::Bottom, bottom, rim(-Vec2::Y).max(bottom)),
                    ],
                }
            }
        }
    }
}

/// A link as it is drawn this frame.
#[derive(Debug, Clone, PartialEq)]
pub struct LinkRoute {
    /// Where it starts, turns and ends. Every stretch between two of them
    /// runs across or up and down, unless there was no such way through, when
    /// there are only two points and the link is drawn straight.
    pub points: Vec<Vec2>,
    pub color: Color,
    /// The box its label takes up, if it has one. No link is drawn through
    /// it: not this one, whose label sits in a gap in it, nor one running
    /// alongside in the next lane or across it.
    pub label: Option<Rect>,
}

impl LinkRoute {
    /// The end the arrowhead is on.
    pub fn end(&self) -> Vec2 {
        self.points[self.points.len() - 1]
    }
}

/// The links on screen this frame.
#[derive(Resource, Default, Debug, Clone, PartialEq)]
pub struct LinkRoutes(pub Vec<LinkRoute>);

/// The last routes worked out, and what from: routing is only done again when
/// something has moved.
#[derive(Default)]
pub struct RouteCache {
    obstacles: Vec<Rect>,
    requests: Vec<Request>,
    routes: Vec<Option<Vec<Vec2>>>,
    /// Everything the links on screen were last placed from. While it stays
    /// the same, so does everything worked out from it, labels included.
    scale: f32,
    cards: Vec<Rect>,
    ends: Vec<(NodeId, EndShape)>,
    links: Vec<SeenLink>,
}

/// A link as [`place_links`] last saw it: its label, its ends, its colour and
/// how long its label is.
type SeenLink = (Entity, NodeId, NodeId, Color, usize);

/// The part of the world a node's card covers at this camera scale.
///
/// A card is laid out in screen pixels (`size` of them, hung `offset` under
/// the middle of its node) and the world is drawn under it, so how much of
/// the world it hides grows as the view is pulled out.
fn card_box(center: Vec2, radius: f32, offset: Vec2, size: Vec2, scale: f32) -> Rect {
    let middle = center.x + offset.x * scale;
    let top = center.y - top_under(offset.y, radius, scale) * scale;
    let half = size.x / 2.0 * scale;
    Rect::from_corners(
        Vec2::new(middle - half, top - size.y * scale),
        Vec2::new(middle + half, top),
    )
}

/// How much of a link running along `direction` a label of `chars` characters
/// covers, at this camera scale: the stretch of the link that is inside the
/// label's box.
fn label_gap(chars: usize, direction: Vec2, scale: f32) -> f32 {
    if chars == 0 {
        return 0.0;
    }
    let size = label_size(chars, scale);
    // A link leaves a box through its sides or through its top and bottom,
    // whichever it reaches first.
    (size.x / direction.x.abs().max(1e-3)).min(size.y / direction.y.abs().max(1e-3))
}

/// How wide and tall a label of `chars` characters is, with a little room
/// around it, at this camera scale.
fn label_size(chars: usize, scale: f32) -> Vec2 {
    Vec2::new(
        (chars as f32 * LINK_LABEL_ADVANCE + 1.0) * LINK_LABEL_SIZE,
        1.6 * LINK_LABEL_SIZE,
    ) * scale
}

/// The box a label of `chars` characters centred `at` takes up, or `None`
/// for a link without one.
fn label_box(at: Vec2, chars: usize, scale: f32) -> Option<Rect> {
    let half = label_size(chars, scale) / 2.0;
    (chars > 0).then(|| Rect::from_corners(at - half, at + half))
}

/// The box the text of a label centred `at` takes up, without the room
/// around it that [`label_box`] has: what has to be covered for the label to
/// be hard to read.
fn text_box(at: Vec2, chars: usize, scale: f32) -> Option<Rect> {
    let half = Vec2::new(chars as f32 * LINK_LABEL_ADVANCE, 1.0) * LINK_LABEL_SIZE * scale / 2.0;
    (chars > 0).then(|| Rect::from_corners(at - half, at + half))
}

/// Where the stretch from `start` to `end` is inside `rect`, as fractions of
/// the way along it, or `None` if it misses. Running along an edge is
/// missing it.
fn crossing(start: Vec2, end: Vec2, rect: Rect) -> Option<(f32, f32)> {
    let along = end - start;
    let (mut enter, mut leave) = (0.0f32, 1.0f32);
    for axis in 0..2 {
        let (from, step) = (start[axis], along[axis]);
        let (low, high) = (rect.min[axis], rect.max[axis]);
        if step.abs() < 1e-6 {
            if from <= low || from >= high {
                return None;
            }
        } else {
            let (a, b) = ((low - from) / step, (high - from) / step);
            enter = enter.max(a.min(b));
            leave = leave.min(a.max(b));
        }
    }
    (enter < leave).then_some((enter, leave))
}

/// The pieces of the stretch from `start` to `end` that are outside every one
/// of `boxes`, in order.
fn uncovered(start: Vec2, end: Vec2, boxes: &[Rect]) -> Vec<(Vec2, Vec2)> {
    let mut pieces = vec![(0.0f32, 1.0f32)];
    for rect in boxes {
        let Some((enter, leave)) = crossing(start, end, *rect) else {
            continue;
        };
        pieces = pieces
            .into_iter()
            .flat_map(|(from, to)| [(from, to.min(enter)), (from.max(leave), to)])
            .filter(|(from, to)| to > from)
            .collect();
    }
    pieces
        .into_iter()
        .map(|(from, to)| (start.lerp(end, from), start.lerp(end, to)))
        .collect()
}

/// Where a link's label goes, and how much of the link's middle is left
/// undrawn for it.
///
/// A label sits on its link, in a gap, when the link is long enough to still
/// show on both sides of it. On a shorter link it sits beside the link, which
/// is then drawn whole.
fn place_label(start: Vec2, end: Vec2, chars: usize, scale: f32) -> (Vec2, f32) {
    let middle = start.midpoint(end);
    let along = (end - start).normalize_or_zero();
    let gap = label_gap(chars, along, scale);
    // Enough of the link on each side to see where it goes, and its arrowhead.
    let shown = 2.0 * ARROW_LENGTH * scale.max(1.0);
    if gap == 0.0 || start.distance(end) >= gap + 2.0 * shown {
        return (middle, gap);
    }
    (beside(start, end, scale)[0], 0.0)
}

/// The two places beside the middle of the stretch from `start` to `end`
/// that a label can go: on whichever side is up (or to the right, for a link
/// that runs straight up), and then on the other.
fn beside(start: Vec2, end: Vec2, scale: f32) -> [Vec2; 2] {
    let middle = start.midpoint(end);
    let mut side = (end - start).normalize_or_zero().perp();
    if side.y < 0.0 || (side.y == 0.0 && side.x < 0.0) {
        side = -side;
    }
    let offset = side * LINK_LABEL_SIZE * scale;
    [middle + offset, middle - offset]
}

/// Every place the label of a link through `points` can go, best first: on
/// the longest stretch where [`place_label`] puts it, further and further
/// along that stretch either way while the stretch still shows on both sides
/// of it, beside it, above and then below, and along it there too, then the
/// same on the next longest stretch, and so on.
fn label_spots(points: &[Vec2], chars: usize, scale: f32) -> impl Iterator<Item = Vec2> {
    let length = |i: usize| points[i].distance(points[i + 1]);
    // The longest stretch first, the first of them if there is a tie.
    let mut runs: Vec<usize> = (0..points.len().saturating_sub(1)).collect();
    runs.sort_by(|&a, &b| length(b).total_cmp(&length(a)));
    runs.into_iter().flat_map(move |i| {
        let (start, end) = (points[i], points[i + 1]);
        let (at, gap) = place_label(start, end, chars, scale);
        let along = (end - start).normalize_or_zero();
        // How far the middle of the label can be from the middle of the
        // stretch for the label to stay alongside it.
        let room = (start.distance(end) - label_gap(chars, along, scale)) / 2.0;
        // A line of text's height at a time: a label that has to move then
        // moves no further than it has to.
        let slides = move |room: f32| {
            (1..)
                .map(move |step| step as f32 * LINK_LABEL_SIZE * scale)
                .take_while(move |&by| by <= room)
                .flat_map(move |by| [along * by, along * -by])
        };
        // On the link, the link has to show past both ends of the label.
        let on = (gap > 0.0).then(|| slides(room - 2.0 * ARROW_LENGTH * scale.max(1.0)));
        let sides = beside(start, end, scale);
        std::iter::once(at)
            .chain(on.into_iter().flatten().map(move |by| at + by))
            .chain(sides.into_iter().filter(move |&side| side != at))
            .chain(slides(room).flat_map(move |by| sides.map(|side| side + by)))
    })
}

/// Boxes in the order of their left edges, so that the ones near a place are
/// found without going through all of them.
#[derive(Default)]
struct Boxes {
    sorted: Vec<Rect>,
    widest: f32,
}

impl Boxes {
    fn new(mut boxes: Vec<Rect>) -> Self {
        boxes.sort_unstable_by(|a, b| a.min.x.total_cmp(&b.min.x));
        let widest = boxes.iter().map(Rect::width).fold(0.0, f32::max);
        Self {
            sorted: boxes,
            widest,
        }
    }

    fn insert(&mut self, new: Rect) {
        let at = self.sorted.partition_point(|old| old.min.x < new.min.x);
        self.sorted.insert(at, new);
        self.widest = self.widest.max(new.width());
    }

    /// Whether none of them overlaps `own`. Touching it is not overlapping.
    fn clear_of(&self, own: Rect) -> bool {
        let first = self
            .sorted
            .partition_point(|other| other.min.x < own.min.x - self.widest);
        self.sorted[first..]
            .iter()
            .take_while(|other| other.min.x < own.max.x)
            .all(|other| own.intersect(*other).is_empty())
    }
}

/// Where each link's label goes, given the link's points and how many
/// characters its label has, in the order the links are given.
///
/// A label can go anywhere it doesn't cover a label already there, room
/// around the two included, and its text isn't over one of `nodes`: a node's
/// icon, or its card, which is drawn on top of the label and hides it. Nor is
/// it over a link's arrowhead, its own or another's, which it would hide. Every
/// label that can go in the first of its [`label_spots`] does. Each of the
/// others then takes the first of its spots it can go in, given every label
/// placed so far. If it has no such spot it takes one over an arrowhead, and
/// failing that it goes where it would have.
fn place_labels(links: &[(&[Vec2], usize)], nodes: &[Rect], scale: f32) -> Vec<Vec2> {
    let nodes = Boxes::new(nodes.to_vec());
    let heads = Boxes::new(
        links
            .iter()
            .filter_map(|(points, _)| arrowhead_box(points, scale))
            .collect(),
    );
    let clear = |own: Option<Rect>, of: &Boxes| own.is_none_or(|own| of.clear_of(own));
    let free = |at: Vec2, chars: usize, placed: &Boxes| {
        clear(label_box(at, chars, scale), placed) && clear(text_box(at, chars, scale), &nodes)
    };
    let off_heads = |at: Vec2, chars: usize| clear(text_box(at, chars, scale), &heads);
    let mut places: Vec<Vec2> = links
        .iter()
        .map(|&(points, chars)| {
            label_spots(points, chars, scale)
                .next()
                .or(points.first().copied())
                .unwrap_or_default()
        })
        .collect();

    // The labels that are fine where they are keep their place whatever the
    // others do: one that has to move shouldn't take the spot a later one
    // was going to have anyway.
    let mut placed = Boxes::default();
    let mut moving = Vec::new();
    for (index, (&(_, chars), &first)) in links.iter().zip(&places).enumerate() {
        if free(first, chars, &placed) && off_heads(first, chars) {
            if let Some(label) = label_box(first, chars, scale) {
                placed.insert(label);
            }
        } else {
            moving.push(index);
        }
    }
    for index in moving {
        let (points, chars) = links[index];
        let mut spots = label_spots(points, chars, scale).filter(|&at| free(at, chars, &placed));
        if let Some(first) = spots.next() {
            places[index] = [first]
                .into_iter()
                .chain(spots)
                .find(|&at| off_heads(at, chars))
                .unwrap_or(first);
        }
        if let Some(label) = label_box(places[index], chars, scale) {
            placed.insert(label);
        }
    }
    places
}

/// The outer ends of the two strokes of the arrowhead on a link through
/// `points`, which meet at the last of them. `None` for a link that goes
/// nowhere.
fn arrowhead(points: &[Vec2], scale: f32) -> Option<[Vec2; 2]> {
    let [.., before, end] = *points else {
        return None;
    };
    let back = -(end - before).normalize_or_zero() * ARROW_LENGTH * scale.max(1.0);
    Some([ARROW_SPREAD, -ARROW_SPREAD].map(|turn| end + Vec2::from_angle(turn).rotate(back)))
}

/// The box that arrowhead takes up, less a pixel all round: a label beside a
/// short link comes that close to the arrowhead without hiding any of it.
fn arrowhead_box(points: &[Vec2], scale: f32) -> Option<Rect> {
    let [one, other] = arrowhead(points, scale)?;
    let end = *points.last()?;
    Some(
        Rect::from_corners(one, other)
            .union_point(end)
            .inflate(-scale),
    )
}

/// Whether `path` is somewhere inside the thing at `outer`.
fn is_inside(path: &str, outer: &str) -> bool {
    path.len() > outer.len() && path.starts_with(outer) && path[outer.len()..].starts_with('/')
}

/// Work out where every link whose ends are both on screen is drawn, and put
/// its label on its longest straight stretch.
///
/// Labels are scaled against the camera so they stay the same size on screen:
/// a label is only worth drawing if it can be read.
#[allow(clippy::too_many_arguments)]
pub fn place_links(
    mut drawn: ResMut<LinkRoutes>,
    mut cache: Local<RouteCache>,
    mut links: Query<(Entity, &EstateLink, &mut Transform, &mut Visibility), Without<EstateNode>>,
    nodes: Query<(&NodeId, &EstateNode, &Transform, &NodeHitbox)>,
    regions: Query<&TerrainRegion>,
    panels: Query<(&NodePanelUi, &WorldAnchored, &ComputedNode)>,
    view: Query<&Projection, With<WorldView>>,
) {
    let scale = view_scale(&view);

    // The card under each node. It is drawn over everything in the world, so
    // a label behind one can't be read, and it is sized in pixels, so how
    // much of the world it covers follows the zoom: `CARD_ROOM`, which the
    // routes keep out of, is only about right, and only at the usual zoom.
    // A card that hasn't been laid out yet has no size, and covers nothing.
    let cards: Vec<Rect> = panels
        .iter()
        .filter(|(panel, ..)| matches!(panel.state, PanelState::Collapsed(_)))
        .filter_map(|(panel, anchored, computed)| {
            let (_, _, transform, hitbox) = nodes.get(panel.node).ok()?;
            // Unrounded, so a card doesn't change size by a pixel as its node
            // moves across the screen.
            let size = computed.unrounded_size() * computed.inverse_scale_factor();
            Some(card_box(
                transform.translation.truncate(),
                hitbox.radius,
                anchored.offset,
                size,
                scale,
            ))
        })
        .collect();

    // Everything on screen: an end, and something to go around.
    let mut present: Vec<(NodeId, &str, bool, LinkEnd)> = Vec::new();
    for (id, node, transform, hitbox) in &nodes {
        let end = LinkEnd::Node {
            center: transform.translation.truncate(),
            radius: hitbox.radius + LINK_NODE_GAP,
        };
        present.push((*id, node.path.as_str(), false, end));
    }
    // A terrain is keyed by the paths of everything it is inside and then its
    // own, so its own path is the last key.
    for region in &regions {
        if let Some(path) = region.path.last() {
            present.push((node_id(path), path, true, LinkEnd::Terrain(region)));
        }
    }
    // In an order of their own rather than the queries': a marker put on a
    // node (`Selected`, `Offline`, `Dragging`) moves it to another archetype,
    // and so to another place in the query, which would read below as
    // everything having moved and route every link again for a click.
    present.sort_unstable_by_key(|&(id, _, terrain, _)| (id, terrain));
    let seen_links: Vec<SeenLink> = links
        .iter()
        .map(|(entity, link, ..)| (entity, link.from, link.to, link.color, link.chars))
        .collect();

    // With nothing moved, every route, label and transform is already where
    // this would put it. Working that out again is most of an idle frame:
    // each link's obstacles alone are every link against every end.
    let seen_ends = present.iter().map(|(id, .., end)| (*id, end.shape()));
    let moved = cache.links != seen_links || !seen_ends.clone().eq(cache.ends.iter().copied());
    if !moved && cache.scale == scale && cache.cards == cards {
        return;
    }
    cache.scale = scale;
    cache.cards = cards;
    if moved {
        cache.links = seen_links;
        cache.ends = seen_ends.collect();
    }

    let mut ends: HashMap<NodeId, (LinkEnd, &str)> = HashMap::new();
    let mut obstacles = Vec::new();
    for &(id, path, terrain, end) in &present {
        ends.insert(id, (end, path));
        obstacles.push((end.routed(false).bounds, id, path, terrain));
    }

    let mut shown = Vec::new();
    let mut requests = Vec::new();
    for (entity, link, ..) in &links {
        let (Some(&(from, from_path)), Some(&(to, to_path))) =
            (ends.get(&link.from), ends.get(&link.to))
        else {
            continue;
        };
        shown.push((entity, link, from, to));
        // Routes don't depend on the camera, so when only the zoom changed
        // the ones worked out last are still right.
        if !moved {
            continue;
        }
        // Everything but its own ends and what they are inside, which it has
        // to cross to get out.
        let avoid = obstacles
            .iter()
            .enumerate()
            .filter(|(_, (_, id, path, terrain))| {
                *id != link.from
                    && *id != link.to
                    && !(*terrain && (is_inside(from_path, path) || is_inside(to_path, path)))
            })
            .map(|(index, _)| index)
            .collect();
        requests.push(Request {
            from: from.routed(true),
            to: to.routed(false),
            avoid,
        });
    }
    // What would be drawn over a label: every node's icon, and its card.
    let nodes: Vec<Rect> = present
        .iter()
        .filter_map(|(.., end)| match *end {
            LinkEnd::Node { center, radius } => Some(Rect::from_center_half_size(
                center,
                Vec2::splat(radius - LINK_NODE_GAP),
            )),
            LinkEnd::Terrain(_) => None,
        })
        .chain(cache.cards.iter().copied())
        .collect();
    let obstacles: Vec<Rect> = obstacles.into_iter().map(|(rect, ..)| rect).collect();
    if moved && (cache.obstacles != obstacles || cache.requests != requests) {
        cache.routes = route_all(&obstacles, &requests);
        cache.obstacles = obstacles;
        cache.requests = requests;
    }

    let mut routes = Vec::new();
    for ((entity, link, from, to), routed) in shown.into_iter().zip(&cache.routes) {
        // With no way around, straight across as the crow flies.
        let points = match routed {
            Some(points) => points.clone(),
            None => match link_segment(&from, &to) {
                Some((start, end)) => vec![start, end],
                None => continue,
            },
        };
        routes.push((entity, link, points));
    }
    // On the link, its box leaves a gap in it; beside it, the box is clear of
    // it. Either way it is kept off the nodes, their cards and the other
    // labels where there is room to.
    let placed = place_labels(
        &routes
            .iter()
            .map(|(_, link, points)| (points.as_slice(), link.chars))
            .collect::<Vec<_>>(),
        &nodes,
        scale,
    );

    drawn.0.clear();
    let mut middles: HashMap<Entity, Vec2> = HashMap::new();
    for ((entity, link, points), label_at) in routes.into_iter().zip(placed) {
        drawn.0.push(LinkRoute {
            points,
            color: link.color,
            label: label_box(label_at, link.chars, scale),
        });
        middles.insert(entity, label_at);
    }

    for (entity, _, mut transform, mut visibility) in &mut links {
        let wanted = match middles.get(&entity) {
            Some(middle) => {
                transform.translation.x = middle.x;
                transform.translation.y = middle.y;
                if transform.scale.x != scale {
                    transform.scale = Vec3::splat(scale);
                }
                Visibility::Inherited
            }
            None => Visibility::Hidden,
        };
        if *visibility != wanted {
            *visibility = wanted;
        }
    }
}

/// Draw each link as an arrow.
///
/// The arrowhead is scaled against the camera when the view is pulled out, so
/// which way a link points can still be made out.
///
/// Gizmos are drawn afresh every frame, but the lines only change with the
/// routes or the camera's scale, so they are worked out again only then.
/// Cutting every stretch of every link around every label is most of the
/// work, and in nearly every frame neither has changed.
pub fn draw_links(
    mut gizmos: Gizmos,
    routes: Res<LinkRoutes>,
    view: Query<&Projection, With<WorldView>>,
    mut drawn: Local<(f32, Vec<(Vec2, Vec2, Color)>)>,
) {
    let scale = view_scale(&view).max(1.0);
    let (drawn_scale, lines) = &mut *drawn;
    if routes.is_changed() || *drawn_scale != scale {
        *drawn_scale = scale;
        *lines = link_lines(&routes.0, scale);
    }
    for &(start, end, color) in lines.iter() {
        gizmos.line_2d(start, end, color);
    }
}

/// The lines that draw `routes` as arrows, with arrowheads `scale` times
/// their size on screen.
fn link_lines(routes: &[LinkRoute], scale: f32) -> Vec<(Vec2, Vec2, Color)> {
    // Every label is left clear, so one sitting in its link's gap isn't
    // crossed out by a link in the next lane, or by one passing across it.
    let labels: Vec<Rect> = routes.iter().filter_map(|route| route.label).collect();
    let mut lines = Vec::new();
    for route in routes {
        let color = route.color;
        for pair in route.points.windows(2) {
            for (start, end) in uncovered(pair[0], pair[1], &labels) {
                lines.push((start, end, color));
            }
        }

        for stroke in arrowhead(&route.points, scale).into_iter().flatten() {
            lines.push((route.end(), stroke, color));
        }
    }
    lines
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
/// The zoom has to be at its limit _before_ the scroll, and be pushed a whole
/// notch of a wheel past it: a touchpad scrolls a few pixels at a time, and the
/// rest of the swipe that reached the limit isn't meant to open anything.
#[allow(clippy::too_many_arguments)]
pub fn open_on_scroll(
    ui_pointer: Res<UiPointerState>,
    mouse: Res<ButtonInput<MouseButton>>,
    mut wheel: MessageReader<MouseWheel>,
    graph: Res<EstateGraph>,
    mut opened: ResMut<Opened>,
    mut flight: ResMut<CameraFlight>,
    windows: Query<&Window, With<PrimaryWindow>>,
    cameras: Query<(&Camera, &GlobalTransform), With<WorldView>>,
    view: Query<&Transform, With<WorldView>>,
    zoom: Query<&Projection, With<WorldView>>,
    nodes: Composites,
    mut zoom_before: Local<Option<f32>>,
    // How far past the limit it is at the zoom has been pushed, in notches.
    mut pushed: Local<f32>,
) {
    let scrolled: f32 = wheel.read().map(wheel_notches).sum();
    let zoom = view_scale(&zoom);
    let before = zoom_before.replace(zoom).unwrap_or(zoom);

    if scrolled == 0.0
        || ui_pointer.over_ui_blocking
        || flight.is_active()
        || mouse.pressed(MouseButton::Left)
    {
        return;
    }

    let at_limit = if scrolled > 0.0 {
        before <= CAMERA_ZOOM_RANGE.start + ZOOM_EPSILON
    } else {
        before >= CAMERA_ZOOM_RANGE.end - ZOOM_EPSILON
    };
    if !at_limit {
        *pushed = 0.0;
        return;
    }
    *pushed += scrolled.abs();
    if *pushed < 1.0 - ZOOM_EPSILON {
        return;
    }
    *pushed = 0.0;

    if scrolled > 0.0 {
        // The one under the cursor, or failing that the one nearest to it. The
        // zoom has been closing in on the cursor, or on the middle of the view
        // when there is none.
        let cursor = cursor_world_position(&windows, &cameras);
        let target = cursor
            .and_then(|cursor| composite_at(cursor, &nodes))
            .or_else(|| {
                let center = match cursor {
                    Some(cursor) => cursor,
                    None => view.single().ok()?.translation.truncate(),
                };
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
    } else {
        let nodes = nodes
            .iter()
            .map(|(_, node, transform, ..)| place_of(node, transform));
        close_last(&mut opened, &mut flight, nodes);
    }
}

/// Close the composite opened last and fly to where it reappears: the middle of
/// the `nodes` inside it.
fn close_last<'a>(
    opened: &mut Opened,
    flight: &mut CameraFlight,
    nodes: impl Iterator<Item = (&'a str, Vec2)>,
) {
    if let Some(path) = opened.close_last()
        && let Some(&middle) = middles(nodes).get(path.as_str())
    {
        flight.to(middle, 1.0);
    }
}

/// The first click of what may become a double-click on a composite.
pub struct FirstClick {
    /// When it was, in seconds.
    at: f32,
    /// Where it was, in logical pixels of the window.
    cursor: Vec2,
    /// The composite that was clicked.
    path: String,
}

/// Open a composite when it, or the card under it, is double-clicked.
///
/// The first click selects it, and that puts its panel where the card was: on a
/// narrow window the panel covers everything. A second click in the same place
/// is still meant for the composite, whatever is there by then: the panel, or
/// for a frame, with the card gone and the panel not up yet, nothing.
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
    clickable: Clickable,
    cards: Cards,
    mut last_click: Local<Option<FirstClick>>,
) {
    if !mouse.just_pressed(MouseButton::Left) {
        return;
    }
    let now = time.elapsed_secs();
    let first = last_click
        .take()
        .filter(|first| now - first.at <= DOUBLE_CLICK_SECS);
    let Ok(window) = windows.single() else {
        return;
    };
    let Some(cursor) = window.cursor_position() else {
        return;
    };

    let in_place = first
        .as_ref()
        .filter(|first| !is_drag(first.cursor, cursor))
        .map(|first| first.path.clone());
    let path = in_place.or_else(|| {
        if ui_pointer.over_ui_blocking {
            return None;
        }
        let under = node_under(cursor, window, &cameras, &clickable, &cards)?;
        let (_, node, ..) = nodes.get(under).ok()?;
        (node.children > 0).then(|| node.path.clone())
    });
    let Some(path) = path else {
        return;
    };

    if first.is_none_or(|first| first.path != path) {
        *last_click = Some(FirstClick {
            at: now,
            cursor,
            path,
        });
        return;
    }
    let position = nodes
        .iter()
        .find(|(_, node, ..)| node.path == path)
        .map(|(_, _, transform, ..)| transform.translation.truncate());
    if let Some(position) = position
        && opened.open(&graph.0, &path)
    {
        flight.to(position, 1.0);
    }
}

/// Close the composite opened last with Backspace.
pub fn close_on_key(
    ui_pointer: Res<UiPointerState>,
    keyboard: Res<ButtonInput<KeyCode>>,
    mut opened: ResMut<Opened>,
    mut flight: ResMut<CameraFlight>,
    nodes: Query<(&EstateNode, &Transform)>,
) {
    if ui_pointer.wants_keyboard || !keyboard.just_pressed(KeyCode::Backspace) {
        return;
    }
    let nodes = nodes
        .iter()
        .map(|(node, transform)| place_of(node, transform));
    close_last(&mut opened, &mut flight, nodes);
}

/// Put away the panel covering a narrow window with Escape: the one on top, if
/// several are pinned.
///
/// Its node stays selected, unlike with the panel's own close button. A motion
/// with nothing selected goes to the node nearest the middle of the view, which
/// is the one the view flew to when it was selected: the same panel would come
/// straight back up.
///
/// A sheet has the keyboard for as long as it is up, so this doesn't ask
/// [`UiPointerState`] for it.
pub fn put_sheet_away(
    mut commands: Commands,
    keyboard: Res<ButtonInput<KeyCode>>,
    sheets: Query<(&NodePanelUi, &ComputedStackIndex), With<ModalRoot>>,
) {
    if !keyboard.just_pressed(KeyCode::Escape) {
        return;
    }
    let on_top = sheets.iter().max_by_key(|(_, at)| at.0);
    if let Some((panel, _)) = on_top
        && let Ok(mut node) = commands.get_entity(panel.node)
    {
        node.remove::<PanelPinned>().insert(SheetPutAway);
    }
}

/// Fit the view to everything on screen with Home.
pub fn fit_on_key(
    ui_pointer: Res<UiPointerState>,
    keyboard: Res<ButtonInput<KeyCode>>,
    mut flight: ResMut<CameraFlight>,
    windows: Query<&Window, With<PrimaryWindow>>,
    extent: EstateExtent,
) {
    if ui_pointer.wants_keyboard || !keyboard.just_pressed(KeyCode::Home) {
        return;
    }
    let Ok(window) = windows.single() else {
        return;
    };
    if let Some((center, scale)) = extent.fit(
        Vec2::new(window.width(), window.height()),
        CAMERA_ZOOM_RANGE,
    ) {
        flight.to(center, scale);
    }
}

/// Take the view to where [`GoTo`] is headed.
///
/// Opening what the node is inside puts it on screen a frame later, once
/// [`sync_estate`] has run, so until then this waits.
#[allow(clippy::too_many_arguments)]
pub fn go_to(
    mut commands: Commands,
    mut going: ResMut<GoTo>,
    graph: Res<EstateGraph>,
    mut opened: ResMut<Opened>,
    mut flight: ResMut<CameraFlight>,
    selected: Query<Entity, With<Selected>>,
    nodes: Query<(Entity, &EstateNode, &Slot, &Transform)>,
) {
    let Some(path) = going.0.clone() else {
        return;
    };
    let Some(index) = graph.0.index_of(&path) else {
        going.0 = None;
        return;
    };
    if opened.bypass_change_detection().reveal(&graph.0, &path) {
        opened.set_changed();
        return;
    }

    if !graph.0.nodes[index].children.is_empty() && opened.is_open(&path) {
        let on_screen = nodes
            .iter()
            .map(|(_, node, _, transform)| place_of(node, transform));
        let Some(&middle) = middles(on_screen).get(path.as_str()) else {
            return;
        };
        flight.to(middle, 1.0);
    } else {
        let Some((entity, _, slot, _)) = nodes.iter().find(|(_, node, ..)| node.path == path)
        else {
            return;
        };
        // Where it is going rather than where it is: it may be on its way
        // out of whatever was just opened.
        flight.to(slot.0, 1.0);
        select_only(&mut commands, &selected, Some(entity));
    }
    going.0 = None;
}

/// Ease the camera toward where [`CameraFlight`] is headed.
pub fn fly_camera(
    time: Res<Time>,
    panning: Res<PanningState>,
    mut flight: ResMut<CameraFlight>,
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
    // Scrolling during the flight is overridden rather than fought: the
    // projection's scale is rewritten every frame.
    ortho.scale = start_scale + (target_scale - start_scale) * eased;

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

        // The panel is a fixed width, and what a file writes is often one long
        // word: an image pinned by digest, an ARN, a base DN. Break such a word
        // where it meets the edge rather than letting it run out of the panel.
        let wrapped = |content: String, role: Role| {
            (
                text(theme, content, size, role),
                TextLayout::linebreak(LineBreak::WordOrCharacter),
            )
        };

        ctx.children(|body| {
            body.spawn(wrapped(node.kind.clone(), Role::TextMuted));
            if !node.description.is_empty() {
                body.spawn(wrapped(node.description.clone(), Role::Text));
            }
            for (label, value) in &node.details {
                body.spawn(wrapped(format!("{label}: {value}"), Role::Text));
            }
            if let Some(contents) = contents {
                body.spawn(wrapped(contents, Role::Text));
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
    use crate::drag::Dragging;
    use crate::model::Estate;
    use crate::terrain::RIM;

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
    fn revealing_opens_what_a_node_is_inside_but_not_the_node() {
        let graph = graph();
        let mut opened = Opened::default();
        assert!(opened.reveal(&graph, "shop/api"));
        assert_eq!(opened.paths(), ["shop"]);
        assert!(opened.reveal(&graph, "shop/api/auth"));
        assert_eq!(opened.paths(), ["shop", "shop/api"]);
        // On screen already, at the top level, or not there at all.
        assert!(!opened.reveal(&graph, "shop/worker"));
        assert!(!opened.reveal(&graph, "web"));
        assert!(!opened.reveal(&graph, "nowhere"));
        assert_eq!(opened.paths(), ["shop", "shop/api"]);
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
    fn a_link_is_drawn_between_the_edges_of_its_ends() {
        let from = LinkEnd::Node {
            center: Vec2::ZERO,
            radius: 50.0,
        };
        let to = LinkEnd::Node {
            center: Vec2::new(300.0, 0.0),
            radius: 60.0,
        };
        assert_eq!(
            link_segment(&from, &to),
            Some((Vec2::new(50.0, 0.0), Vec2::new(240.0, 0.0)))
        );
    }

    #[test]
    fn a_link_to_an_open_composite_stops_at_its_terrain() {
        let region = TerrainRegion {
            path: vec!["shop".to_string()],
            centroid: Vec2::new(1000.0, 0.0),
            radii: [400.0; RIM],
        };
        let from = LinkEnd::Node {
            center: Vec2::ZERO,
            radius: 50.0,
        };
        let to = LinkEnd::Terrain(&region);
        let (start, end) = link_segment(&from, &to).unwrap();
        assert_eq!(start, Vec2::new(50.0, 0.0));
        assert!(end.distance(Vec2::new(600.0, 0.0)) < 1e-3, "{end}");
    }

    #[test]
    fn overlapping_ends_have_nothing_drawn_between_them() {
        let from = LinkEnd::Node {
            center: Vec2::ZERO,
            radius: 50.0,
        };
        let to = LinkEnd::Node {
            center: Vec2::new(80.0, 0.0),
            radius: 50.0,
        };
        assert_eq!(link_segment(&from, &to), None);
    }

    #[test]
    fn a_link_leaves_room_for_its_label() {
        // Along the label, the gap is as wide as the label.
        let level = label_gap(10, Vec2::X, 1.0);
        assert!(level > 10.0 * LINK_LABEL_ADVANCE * LINK_LABEL_SIZE);
        // Across it, only as tall.
        let upright = label_gap(10, Vec2::Y, 1.0);
        assert!(upright < level / 3.0, "{upright} against {level}");
        // It grows with the label as the view pulls out, and an unlabelled
        // link has none.
        assert_eq!(label_gap(10, Vec2::X, 2.0), level * 2.0);
        assert_eq!(label_gap(0, Vec2::X, 1.0), 0.0);
    }

    #[test]
    fn a_label_sits_on_a_long_link_and_beside_a_short_one() {
        let start = Vec2::ZERO;

        let (at, gap) = place_label(start, Vec2::new(600.0, 0.0), 10, 1.0);
        assert_eq!(at, Vec2::new(300.0, 0.0));
        assert!(gap > 0.0);

        // Too short to show on both sides of the label: the label moves above
        // it and the link is drawn whole.
        let (at, gap) = place_label(start, Vec2::new(120.0, 0.0), 10, 1.0);
        assert_eq!(gap, 0.0);
        assert_eq!(at.x, 60.0);
        assert!(at.y > 0.0, "{at}");

        // Above it whichever way the link points.
        let (at, _) = place_label(Vec2::new(120.0, 0.0), start, 10, 1.0);
        assert!(at.y > 0.0, "{at}");

        // An unlabelled link has nothing to make room for.
        assert_eq!(
            place_label(start, Vec2::new(120.0, 0.0), 0, 1.0),
            (Vec2::new(60.0, 0.0), 0.0)
        );
    }

    #[test]
    fn labels_are_not_drawn_over_each_other() {
        let overlap = |a: Vec2, b: Vec2, chars: usize| {
            let (a, b) = (
                label_box(a, chars, 1.0).unwrap(),
                label_box(b, chars, 1.0).unwrap(),
            );
            !a.intersect(b).is_empty()
        };

        // Two short links in neighbouring lanes, as a link between two open
        // composites and one between things inside them are: the first label
        // goes above, the second below instead of on top of it.
        let upper = [Vec2::new(0.0, 4.0), Vec2::new(100.0, 4.0)];
        let lower = [Vec2::new(0.0, 0.0), Vec2::new(120.0, 0.0)];
        let at = place_labels(&[(&upper, 11), (&lower, 9)], &[], 1.0);
        assert_eq!(at[0], place_label(upper[0], upper[1], 11, 1.0).0);
        assert!(at[1].y < 0.0, "{at:?}");
        assert!(!overlap(at[0], at[1], 11), "{at:?}");

        // Two long links side by side: the first keeps the middle of its
        // link, the second slides along its own and stays on it.
        let one = [Vec2::new(0.0, 4.0), Vec2::new(600.0, 4.0)];
        let two = [Vec2::new(0.0, 0.0), Vec2::new(600.0, 0.0)];
        let at = place_labels(&[(&one, 10), (&two, 10)], &[], 1.0);
        assert_eq!(at[0], Vec2::new(300.0, 4.0));
        assert_eq!(at[1].y, 0.0);
        assert!(!overlap(at[0], at[1], 10), "{at:?}");

        // A third label on the same short stretch has nowhere free, and stays
        // where it would have been rather than going missing. A link whose
        // longest stretch is taken on both sides has its label on the next.
        let short = [Vec2::ZERO, Vec2::new(130.0, 0.0)];
        let bent = [Vec2::ZERO, Vec2::new(130.0, 0.0), Vec2::new(130.0, 120.0)];
        let at = place_labels(
            &[(&short, 10), (&short, 10), (&short, 10), (&bent, 10)],
            &[],
            1.0,
        );
        assert!(at[0].y > 0.0 && at[1].y < 0.0, "{at:?}");
        assert_eq!(at[2], at[0]);
        assert_eq!(at[3], Vec2::new(130.0, 60.0));

        // A label with nothing in its way is in the middle of its link.
        let alone = [Vec2::ZERO, Vec2::new(600.0, 0.0), Vec2::new(600.0, 100.0)];
        let middle = Vec2::new(300.0, 0.0);
        assert_eq!(place_labels(&[(&alone, 10)], &[], 1.0), [middle]);

        // A node there, or the card under one, would be drawn over it. It
        // moves along its link like a label with another in its way.
        let node = Rect::from_corners(Vec2::new(280.0, -30.0), Vec2::new(320.0, 30.0));
        let at = place_labels(&[(&alone, 10)], &[node], 1.0)[0];
        assert!(at.y == 0.0 && at.x > 320.0 && at.x < 600.0, "{at}");
        assert!(
            text_box(at, 10, 1.0).unwrap().intersect(node).is_empty(),
            "{at}"
        );
        // No further than it has to: the next place back is still over it.
        let back = at - Vec2::X * LINK_LABEL_SIZE;
        assert!(!text_box(back, 10, 1.0).unwrap().intersect(node).is_empty());

        // With nowhere on the link that is clear, it stays in the middle
        // rather than going missing.
        let everywhere = Rect::from_corners(Vec2::splat(-100.0), Vec2::splat(700.0));
        assert_eq!(place_labels(&[(&alone, 10)], &[everywhere], 1.0), [middle]);

        // Only a node over its text moves a label. One that reaches no
        // further than the room around the text leaves it where it is.
        let text = text_box(middle, 10, 1.0).unwrap();
        let room = label_box(middle, 10, 1.0).unwrap();
        assert!(room.min.x < text.min.x && room.max.y > text.max.y);
        let near = Rect::from_corners(Vec2::new(200.0, -30.0), Vec2::new(text.min.x, 30.0));
        assert!(!near.intersect(room).is_empty());
        assert_eq!(place_labels(&[(&alone, 10)], &[near], 1.0), [middle]);

        // A label that has to move doesn't take the place of one that is
        // fine where it is, even one that comes after it. The first link's
        // label is under a node and would move along to where the second
        // link crosses it, which is where the second's label is: it goes on
        // past that instead.
        let across = [Vec2::ZERO, Vec2::new(600.0, 0.0)];
        let node = Rect::from_corners(Vec2::new(262.0, -5.0), Vec2::new(280.0, 5.0));
        let moved = place_labels(&[(&across, 10)], &[node], 1.0)[0];
        assert!(moved.y == 0.0 && moved.x > 300.0, "{moved}");
        let down = [Vec2::new(moved.x, 300.0), Vec2::new(moved.x, -300.0)];
        let at = place_labels(&[(&across, 10), (&down, 2)], &[node], 1.0);
        assert_eq!(at[1], Vec2::new(moved.x, 0.0));
        assert!(at[0].y == 0.0 && at[0].x > moved.x, "{at:?}");
        let (first, second) = (label_box(at[0], 10, 1.0), label_box(at[1], 2, 1.0));
        assert!(first.unwrap().intersect(second.unwrap()).is_empty());
        let text = text_box(at[0], 10, 1.0).unwrap();
        assert!(text.intersect(node).is_empty(), "{at:?}");

        // One that has to move doesn't move onto a node: the second label
        // of the two side by side slides the other way instead.
        let ahead = place_labels(&[(&one, 10), (&two, 10)], &[], 1.0)[1];
        let node = Rect::from_center_half_size(ahead, Vec2::splat(20.0));
        let at = place_labels(&[(&one, 10), (&two, 10)], &[node], 1.0);
        assert_eq!(at[1].y, 0.0);
        assert!((at[1].x - 300.0) * (ahead.x - 300.0) < 0.0, "{at:?}");
        assert!(
            label_box(at[1], 10, 1.0)
                .unwrap()
                .intersect(node)
                .is_empty(),
            "{at:?}"
        );
    }

    #[test]
    fn a_label_keeps_off_the_arrowheads() {
        // Another link ends in the middle of this one, where its label would
        // be. The label moves along until it is past the arrowhead, and no
        // further.
        let across = [Vec2::ZERO, Vec2::new(600.0, 0.0)];
        let down = [Vec2::new(300.0, 200.0), Vec2::new(300.0, 0.0)];
        let head = arrowhead_box(&down, 1.0).unwrap();
        let hides = |at: Vec2| !text_box(at, 10, 1.0).unwrap().intersect(head).is_empty();
        assert!(hides(Vec2::new(300.0, 0.0)));
        let at = place_labels(&[(&across, 10), (&down, 0)], &[], 1.0)[0];
        assert!(at.y == 0.0 && at.x > 300.0 && !hides(at), "{at}");
        assert!(hides(at - Vec2::X * LINK_LABEL_SIZE), "{at}");

        // A short link that turns up just before it ends: above it, its label
        // would be over its own arrowhead, so it goes below.
        let turning = [
            Vec2::ZERO,
            Vec2::new(-95.0, 0.0),
            Vec2::new(-95.0, 23.0),
            Vec2::new(-124.0, 23.0),
        ];
        let [above, below] = beside(turning[0], turning[1], 1.0);
        assert_eq!(place_label(turning[0], turning[1], 16, 1.0).0, above);
        assert_eq!(place_labels(&[(&turning, 16)], &[], 1.0), [below]);

        // Being behind a node is worse. With nodes over every other place, it
        // is over the arrowhead after all.
        let under = Rect::new(-300.0, -100.0, 300.0, -1.0);
        let left = Rect::new(-300.0, -100.0, -113.0, 100.0);
        assert_eq!(
            place_labels(&[(&turning, 16)], &[under, left], 1.0),
            [above]
        );
    }

    #[test]
    fn a_label_beside_a_short_link_moves_along_it() {
        // Too short for the label to be on it, and a node in the way of the
        // middle on both sides.
        let short = [Vec2::ZERO, Vec2::new(100.0, 0.0)];
        let node = Rect::from_center_half_size(Vec2::new(50.0, 0.0), Vec2::new(5.0, 30.0));
        let at = place_labels(&[(&short, 4)], &[node], 1.0)[0];
        assert_eq!(at.y, LINK_LABEL_SIZE);
        let text = text_box(at, 4, 1.0).unwrap();
        assert!(text.min.x >= node.max.x && text.max.x <= 100.0, "{text:?}");
    }

    #[test]
    fn boxes_are_clear_of_what_none_of_them_overlaps() {
        // Boxes of very different widths, scattered by a small generator.
        let mut seed = 1u32;
        let mut next = |below: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            ((seed >> 16) % below) as f32
        };
        let mut scatter = |count: usize, widest: u32| -> Vec<Rect> {
            (0..count)
                .map(|_| {
                    let min = Vec2::new(next(1000), next(1000));
                    Rect::from_corners(min, min + Vec2::new(1.0 + next(widest), 1.0 + next(40)))
                })
                .collect()
        };
        let mut all = scatter(60, 20);
        all.extend(scatter(3, 400));
        let sorted = Boxes::new(all.clone());
        let mut grown = Boxes::default();
        for &one in &all {
            grown.insert(one);
        }

        let mut clear = 0;
        for own in scatter(500, 120) {
            let expected = all.iter().all(|other| own.intersect(*other).is_empty());
            assert_eq!(sorted.clear_of(own), expected, "{own:?}");
            assert_eq!(grown.clear_of(own), expected, "{own:?}");
            clear += usize::from(expected);
        }
        assert!((50..450).contains(&clear), "{clear} of 500 were clear");
        assert!(Boxes::default().clear_of(all[0]));
    }

    #[test]
    fn a_card_covers_more_of_the_world_the_further_out_the_view_is() {
        // A card 100 pixels by 46, hung 55 pixels under the middle of a node
        // 88 world units across.
        let card = |scale: f32| {
            card_box(
                Vec2::new(10.0, 20.0),
                44.0,
                Vec2::new(0.0, 55.0),
                Vec2::new(100.0, 46.0),
                scale,
            )
        };
        assert_eq!(card(1.0), Rect::new(-40.0, -81.0, 60.0, -35.0));
        // Pulled out, the same pixels are twice as much of the world.
        assert_eq!(card(2.0), Rect::new(-90.0, -182.0, 110.0, -90.0));
        // Pushed in, the node's lower edge is 88 pixels under its middle and
        // the card starts just under that instead: half as big, but no nearer.
        let top = 20.0 - top_under(55.0, 44.0, 0.5) * 0.5;
        assert!(top < 20.0 - 44.0, "{top}");
        assert_eq!(card(0.5), Rect::new(-15.0, top - 23.0, 35.0, top));
    }

    #[test]
    fn no_link_is_drawn_through_a_label() {
        let length = |pieces: &[(Vec2, Vec2)]| -> f32 {
            pieces.iter().map(|(start, end)| start.distance(*end)).sum()
        };
        let (start, end) = (Vec2::ZERO, Vec2::new(600.0, 0.0));

        // A label on its own link leaves the same gap as before.
        let (at, gap) = place_label(start, end, 10, 1.0);
        let label = label_box(at, 10, 1.0).unwrap();
        let pieces = uncovered(start, end, &[label]);
        assert_eq!(pieces.len(), 2);
        assert!((600.0 - length(&pieces) - gap).abs() < 1e-3);
        assert_eq!(pieces[0].0, start);
        assert_eq!(pieces[1].1, end);

        // A link in the next lane is cut where it passes behind the label,
        // and so is one crossing it.
        let lane = uncovered(Vec2::new(0.0, 10.0), Vec2::new(600.0, 10.0), &[label]);
        assert_eq!(lane.len(), 2);
        assert!(lane[0].1.x <= label.min.x + 1e-3 && lane[1].0.x >= label.max.x - 1e-3);
        let across = uncovered(Vec2::new(300.0, -100.0), Vec2::new(300.0, 100.0), &[label]);
        assert_eq!(across.len(), 2);
        assert!((200.0 - length(&across) - (label.max.y - label.min.y)).abs() < 1e-3);

        // One that passes it by, or runs along its edge, is drawn whole.
        let clear = Vec2::new(0.0, label.max.y);
        assert_eq!(
            uncovered(clear, clear + Vec2::X * 600.0, &[label]),
            [(clear, clear + Vec2::X * 600.0)]
        );
        assert_eq!(
            uncovered(Vec2::new(0.0, 50.0), Vec2::new(600.0, 50.0), &[label]).len(),
            1
        );

        // Two labels on one stretch cut it in three; one that ends inside a
        // label stops at its edge.
        let other = label_box(Vec2::new(100.0, 0.0), 4, 1.0).unwrap();
        assert_eq!(uncovered(start, end, &[label, other]).len(), 3);
        let ending = uncovered(start, at, &[label]);
        assert_eq!(ending.len(), 1);
        assert!(ending[0].1.distance(Vec2::new(label.min.x, 0.0)) < 1e-3);

        // A label beside its short link leaves the link whole.
        let (short_end, chars) = (Vec2::new(120.0, 0.0), 10);
        let (at, _) = place_label(start, short_end, chars, 1.0);
        let beside = label_box(at, chars, 1.0).unwrap();
        assert_eq!(uncovered(start, short_end, &[beside]), [(start, short_end)]);
        assert_eq!(label_box(at, 0, 1.0), None);
    }

    #[test]
    fn node_ids_are_stable_and_distinct() {
        assert_eq!(node_id("web/http"), node_id("web/http"));
        assert_ne!(node_id("web/http"), node_id("web/ssh"));
        assert_ne!(node_id("web"), node_id("web/"));
    }

    #[test]
    fn a_middle_is_the_same_whatever_order_the_nodes_come_in() {
        // Far enough out that adding them up in another order lands on
        // another float.
        let nodes = [("a/0", 3.0e7), ("a/1", 1.0), ("a/2", -3.0e7), ("a/3", 1.0)]
            .map(|(path, x)| (path, Vec2::new(x, 0.0)));
        let [a, b, c, d] = nodes;
        for other in [[d, c, b, a], [a, c, b, d], [b, d, a, c]] {
            assert_eq!(middles(other.into_iter()), middles(nodes.into_iter()));
        }
    }

    #[test]
    fn a_middle_counts_everything_inside_and_nothing_beside() {
        let nodes = [
            ("shop/api/auth", Vec2::new(0.0, 0.0)),
            ("shop/api/billing", Vec2::new(60.0, 0.0)),
            // Starts with `shop/api`, but isn't inside it.
            ("shop/apiary", Vec2::new(0.0, 90.0)),
            ("web", Vec2::new(5000.0, 0.0)),
        ];
        // What is inside an open composite inside `shop` counts toward `shop`
        // one node at a time.
        assert_eq!(
            middles(nodes.into_iter()),
            HashMap::from([
                ("shop", Vec2::new(20.0, 30.0)),
                ("shop/api", Vec2::new(30.0, 0.0)),
            ])
        );
    }

    #[test]
    fn the_view_fits_what_it_is_given() {
        let window = Vec2::new(1000.0, 500.0);
        let boxes = [
            Rect::new(-700.0, -50.0, -300.0, 50.0),
            Rect::new(400.0, 0.0, 900.0, 150.0),
        ];

        let (center, scale) = fit_view(boxes.into_iter(), window, 0.5..4.0).unwrap();
        assert_eq!(center, Vec2::new(100.0, 50.0));
        // 1600 wide and 200 tall, in a window of 1000 by 500.
        assert!((scale - 1.6).abs() < 1e-3);

        // Never closer or further than the range allows.
        let (_, scale) = fit_view(boxes.into_iter(), window, 0.5..1.0).unwrap();
        assert_eq!(scale, 1.0);
        assert_eq!(fit_view(std::iter::empty(), window, 0.5..2.0), None);
    }

    #[test]
    fn a_terrain_is_boxed_by_its_rim_and_its_name() {
        // Wider than it is tall, and off to one side of the origin.
        let mut radii = [100.0; RIM];
        radii[0] = 300.0;
        radii[RIM / 2] = 250.0;
        let region = TerrainRegion {
            path: vec!["shop".to_string()],
            centroid: Vec2::new(1000.0, 500.0),
            radii,
        };

        let drawn = terrain_box(&region);
        let close = |a: Vec2, b: Vec2| a.distance(b) < 1e-2;
        assert!(close(drawn.min, Vec2::new(750.0, 400.0)), "{drawn:?}");
        // The name is drawn above the top of the rim.
        assert!(
            close(drawn.max, Vec2::new(1300.0, 600.0 + TERRAIN_NAME_ROOM)),
            "{drawn:?}"
        );
    }

    /// The plugin in a windowless app, drawing `text`.
    mod in_an_app {
        use super::*;
        use crate::drag::test_drag::{card, spawn_view};
        use crate::input::test_hotkey::press;
        use crate::ui::node_panel::Verbosity;
        use bevy::ecs::system::RunSystemOnce;
        use bevy::input::keyboard::{Key, KeyboardInput};
        use bevy::input::mouse::MouseScrollUnit;
        use bevy::input::touch::TouchPhase;
        use bevy::time::TimeUpdateStrategy;
        use bevy_rapier2d::prelude::{NoUserData, RapierPhysicsPlugin};
        use bevy_svg::prelude::Svg;
        use std::time::Duration;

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

        /// Sixty frames a second, whatever the machine running the test
        /// manages.
        const FRAME: Duration = Duration::from_micros(16_667);

        fn app(text: &str) -> App {
            let mut app = unstarted(text);
            app.update();
            app
        }

        /// The app before its first frame, for a test that adds to it.
        fn unstarted(text: &str) -> App {
            let mut app = App::new();
            app.add_plugins((MinimalPlugins, AssetPlugin::default()))
                .insert_resource(TimeUpdateStrategy::ManualDuration(FRAME))
                .init_asset::<Svg>()
                .add_message::<MouseWheel>()
                .add_message::<KeyboardInput>()
                .init_resource::<UiPointerState>()
                .init_resource::<ButtonInput<MouseButton>>()
                .init_resource::<ButtonInput<KeyCode>>()
                .init_resource::<PanningState>()
                .init_resource::<ActiveNodePanel>()
                .init_asset::<Mesh>()
                .init_asset::<ColorMaterial>()
                // The sprite plugin's doing in the program. Without it a
                // region has no `Visibility`, `update_terrain_bounds` passes
                // it over, and it stays the small circle it is spawned as.
                .register_required_components::<Mesh2d, Visibility>()
                .add_plugins((crate::terrain::TerrainPlugin, EstatePlugin))
                .insert_resource(EstateGraph::new(graph(text)));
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
                    .query::<&TerrainRegion>()
                    .iter(world)
                    .map(|region| (region.path.last().unwrap().clone(), Presence::Terrain)),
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
            let places = everywhere(app);
            middles(places.iter().map(|(path, at)| (path.as_str(), *at)))[path]
        }

        /// Run for three seconds, which is longer than anything takes to
        /// glide to its slot.
        fn settle(app: &mut App) {
            for _ in 0..180 {
                app.update();
            }
        }

        /// Where every node on screen is, by path.
        fn everywhere(app: &mut App) -> Vec<(String, Vec2)> {
            let world = app.world_mut();
            let mut places: Vec<(String, Vec2)> = world
                .query::<(&EstateNode, &Transform)>()
                .iter(world)
                .map(|(node, transform)| (node.path.clone(), transform.translation.truncate()))
                .collect();
            places.sort_by(|a, b| a.0.cmp(&b.0));
            places
        }

        fn open(app: &mut App, path: &str) {
            let graph = app.world().resource::<EstateGraph>().0.clone();
            assert!(app.world_mut().resource_mut::<Opened>().open(&graph, path));
            app.update();
        }

        /// Give the app the world view's camera, over `at` and zoomed to
        /// `scale`, and the wheel that zooms it.
        fn view(app: &mut App, at: Vec2, scale: f32) {
            app.add_systems(Update, handle_zoom);
            app.world_mut().spawn((
                WorldView,
                Transform::from_translation(at.extend(0.0)),
                Projection::Orthographic(OrthographicProjection {
                    scale,
                    ..OrthographicProjection::default_2d()
                }),
            ));
        }

        fn zoom(app: &mut App) -> f32 {
            app.world_mut()
                .run_system_once(|view: Query<&Projection, With<WorldView>>| view_scale(&view))
                .unwrap()
        }

        fn scroll(app: &mut App, y: f32) {
            scroll_by(app, MouseScrollUnit::Line, y);
        }

        fn scroll_by(app: &mut App, unit: MouseScrollUnit, y: f32) {
            app.world_mut().write_message(MouseWheel {
                unit,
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

            // The children come out of where the node was, into its terrain,
            // which ends up around that spot.
            let api = node(&mut app, "shop/api");
            assert_eq!(position(&app, api), was_at);
            settle(&mut app);
            assert!(position(&app, api).distance(was_at) > 100.0);
            assert!(where_terrain(&mut app, "shop").distance(was_at) < 1.0);
            assert_eq!(
                app.world().get::<TerrainMember>(api).unwrap().segments,
                [("shop".to_string(), "Shop".to_string())]
            );
        }

        /// The badges of a node's children: the text, and the size and depth
        /// of what it is drawn on.
        fn badges(app: &mut App, path: &str) -> Vec<(String, Vec2, f32)> {
            let parent = node(app, path);
            let world = app.world_mut();
            world
                .query::<(&Sprite, &Transform, &Children, &ChildOf)>()
                .iter(world)
                .filter(|(.., child_of)| child_of.parent() == parent)
                .flat_map(|(sprite, backing, children, _)| {
                    children.iter().filter_map(|text| {
                        let label = world.get::<Text2d>(text)?;
                        let depth = world.get::<Transform>(text)?.translation.z;
                        Some((
                            label.0.clone(),
                            sprite.custom_size.unwrap(),
                            backing.translation.z + depth,
                        ))
                    })
                })
                .collect()
        }

        #[test]
        fn a_closed_composite_counts_its_children_on_a_backing() {
            let mut app = app(SHOP);

            // On the icon's corner, a bare count disappears into a light
            // icon, so it is drawn over a backing at least as wide as it.
            let shop = badges(&mut app, "shop");
            let [(count, backing, depth)] = &shop[..] else {
                panic!("shop has one badge, not {shop:?}");
            };
            assert_eq!(count, "+2");
            assert!(backing.x > 2.0 * BADGE_SIZE * BADGE_ADVANCE);
            assert!(backing.y > BADGE_SIZE);
            assert!(*depth > 1.0);

            // A leaf counts nothing.
            assert!(badges(&mut app, "assets").is_empty());
        }

        #[test]
        fn a_link_is_drawn_only_while_both_its_ends_are_on_screen() {
            let mut app = app(SHOP);
            app.update();
            // `shop` to `assets` and `shop` to `web`. The third link is
            // between two of `shop`'s components, which aren't on screen.
            assert_eq!(app.world().resource::<LinkRoutes>().0.len(), 2);

            // Open, `shop` still has its two links, and the one inside it
            // appears once its ends have come apart.
            open(&mut app, "shop");
            settle(&mut app);
            assert_eq!(app.world().resource::<LinkRoutes>().0.len(), 3);

            // Each stops short of the node it points at.
            let web = where_node(&mut app, "web");
            let ends: Vec<Vec2> = app
                .world()
                .resource::<LinkRoutes>()
                .0
                .iter()
                .map(LinkRoute::end)
                .collect();
            assert!(
                ends.iter().any(|end| {
                    let short = end.distance(web);
                    short > 50.0 && short < 70.0
                }),
                "{ends:?} around {web}"
            );
        }

        #[test]
        fn a_link_is_placed_again_when_an_end_moves_and_left_alone_otherwise() {
            let mut app = app(r#"Estate([
                Host(id: "web"),
                Bucket(id: "assets"),
                Link(from: "web", to: "assets", label: "reads"),
            ])"#);
            settle(&mut app);
            let before = app.world().resource::<LinkRoutes>().0.clone();
            assert_eq!(before.len(), 1);

            // Nothing moved: nothing is placed again.
            let tick = app.world().resource_ref::<LinkRoutes>().last_changed();
            app.update();
            assert_eq!(
                app.world().resource_ref::<LinkRoutes>().last_changed(),
                tick
            );

            // An end moved: the link follows it.
            let web = node(&mut app, "web");
            app.world_mut()
                .get_mut::<Transform>(web)
                .unwrap()
                .translation
                .y += 500.0;
            app.update();
            let after = app.world().resource::<LinkRoutes>().0.clone();
            assert_ne!(after[0].points, before[0].points);
        }

        #[test]
        fn selecting_a_node_places_no_link_again() {
            let mut app = app(SHOP);
            settle(&mut app);
            let placed = app.world().resource_ref::<LinkRoutes>().last_changed();

            // A marker moves the node to another archetype, and so the nodes
            // into another order, without moving any of them.
            let web = node(&mut app, "web");
            app.world_mut().entity_mut(web).insert(Selected);
            app.update();
            app.update();

            assert_eq!(
                app.world().resource_ref::<LinkRoutes>().last_changed(),
                placed
            );
        }

        #[test]
        fn zooming_scales_a_link_label_and_keeps_its_route() {
            let mut app = app(r#"Estate([
                Host(id: "web"),
                Bucket(id: "assets"),
                Link(from: "web", to: "assets", label: "reads"),
            ])"#);
            view(&mut app, Vec2::ZERO, 1.0);
            settle(&mut app);
            let before = app.world().resource::<LinkRoutes>().0.clone();

            let world = app.world_mut();
            let mut views = world.query_filtered::<&mut Projection, With<WorldView>>();
            let Projection::Orthographic(ortho) = &mut *views.single_mut(world).unwrap() else {
                unreachable!()
            };
            ortho.scale = 1.5;
            app.update();

            let after = app.world().resource::<LinkRoutes>().0.clone();
            assert_eq!(after[0].points, before[0].points);
            let (was, is) = (before[0].label.unwrap(), after[0].label.unwrap());
            assert!(
                (is.width() - 1.5 * was.width()).abs() < 1e-3,
                "{was:?} to {is:?}"
            );
            let world = app.world_mut();
            let (_, label) = world
                .query::<(&EstateLink, &Transform)>()
                .single(world)
                .unwrap();
            assert_eq!(label.scale, Vec3::splat(1.5));
        }

        #[test]
        fn a_label_moves_out_from_under_a_card() {
            let mut app = app(r#"Estate([
                Host(id: "web"),
                Bucket(id: "assets"),
                Link(from: "web", to: "assets", label: "reads"),
            ])"#);
            view(&mut app, Vec2::ZERO, 1.0);
            settle(&mut app);
            // One under the other, far enough apart that the label has
            // somewhere else to be on the link between them.
            let (web, assets) = (where_node(&mut app, "web"), where_node(&mut app, "assets"));
            drag(&mut app, "assets", web - Vec2::Y * 420.0 - assets);
            let label = |app: &App| app.world().resource::<LinkRoutes>().0[0].label.unwrap();
            let route = |app: &App| app.world().resource::<LinkRoutes>().0[0].points.clone();
            let (middle, straight) = (label(&app), route(&app));
            assert_eq!(middle.center().x, web.x);

            // The card under `web`, as the panel host spawns one, and laid
            // out taller than a real one so that it reaches the middle of
            // the link.
            let node = node(&mut app, "web");
            let card = app
                .world_mut()
                .spawn((
                    NodePanelUi {
                        node,
                        target: PanelTarget::node(node_id("web")),
                        state: PanelState::Collapsed(Verbosity::Normal),
                        key: String::new(),
                        built_by: None,
                    },
                    WorldAnchored {
                        target: node,
                        offset: Vec2::new(0.0, 55.0),
                        clamp: false,
                    },
                    ComputedNode {
                        unrounded_size: Vec2::new(120.0, 200.0),
                        inverse_scale_factor: 1.0,
                        ..default()
                    },
                ))
                .id();
            let covered =
                Rect::from_corners(web + Vec2::new(-60.0, -255.0), web + Vec2::new(60.0, -55.0));
            assert!(!middle.intersect(covered).is_empty(), "{middle:?}");

            // Nothing in the world moved, and the label still does: along its
            // link, which stays where it was.
            app.update();
            let moved = label(&app);
            assert!(moved.intersect(covered).is_empty(), "{moved:?}");
            assert_eq!(moved.center().x, web.x);
            assert_eq!(route(&app), straight);

            // A selected node's panel is not a card under it, and the label
            // is back in the middle, as it is with no panel at all.
            app.world_mut().get_mut::<NodePanelUi>(card).unwrap().state = PanelState::Expanded;
            app.update();
            assert_eq!(label(&app), middle);
            app.world_mut().entity_mut(card).despawn();
            app.update();
            assert_eq!(label(&app), middle);
        }

        #[test]
        fn two_links_between_the_same_pair_each_have_their_label() {
            let mut app = app(r#"Estate([
                Host(id: "web"),
                Bucket(id: "assets"),
                Link(from: "web", to: "assets", label: "reads"),
                Link(from: "web", to: "assets", label: "writes to"),
            ])"#);
            app.update();

            let boxes: Vec<Rect> = app
                .world()
                .resource::<LinkRoutes>()
                .0
                .iter()
                .filter_map(|route| route.label)
                .collect();
            assert_eq!(boxes.len(), 2);
            assert!(boxes[0].intersect(boxes[1]).is_empty(), "{boxes:?}");

            // Each label is shown in the middle of a box of its own size,
            // not both in the one box.
            let world = app.world_mut();
            for label in ["reads", "writes to"] {
                let (at, visibility) = world
                    .query::<(&Text2d, &Transform, &Visibility)>()
                    .iter(world)
                    .find(|(text, ..)| text.0 == label)
                    .map(|(_, transform, visibility)| {
                        (transform.translation.truncate(), *visibility)
                    })
                    .unwrap();
                assert_eq!(visibility, Visibility::Inherited, "{label}");
                let size = label_size(label.chars().count(), 1.0);
                assert!(
                    boxes.iter().any(|rect| {
                        rect.min.midpoint(rect.max).distance(at) < 1e-3
                            && (rect.max - rect.min).distance(size) < 1e-3
                    }),
                    "{label} at {at} is in none of {boxes:?}"
                );
            }
        }

        #[test]
        fn the_same_estate_is_drawn_the_same_way_every_time() {
            let mut first = app(SHOP);
            let mut second = app(SHOP);
            assert_eq!(everywhere(&mut first), everywhere(&mut second));

            // And it starts out arranged: nothing has anywhere to go.
            let at_once = everywhere(&mut first);
            settle(&mut first);
            assert_eq!(everywhere(&mut first), at_once);

            for app in [&mut first, &mut second] {
                open(app, "shop/api");
                settle(app);
            }
            assert_eq!(everywhere(&mut first), everywhere(&mut second));
        }

        #[test]
        fn nodes_arrive_at_their_slots_and_stay_there() {
            let mut app = app(SHOP);
            open(&mut app, "shop");
            // They have somewhere to go...
            let leaving = everywhere(&mut app);
            settle(&mut app);
            let arrived = everywhere(&mut app);
            assert_ne!(leaving, arrived);

            // ...and get exactly there, not nearly.
            let world = app.world_mut();
            for (node, slot, transform) in world
                .query::<(&EstateNode, &Slot, &Transform)>()
                .iter(world)
            {
                assert_eq!(transform.translation.truncate(), slot.0, "{}", node.path);
            }
            for _ in 0..600 {
                app.update();
            }
            assert_eq!(everywhere(&mut app), arrived);
        }

        #[test]
        fn the_world_views_own_layouts_are_switched_off() {
            use bevy_rapier2d::prelude::{ExternalForce, Velocity};

            let mut app = unstarted(SHOP);
            app.add_plugins(crate::layout::LayoutPlugin);
            app.update();
            open(&mut app, "shop");

            // The force layout would push every node away from the others and
            // slow this one down.
            let web = node(&mut app, "web");
            app.world_mut().get_mut::<Velocity>(web).unwrap().linear = Vec2::X;
            // And the terrain layout would reel this one in, and push the two
            // regions, which are on top of each other, apart.
            let stray = Vec2::new(5000.0, 0.0);
            let members = ["shop", "other"].map(|key| {
                let segments = vec![(key.to_string(), key.to_string())];
                [Vec2::ZERO, stray].map(|at| {
                    app.world_mut()
                        .spawn((
                            TerrainMember {
                                segments: segments.clone(),
                            },
                            Transform::from_translation(at.extend(0.0)),
                        ))
                        .id()
                })
            });
            for _ in 0..10 {
                app.update();
            }

            let world = app.world_mut();
            assert_eq!(world.get::<Velocity>(web).unwrap().linear, Vec2::X);
            for force in world.query::<&ExternalForce>().iter(world) {
                assert_eq!(force.force, Vec2::ZERO);
            }
            for [middle, far] in members {
                assert_eq!(position(&app, middle), Vec2::ZERO);
                assert_eq!(position(&app, far), stray);
            }
        }

        #[test]
        fn the_physics_leaves_nodes_where_the_layout_put_them() {
            // With the physics every node has a body in, as in the program.
            let mut app = unstarted(SHOP);
            app.add_plugins((
                TransformPlugin,
                RapierPhysicsPlugin::<NoUserData>::default(),
            ));
            app.update();

            // The two children come out of the same spot, one on top of the
            // other, which two bodies free to move would not stand for.
            open(&mut app, "shop");
            settle(&mut app);
            let arrived = everywhere(&mut app);
            let world = app.world_mut();
            for (node, slot, transform) in world
                .query::<(&EstateNode, &Slot, &Transform)>()
                .iter(world)
            {
                assert_eq!(transform.translation.truncate(), slot.0, "{}", node.path);
            }
            settle(&mut app);
            assert_eq!(everywhere(&mut app), arrived);
        }

        /// Pick up the node at `path`, move it `by`, and put it down.
        fn drag(app: &mut App, path: &str, by: Vec2) {
            let entity = node(app, path);
            let put = position(app, entity) + by;
            app.world_mut().entity_mut(entity).insert(Dragging {
                moved: true,
                ..default()
            });
            app.world_mut()
                .get_mut::<Transform>(entity)
                .unwrap()
                .translation = put.extend(0.0);
            app.update();
            app.world_mut().entity_mut(entity).remove::<Dragging>();
            settle(app);
        }

        #[test]
        fn clicking_a_node_on_its_way_to_its_slot_leaves_it_to_get_there() {
            let mut app = app(SHOP);
            open(&mut app, "shop");
            // The children have only just set off from where "shop" was.
            app.update();
            let entity = node(&mut app, "shop/worker");
            let slot = app.world().get::<Slot>(entity).unwrap().0;
            assert_ne!(position(&app, entity), slot);

            // Pressed and held, as a click is before it comes up.
            app.world_mut()
                .entity_mut(entity)
                .insert(Dragging::default());
            for _ in 0..10 {
                app.update();
            }
            app.world_mut().entity_mut(entity).remove::<Dragging>();
            settle(&mut app);

            assert_eq!(position(&app, entity), slot);
            assert!(app.world().resource::<Moved>().0.is_empty());
        }

        const MOVE: Vec2 = Vec2::new(333.0, -77.0);

        #[test]
        fn a_dragged_node_stays_where_it_is_put_down() {
            let mut app = app(SHOP);
            let put = where_node(&mut app, "web") + MOVE;
            drag(&mut app, "web", MOVE);
            assert_eq!(where_node(&mut app, "web"), put);
            assert_eq!(app.world().resource::<Moved>().0["web"], MOVE);

            // Picked up again, it has been moved by both.
            drag(&mut app, "web", MOVE);
            assert_eq!(where_node(&mut app, "web"), put + MOVE);
            assert_eq!(app.world().resource::<Moved>().0["web"], 2.0 * MOVE);
        }

        #[test]
        fn a_dragged_node_keeps_its_move_when_the_estate_is_arranged_again() {
            let mut moved = app(SHOP);
            drag(&mut moved, "web", MOVE);
            let mut unmoved = app(SHOP);
            for app in [&mut moved, &mut unmoved] {
                open(app, "shop");
                settle(app);
            }

            // Everything is where it would have been, and the node the user
            // moved is as far from there as they moved it.
            let expected: Vec<(String, Vec2)> = everywhere(&mut unmoved)
                .into_iter()
                .map(|(path, at)| {
                    let at = if path == "web" { at + MOVE } else { at };
                    (path, at)
                })
                .collect();
            let got = everywhere(&mut moved);
            assert_eq!(got.len(), expected.len());
            for ((path, at), (_, wanted)) in got.iter().zip(&expected) {
                assert!(
                    at.distance(*wanted) < 1e-2,
                    "{path} is at {at}, not {wanted}"
                );
            }
        }

        #[test]
        fn a_moved_composite_opens_where_it_was_put() {
            let mut app = app(SHOP);
            drag(&mut app, "shop", MOVE);
            let put = where_node(&mut app, "shop");
            open(&mut app, "shop");
            settle(&mut app);
            let middle = where_terrain(&mut app, "shop");
            assert!(middle.distance(put) < 1.0, "{middle} from {put}");

            // And closes there again.
            app.world_mut().resource_mut::<Opened>().close("shop");
            app.update();
            settle(&mut app);
            assert!(where_node(&mut app, "shop").distance(put) < 1.0);
        }

        #[test]
        fn what_was_moved_inside_a_composite_is_there_when_it_opens_again() {
            let mut app = app(SHOP);
            open(&mut app, "shop");
            settle(&mut app);
            drag(&mut app, "shop/api", MOVE);
            let before = everywhere(&mut app);

            app.world_mut().resource_mut::<Opened>().close("shop");
            app.update();
            settle(&mut app);
            open(&mut app, "shop");
            settle(&mut app);

            let after = everywhere(&mut app);
            assert_eq!(after.len(), before.len());
            for ((path, at), (_, was)) in after.iter().zip(&before) {
                assert!(at.distance(*was) < 1e-2, "{path} is at {at}, was at {was}");
            }
        }

        #[test]
        fn a_reload_keeps_the_moves_of_what_is_still_there() {
            let mut app = app(SHOP);
            drag(&mut app, "web", MOVE);
            drag(&mut app, "assets", -MOVE);

            let reloaded = SHOP
                .replace(r#"Bucket(id: "assets"),"#, "")
                .replace(r#"Link(from: "shop", to: "assets", label: "uploads"),"#, "");
            app.world_mut()
                .insert_resource(EstateGraph::new(graph(&reloaded)));
            app.update();

            let moved = &app.world().resource::<Moved>().0;
            assert_eq!(moved.len(), 1, "{moved:?}");
            assert_eq!(moved["web"], MOVE);
        }

        #[test]
        fn opening_makes_room_without_moving_what_was_opened() {
            let mut app = app(SHOP);
            let was_at = where_node(&mut app, "shop");
            open(&mut app, "shop/api");
            settle(&mut app);

            // The terrain is where the node was, and nothing else is in it.
            let middle = where_terrain(&mut app, "shop");
            assert!(middle.distance(was_at) < 1.0, "{middle} from {was_at}");
            let places = everywhere(&mut app);
            for (a, (path, at)) in places.iter().enumerate() {
                for (other, other_at) in &places[a + 1..] {
                    let apart = (*at - *other_at).abs().max_element();
                    assert!(apart > 200.0, "{path} and {other} are {apart} apart");
                }
            }
        }

        #[test]
        fn terrains_nest_as_deep_as_what_is_open() {
            let mut app = app(SHOP);
            assert_eq!(app.world().resource::<TerrainLevels>().0, 1);

            open(&mut app, "shop/api");
            assert_eq!(app.world().resource::<TerrainLevels>().0, 2);
            let auth = node(&mut app, "shop/api/auth");
            assert_eq!(
                app.world()
                    .get::<TerrainMember>(auth)
                    .unwrap()
                    .segments
                    .iter()
                    .map(|(key, _)| key.as_str())
                    .collect::<Vec<_>>(),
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
            app.world_mut().entity_mut(shop).insert(Selected);
            app.world_mut().entity_mut(web).insert(Selected);

            open(&mut app, "shop");

            let world = app.world_mut();
            let selected: Vec<Entity> = world
                .query_filtered::<Entity, With<Selected>>()
                .iter(world)
                .collect();
            assert_eq!(selected, [web]);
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
        fn a_reload_that_draws_a_node_afresh_keeps_it_selected_and_pinned() {
            let mut app = app(SHOP);
            let web = node(&mut app, "web");
            app.world_mut()
                .entity_mut(web)
                .insert((Selected, PanelPinned));

            // `web` has gained a service, which its badge counts.
            let reloaded = graph(&SHOP.replace("Ssh()", "Ssh(), Rdp()"));
            app.world_mut().insert_resource(EstateGraph::new(reloaded));
            app.update();

            let redrawn = node(&mut app, "web");
            assert_ne!(redrawn, web);
            assert_eq!(selected(&mut app), ["web"]);
            let world = app.world_mut();
            let pinned: Vec<Entity> = world
                .query_filtered::<Entity, With<PanelPinned>>()
                .iter(world)
                .collect();
            assert_eq!(pinned, [redrawn]);
        }

        #[test]
        fn scrolling_past_the_closest_zoom_opens_what_is_in_view() {
            let mut app = app(SHOP);
            let shop_at = where_node(&mut app, "shop");
            view(&mut app, shop_at, 0.75);

            // Not yet as close as zoom goes: scrolling in is only zooming,
            // even when that takes the zoom to its limit.
            scroll(&mut app, 1.0);
            assert_eq!(zoom(&mut app), CAMERA_ZOOM_RANGE.start);
            assert!(app.world().resource::<Opened>().paths().is_empty());

            // The next scroll pushes past it.
            scroll(&mut app, 1.0);
            assert_eq!(app.world().resource::<Opened>().paths(), ["shop"]);
            assert!(app.world().resource::<CameraFlight>().is_active());
        }

        #[test]
        fn a_swipe_that_reaches_the_closest_zoom_opens_nothing_with_its_last_pixels() {
            let mut app = app(SHOP);
            let shop_at = where_node(&mut app, "shop");
            view(&mut app, shop_at, 0.75);

            // A notch's worth of a touchpad to the limit, and most of another.
            for _ in 0..19 {
                scroll_by(&mut app, MouseScrollUnit::Pixel, 10.0);
            }
            assert_eq!(zoom(&mut app), CAMERA_ZOOM_RANGE.start);
            assert!(app.world().resource::<Opened>().paths().is_empty());

            // Going on is pushing past it.
            for _ in 0..2 {
                scroll_by(&mut app, MouseScrollUnit::Pixel, 10.0);
            }
            assert_eq!(app.world().resource::<Opened>().paths(), ["shop"]);
        }

        #[test]
        fn scrolling_past_the_furthest_zoom_closes_the_last_one_opened() {
            let mut app = app(SHOP);
            open(&mut app, "web");
            open(&mut app, "shop");

            view(&mut app, Vec2::ZERO, 1.75);
            scroll(&mut app, -1.0);
            assert_eq!(zoom(&mut app), CAMERA_ZOOM_RANGE.end);
            assert_eq!(app.world().resource::<Opened>().paths(), ["web", "shop"]);

            scroll(&mut app, -1.0);
            assert_eq!(app.world().resource::<Opened>().paths(), ["web"]);
        }

        /// Press and let go of the left button with the pointer at `cursor`.
        fn click(app: &mut App, window: Entity, cursor: Vec2) {
            app.world_mut()
                .get_mut::<Window>(window)
                .unwrap()
                .set_cursor_position(Some(cursor));
            app.world_mut()
                .resource_mut::<ButtonInput<MouseButton>>()
                .press(MouseButton::Left);
            app.update();
            let mut mouse = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
            mouse.release(MouseButton::Left);
            mouse.clear();
            app.update();
        }

        #[test]
        fn a_double_click_opens_a_composite_even_once_its_panel_covers_it() {
            const MIDDLE: Vec2 = Vec2::new(400.0, 300.0);
            // Where the second click is, whether a panel is under it by then,
            // and whether that is a double-click on the composite.
            for (second, covered, opens) in [
                (MIDDLE, false, true),
                (MIDDLE, true, true),
                (MIDDLE + 100.0, true, false),
            ] {
                let mut app = app(SHOP);
                let window = spawn_view(app.world_mut());
                let shop_at = where_node(&mut app, "shop");
                let world = app.world_mut();
                let mut camera = world.query_filtered::<&mut GlobalTransform, With<WorldView>>();
                *camera.single_mut(world).unwrap() =
                    GlobalTransform::from_translation(shop_at.extend(0.0));

                click(&mut app, window, MIDDLE);
                assert!(app.world().resource::<Opened>().paths().is_empty());
                app.world_mut()
                    .resource_mut::<UiPointerState>()
                    .over_ui_blocking = covered;
                click(&mut app, window, second);
                assert_eq!(
                    app.world().resource::<Opened>().is_open("shop"),
                    opens,
                    "{second} {covered}"
                );
            }
        }

        #[test]
        fn a_double_click_on_a_composites_card_opens_it() {
            // Below the middle of the window, clear of any node.
            const CARD: Vec2 = Vec2::new(0.0, 200.0);
            let on_card = Vec2::new(400.0, 300.0) + CARD;
            // Whose card it is, what the first click leaves there (the card, or
            // nothing while the panel is on its way), and what opens.
            for (path, card_stays, opens) in [
                ("shop", true, &["shop"][..]),
                ("shop", false, &["shop"]),
                ("assets", true, &[]),
            ] {
                let mut app = app(SHOP);
                let window = spawn_view(app.world_mut());
                let world = app.world_mut();
                // Looking at somewhere else, so only the card is there.
                let mut camera = world.query_filtered::<&mut GlobalTransform, With<WorldView>>();
                *camera.single_mut(world).unwrap() = GlobalTransform::from_xyz(9000.0, 0.0, 0.0);
                let node = node(&mut app, path);
                let card = card(
                    &mut app,
                    node,
                    CARD,
                    Vec2::new(90.0, 40.0),
                    PanelState::Collapsed(Verbosity::Normal),
                );

                click(&mut app, window, on_card);
                assert!(app.world().resource::<Opened>().paths().is_empty());
                if !card_stays {
                    app.world_mut().despawn(card);
                }
                click(&mut app, window, on_card);
                assert_eq!(
                    app.world().resource::<Opened>().paths(),
                    opens,
                    "{path} {card_stays}"
                );
            }
        }

        #[test]
        fn a_click_that_starts_on_the_ui_is_not_the_first_of_two() {
            let mut app = app(SHOP);
            let window = spawn_view(app.world_mut());
            app.world_mut()
                .resource_mut::<UiPointerState>()
                .over_ui_blocking = true;
            for _ in 0..2 {
                click(&mut app, window, Vec2::new(400.0, 300.0));
            }
            assert!(app.world().resource::<Opened>().paths().is_empty());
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

        /// Press the key at `key_code`, which types `typed`, for one frame.
        fn key(app: &mut App, key_code: KeyCode, typed: &str) {
            app.world_mut().write_message(press(key_code, typed));
            app.update();
        }

        /// Press Enter for one frame.
        fn enter(app: &mut App) {
            app.world_mut().write_message(KeyboardInput {
                logical_key: Key::Enter,
                ..press(KeyCode::Enter, "\r")
            });
            app.update();
        }

        /// Press Escape for one frame, and let go of it.
        fn escape(app: &mut App) {
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::Escape);
            app.update();
            let mut keyboard = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keyboard.release(KeyCode::Escape);
            keyboard.clear();
        }

        #[test]
        fn the_keys_go_in_and_out_and_across() {
            let mut app = app(SHOP);
            go(&mut app, "shop");
            settle(&mut app);
            assert_eq!(selected(&mut app), ["shop"]);

            // In: the first thing inside is selected.
            enter(&mut app);
            for _ in 0..3 {
                app.update();
            }
            assert_eq!(app.world().resource::<Opened>().paths(), ["shop"]);
            assert_eq!(selected(&mut app), ["shop/api"]);

            // Across, to what is beside it inside the same thing.
            key(&mut app, KeyCode::KeyW, "w");
            app.update();
            assert_eq!(selected(&mut app), ["shop/worker"]);

            // Out: what it was inside is closed and selected. This `-` is a
            // German keyboard's, where a US one has `/`.
            key(&mut app, KeyCode::Slash, "-");
            for _ in 0..3 {
                app.update();
            }
            assert!(app.world().resource::<Opened>().paths().is_empty());
            assert_eq!(selected(&mut app), ["shop"]);
        }

        /// The nodes whose panel covers the window.
        fn sheets(app: &mut App) -> Vec<String> {
            let world = app.world_mut();
            let mut sheets = world.query_filtered::<&NodePanelUi, With<ModalRoot>>();
            let mut paths: Vec<String> = sheets
                .iter(world)
                .map(|panel| world.get::<EstateNode>(panel.node).unwrap().path.clone())
                .collect();
            paths.sort();
            paths
        }

        /// The app with node panels, in a window as narrow as a phone's.
        fn on_a_phone(text: &str) -> App {
            use crate::node_panel::NodePanelPlugin;
            use crate::ui::icon::IconCache;
            use crate::ui::theme::Theme;
            use bevy::window::WindowResolution;

            let mut app = unstarted(text);
            app.init_asset::<Image>()
                .init_resource::<IconCache>()
                .init_resource::<Theme>()
                .add_plugins(NodePanelPlugin);
            app.world_mut().spawn((
                Window {
                    resolution: WindowResolution::new(400, 800),
                    ..default()
                },
                PrimaryWindow,
            ));
            app.update();
            app
        }

        #[test]
        fn escape_puts_a_sheet_away_and_a_motion_goes_on_from_its_node() {
            let mut app = on_a_phone(SHOP);
            go(&mut app, "shop/api");
            app.update();
            assert_eq!(sheets(&mut app), ["shop/api"]);

            escape(&mut app);
            app.update();
            assert!(sheets(&mut app).is_empty());
            assert_eq!(selected(&mut app), ["shop/api"]);

            // On to the next node, whose own sheet comes up, and back again to
            // the one that was put away.
            for path in ["shop/worker", "shop/api"] {
                key(&mut app, KeyCode::KeyW, "w");
                app.update();
                assert_eq!(selected(&mut app), [path]);
                assert_eq!(sheets(&mut app), [path]);
                escape(&mut app);
                app.update();
            }

            // Selecting the node it is already on brings the sheet back.
            go(&mut app, "shop/api");
            app.update();
            assert_eq!(sheets(&mut app), ["shop/api"]);
        }

        #[test]
        fn escape_puts_pinned_sheets_away_from_the_top() {
            let mut app = on_a_phone(SHOP);
            for path in ["web", "assets", "shop"] {
                let node = node(&mut app, path);
                app.world_mut().entity_mut(node).insert(PanelPinned);
            }
            app.update();
            assert_eq!(sheets(&mut app), ["assets", "shop", "web"]);
            // The order bevy_ui would have drawn them in.
            let world = app.world_mut();
            let roots: Vec<(Entity, Entity)> = world
                .query::<(Entity, &NodePanelUi)>()
                .iter(world)
                .map(|(root, panel)| (root, panel.node))
                .collect();
            for (root, node) in roots {
                let path = &world.get::<EstateNode>(node).unwrap().path;
                let at = ["web", "shop", "assets"].iter().position(|on| on == path);
                world
                    .entity_mut(root)
                    .insert(ComputedStackIndex(at.unwrap() as u32));
            }

            for left in [&["shop", "web"][..], &["web"], &[]] {
                escape(&mut app);
                app.update();
                assert_eq!(sheets(&mut app), left);
            }
        }

        #[test]
        fn the_escape_that_lets_a_sheet_up_doesnt_put_it_away() {
            use crate::node_panel::SheetHeldBack;

            // Closes the way the motion menu does.
            fn close(keyboard: Res<ButtonInput<KeyCode>>, mut held_back: ResMut<SheetHeldBack>) {
                if keyboard.just_pressed(KeyCode::Escape) {
                    held_back.0 = false;
                }
            }

            let mut app = on_a_phone(SHOP);
            app.insert_resource(SheetHeldBack(true))
                .add_systems(Update, close.before(manage_node_panels));
            go(&mut app, "web");
            app.update();
            assert!(sheets(&mut app).is_empty());

            escape(&mut app);
            app.update();
            assert_eq!(sheets(&mut app), ["web"]);
        }

        #[test]
        fn a_requested_motion_is_made_once_whoever_has_the_keyboard() {
            use crate::motion::Motion;

            let mut app = app(SHOP);
            go(&mut app, "shop/api");
            app.world_mut()
                .resource_mut::<UiPointerState>()
                .wants_keyboard = true;
            app.world_mut().resource_mut::<MotionRequest>().0 = Some(Motion::Next);
            // Made again on the second frame, it would be back where it was.
            for _ in 0..2 {
                app.update();
            }
            assert_eq!(selected(&mut app), ["shop/worker"]);
            assert_eq!(app.world().resource::<MotionRequest>().0, None);
        }

        #[test]
        fn the_keys_are_left_to_a_text_field_that_has_them() {
            let mut app = app(SHOP);
            go(&mut app, "shop");
            app.world_mut()
                .resource_mut::<UiPointerState>()
                .wants_keyboard = true;
            enter(&mut app);
            // Nor are they made once the field has gone.
            app.world_mut()
                .resource_mut::<UiPointerState>()
                .wants_keyboard = false;
            for _ in 0..3 {
                app.update();
            }
            assert!(app.world().resource::<Opened>().paths().is_empty());
            assert_eq!(selected(&mut app), ["shop"]);
        }

        fn go(app: &mut App, path: &str) {
            app.world_mut().resource_mut::<GoTo>().path(path);
            // One frame to open the way, one for the node to be put on screen
            // and one to find it there.
            for _ in 0..3 {
                app.update();
            }
        }

        fn flying_to(app: &App) -> Option<Vec2> {
            let flight = app.world().resource::<CameraFlight>();
            flight.target.map(|(center, _)| center)
        }

        fn selected(app: &mut App) -> Vec<String> {
            let world = app.world_mut();
            let mut paths: Vec<String> = world
                .query_filtered::<&EstateNode, With<Selected>>()
                .iter(world)
                .map(|node| node.path.clone())
                .collect();
            paths.sort();
            paths
        }

        #[test]
        fn going_to_something_deep_opens_the_way_and_selects_it() {
            let mut app = app(SHOP);
            go(&mut app, "shop/api/auth");

            // What it is inside is open, and it isn't, having nothing to open.
            assert_eq!(
                app.world().resource::<Opened>().paths(),
                ["shop", "shop/api"]
            );
            assert_eq!(selected(&mut app), ["shop/api/auth"]);
            assert_eq!(app.world().resource::<GoTo>().pending(), None);

            // Headed for where it is going, not for where it came out.
            let auth = node(&mut app, "shop/api/auth");
            let slot = app.world().get::<Slot>(auth).unwrap().0;
            assert_eq!(flying_to(&app), Some(slot));
            assert_ne!(position(&app, auth), slot);
        }

        #[test]
        fn going_somewhere_else_moves_the_selection() {
            let mut app = app(SHOP);
            go(&mut app, "web");
            go(&mut app, "shop/worker");
            assert_eq!(selected(&mut app), ["shop/worker"]);
            // Nothing was closed on the way.
            assert_eq!(app.world().resource::<Opened>().paths(), ["shop"]);
        }

        #[test]
        fn going_to_an_open_composite_flies_to_its_terrain() {
            let mut app = app(SHOP);
            go(&mut app, "web");
            open(&mut app, "shop");
            settle(&mut app);
            go(&mut app, "shop");

            let middle = where_terrain(&mut app, "shop");
            assert_eq!(flying_to(&app), Some(middle));
            // There is no node to select, so what was selected stays.
            assert_eq!(selected(&mut app), ["web"]);
            assert_eq!(app.world().resource::<Opened>().paths(), ["shop"]);
        }

        #[test]
        fn going_nowhere_is_dropped() {
            let mut app = app(SHOP);
            go(&mut app, "shop/nowhere");
            assert_eq!(app.world().resource::<GoTo>().pending(), None);
            assert!(app.world().resource::<Opened>().paths().is_empty());
            assert_eq!(flying_to(&app), None);

            // Nor is anything gone to that a reload took away on the way.
            app.world_mut().resource_mut::<GoTo>().path("shop/api/auth");
            app.update();
            app.world_mut().insert_resource(EstateGraph::new(graph(
                r#"Estate([Repository(id: "shop", components: [Component(id: "api")])])"#,
            )));
            for _ in 0..3 {
                app.update();
            }
            assert_eq!(app.world().resource::<GoTo>().pending(), None);
            assert_eq!(selected(&mut app), Vec::<String>::new());
        }

        /// One of the examples, closed or with everything open, with its
        /// terrains drawn, once it has settled.
        fn example(name: &str, open_all: bool) -> App {
            let text = std::fs::read_to_string(format!("examples/estates/{name}.ron")).unwrap();
            let mut app = unstarted(&text);
            if open_all {
                let graph = app.world().resource::<EstateGraph>().0.clone();
                app.world_mut().resource_mut::<Opened>().open_all(&graph);
            }
            app.update();
            settle(&mut app);
            app
        }

        /// Whether the stretch from `a` to `b` passes through the inside of
        /// the box from `min` to `max`.
        fn cuts(min: Vec2, max: Vec2, a: Vec2, b: Vec2) -> bool {
            let (lo, hi) = (a.min(b), a.max(b));
            lo.x < max.x && hi.x > min.x && lo.y < max.y && hi.y > min.y
        }

        #[test]
        fn links_run_square_and_around_every_node() {
            for name in ["homelab", "saas", "gesso"] {
                for open_all in [false, true] {
                    let mut app = example(name, open_all);
                    let world = app.world_mut();
                    // Each node's icon and the card under it, less a hair.
                    let boxes: Vec<(String, Vec2, Vec2)> = world
                        .query::<(&EstateNode, &Transform, &NodeHitbox)>()
                        .iter(world)
                        .map(|(node, transform, hitbox)| {
                            let center = transform.translation.truncate();
                            let half = hitbox.radius - 0.5;
                            (
                                node.path.clone(),
                                center - Vec2::new(half, half + CARD_ROOM),
                                center + Vec2::splat(half),
                            )
                        })
                        .collect();
                    let routes = &world.resource::<LinkRoutes>().0;
                    assert!(!routes.is_empty(), "{name}");
                    for route in routes {
                        let points = &route.points;
                        for pair in points.windows(2) {
                            let (a, b) = (pair[0], pair[1]);
                            assert!(
                                (a.x - b.x).abs() < 1e-3 || (a.y - b.y).abs() < 1e-3,
                                "{name} open_all={open_all}: {points:?} isn't square"
                            );
                            for (path, min, max) in &boxes {
                                assert!(
                                    !cuts(*min, *max, a, b),
                                    "{name} open_all={open_all}: {points:?} runs through {path}"
                                );
                            }
                        }
                        // Into a node's side or top, never from underneath.
                        let [.., before, end] = points[..] else {
                            panic!("{points:?}")
                        };
                        let at_a_node = boxes.iter().any(|(_, min, max)| {
                            (*min - end).max(end - *max).max(Vec2::ZERO).length()
                                < LINK_NODE_GAP + 1.0
                        });
                        assert!(
                            !(at_a_node && (before.x - end.x).abs() < 1e-3 && before.y < end.y),
                            "{name} open_all={open_all}: {points:?} arrives from below"
                        );
                    }
                }
            }
        }

        /// The corners of the view the estate is fitted with, in a window the
        /// size of `render`'s.
        fn fitted(app: &mut App) -> (Vec2, Vec2) {
            let window = Vec2::new(1600.0, 1000.0);
            let (center, scale) = app
                .world_mut()
                .run_system_once(move |extent: EstateExtent| extent.fit(window, 0.1..100.0))
                .unwrap()
                .expect("there is something on screen");
            (center - window * scale / 2.0, center + window * scale / 2.0)
        }

        #[test]
        fn the_fitted_view_takes_in_every_terrain_and_its_name() {
            for name in ["homelab", "saas", "gesso"] {
                for open_all in [false, true] {
                    let mut app = example(name, open_all);
                    let (min, max) = fitted(&mut app);
                    let within = |point: Vec2| point.cmpge(min).all() && point.cmple(max).all();
                    let world = app.world_mut();

                    // Terrains that have grown around what is inside them, and
                    // are no longer the small circle each is spawned as.
                    let mut grown = 0;
                    for region in world.query::<&TerrainRegion>().iter(world) {
                        grown += usize::from(region.radii.iter().any(|radius| *radius > 200.0));
                        for (bucket, radius) in region.radii.iter().enumerate() {
                            let angle = bucket as f32 / RIM as f32 * std::f32::consts::TAU;
                            let rim = region.centroid + Vec2::from_angle(angle) * *radius;
                            assert!(
                                within(rim),
                                "{name} open_all={open_all}: {:?} reaches {rim}, out of {min}..{max}",
                                region.path
                            );
                        }
                    }
                    assert_eq!(grown > 0, open_all, "{name}");

                    // A name is a line of text around where its label is,
                    // which is placed from the middle of its region.
                    for (region, children) in
                        world.query::<(&TerrainRegion, &Children)>().iter(world)
                    {
                        for &child in children {
                            let Some(label) = world.get::<Transform>(child) else {
                                continue;
                            };
                            let at = region.centroid + label.translation.truncate();
                            assert!(
                                within(at - 12.0) && within(at + 12.0),
                                "{name} open_all={open_all}: the name of {:?} is at {at}, out of {min}..{max}",
                                region.path
                            );
                        }
                    }

                    for (node, transform) in world.query::<(&EstateNode, &Transform)>().iter(world)
                    {
                        let at = transform.translation.truncate();
                        assert!(
                            within(at - FIT_MARGIN) && within(at + FIT_MARGIN),
                            "{name} open_all={open_all}: {} at {at}, out of {min}..{max}",
                            node.path
                        );
                    }
                }
            }
        }

        #[test]
        fn the_view_is_not_fitted_to_a_terrain_that_is_not_drawn() {
            let mut app = app(SHOP);
            let nodes_only = fitted(&mut app);

            // Far from every node, so the view would have to grow to take it
            // in.
            let region = app
                .world_mut()
                .spawn((
                    TerrainRegion {
                        path: vec!["shop".to_string()],
                        centroid: Vec2::new(5000.0, 0.0),
                        radii: [400.0; RIM],
                    },
                    Visibility::Hidden,
                ))
                .id();
            assert_eq!(fitted(&mut app), nodes_only);

            *app.world_mut().get_mut::<Visibility>(region).unwrap() = Visibility::Inherited;
            let (_, max) = fitted(&mut app);
            assert!(max.x >= 5400.0, "{max}");
        }

        #[test]
        fn the_same_estate_has_its_links_drawn_the_same_way() {
            let first = example("homelab", true);
            let second = example("homelab", true);
            assert_eq!(
                first.world().resource::<LinkRoutes>(),
                second.world().resource::<LinkRoutes>()
            );
        }
    }

    #[test]
    fn a_panel_breaks_a_word_too_long_for_it() {
        use bevy::ecs::system::RunSystemOnce;

        let estate = Estate::from_ron(
            r#"Estate([Cluster(id: "prod", namespaces: [Namespace(id: "shop", workloads: [
                Workload(
                    id: "api",
                    description: "Serves the storefront.",
                    image: "123456789012.dkr.ecr.eu-west-1.amazonaws.com/api@sha256:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
                ),
            ])])])"#,
        )
        .unwrap();
        let (graph, problems) = Graph::build(&estate);
        assert!(problems.is_empty(), "{problems:?}");
        let panel = EstatePanel::new(Arc::new(graph));

        let mut world = World::new();
        let body = world.spawn_empty().id();
        world
            .run_system_once(move |mut commands: Commands| {
                let theme = crate::ui::theme::Theme::default();
                panel.build_detail(&mut PanelCtx {
                    commands: &mut commands,
                    body,
                    node: body,
                    target: PanelTarget::node(node_id("prod/shop/api")),
                    theme: &theme,
                    verbosity: crate::ui::node_panel::Verbosity::Detailed,
                });
            })
            .unwrap();

        let lines: Vec<(String, LineBreak)> = world
            .query::<(&Text, &TextLayout)>()
            .iter(&world)
            .map(|(text, layout)| (text.0.clone(), layout.linebreak))
            .collect();
        assert!(
            lines.iter().any(|(text, _)| text.contains("@sha256:")),
            "{lines:?}"
        );
        for (text, linebreak) in &lines {
            assert_eq!(*linebreak, LineBreak::WordOrCharacter, "{text}");
        }
    }
}
