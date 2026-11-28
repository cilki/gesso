use bevy::prelude::*;
use bevy_rapier2d::{
    dynamics::{Damping, ExternalForce, RigidBody, Velocity},
    geometry::{Collider, Restitution},
};
use bevy_svg::prelude::{Origin, Svg, Svg2d};

/// Marker component for the main world view camera.
#[derive(Component)]
pub struct WorldView;

/// The stable key of a node in the graph.
///
/// Links and activity lines name their endpoints by this rather than by
/// `Entity`, so they can be declared before the node they point at has spawned
/// and survive it being despawned and respawned. The value is opaque here: the
/// application decides what it encodes.
///
/// More than one entity may carry the same id (a node standing in for part of
/// another borrows its id and adds a [`SubNode`]).
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(pub u64);

/// Marker component for selected nodes.
#[derive(Component)]
pub struct Selected;

/// The one piece of data that identifies a node to the user: a hostname, a
/// username, a display name. Shown at the top of the node's panel.
///
/// Whoever spawns a kind of node keeps this current, which is what lets
/// applications name their nodes without this crate knowing what they are.
#[derive(Component, Clone, Default)]
pub struct NodeIdentity(pub String);

/// Overrides the fallback icon on this node's panel — for nodes better
/// identified by an image of their own (a service's favicon) than by a generic
/// glyph.
#[derive(Component, Clone)]
pub struct PanelIcon(pub Handle<Image>);

/// Keeps this node's panel expanded after the node is deselected.
#[derive(Component)]
pub struct PanelPinned;

/// Marker component for nodes that currently can't be reached.
#[derive(Component)]
pub struct Offline;

/// Marker for nodes whose backing device is missing credentials it needs.
/// Inserted and removed by whoever owns the device; the credential node effect
/// draws from it.
#[derive(Component)]
pub struct NeedsCredentials;

/// Marker for nodes that the generic node-selection handler must ignore (nodes
/// with a selection mechanism of their own). They're still draggable.
#[derive(Component)]
pub struct ExcludeFromSelection;

/// Marks a node standing in for something finer-grained than its [`NodeId`]
/// names. Such a node borrows the id of the node it belongs to (or has none)
/// and carries its own key here, which is what tells the two apart.
#[derive(Component, Clone, Copy)]
pub struct SubNode(pub u64);

/// Makes a world entity clickable: the radius, in world units, within which a
/// click counts as hitting it.
///
/// Selection and dragging key on this rather than on [`NodeId`], so nodes
/// without an id get the same interaction without duplicating either system.
/// Carrying the radius per entity also lets differently sized nodes coexist.
#[derive(Component)]
pub struct NodeHitbox {
    pub radius: f32,
}

impl NodeHitbox {
    /// A hitbox matching a node drawn at `diameter` world units across.
    pub fn from_diameter(diameter: f32) -> Self {
        Self {
            radius: diameter / 2.0,
        }
    }
}

/// The desired visual diameter for all nodes
pub const NODE_VISUAL_DIAMETER: f32 = 100.0;

/// Marker component to indicate this node's SVG needs scaling
#[derive(Component)]
pub struct NeedsScaling;

/// Everything a standard node carries: its key, a hitbox, and the physics body
/// the layout systems push around.
#[derive(Bundle)]
pub struct NodeBundle {
    pub id: NodeId,
    pub hitbox: NodeHitbox,
    pub collider: Collider,
    pub rigid_body: RigidBody,
    pub velocity: Velocity,
    pub external_force: ExternalForce,
    pub damping: Damping,
    pub restitution: Restitution,
    pub transform: Transform,
    /// Without this, systems that query for `&mut Visibility` never match a
    /// node and any visibility filter is silently inert.
    pub visibility: Visibility,
}

impl NodeBundle {
    /// A node at `position`, or at a random position near the origin.
    pub fn new(id: NodeId, position: Option<Vec3>) -> Self {
        let (x, y) = if let Some(pos) = position {
            (pos.x, pos.y)
        } else {
            (
                (rand::random::<f32>() - 0.5) * 500.0,
                (rand::random::<f32>() - 0.5) * 500.0,
            )
        };

        Self {
            id,
            hitbox: NodeHitbox::from_diameter(NODE_VISUAL_DIAMETER),
            collider: Collider::ball(50.0),
            rigid_body: RigidBody::Dynamic,
            velocity: Velocity::zero(),
            external_force: ExternalForce::default(),
            damping: Damping {
                linear_damping: 0.0,  // Layout system will handle damping
                angular_damping: 1.0, // Prevent rotation
            },
            restitution: Restitution::coefficient(0.7),
            transform: Transform::from_xyz(x, y, 0.0),
            visibility: Visibility::Inherited,
        }
    }
}

/// Marker component for the SVG child entity
#[derive(Component)]
pub struct NodeSvg;

/// The SVG child of a node, scaled to the node's diameter once it loads.
pub fn node_svg(asset_server: &AssetServer, path: impl Into<String>) -> impl Bundle {
    (
        Svg2d(asset_server.load(path.into())),
        Origin::Center,
        Transform::default(),
        NodeSvg,
        NeedsScaling,
    )
}

/// Spawn a node drawn with the SVG at `icon`, with `extra` on the node entity.
pub fn spawn_node(
    asset_server: &AssetServer,
    commands: &mut Commands,
    id: NodeId,
    icon: impl Into<String>,
    position: Option<Vec3>,
    extra: impl Bundle,
) -> Entity {
    // Spawn parent node with physics components
    let node_entity = commands.spawn((NodeBundle::new(id, position), extra)).id();

    // Spawn SVG as a child entity
    let svg = node_svg(asset_server, icon);
    commands.entity(node_entity).with_children(|parent| {
        parent.spawn(svg);
    });

    node_entity
}

/// System to scale SVGs to a uniform size once they're loaded
pub fn scale_node_svgs(
    mut commands: Commands,
    svg_assets: Res<Assets<Svg>>,
    mut nodes_needing_scale: Query<
        (Entity, &Svg2d, &mut Transform),
        (With<NeedsScaling>, With<NodeSvg>),
    >,
) {
    for (entity, svg_handle, mut transform) in nodes_needing_scale.iter_mut() {
        // Check if the SVG asset is loaded
        if let Some(svg) = svg_assets.get(&svg_handle.0) {
            // Get the SVG's natural dimensions
            let svg_size = svg.size;

            // Calculate scale for both dimensions to fit within NODE_VISUAL_DIAMETER
            // while maintaining aspect ratio
            let max_dimension = svg_size.x.max(svg_size.y);

            if max_dimension > 0.0 {
                // Scale to fit the largest dimension within NODE_VISUAL_DIAMETER
                // This ensures the entire SVG (including non-square ones) stays within bounds
                let scale = NODE_VISUAL_DIAMETER / max_dimension;

                // Apply uniform scale to maintain aspect ratio
                transform.scale = Vec3::splat(scale);

                // Calculate the scaled size
                let scaled_size = svg_size * scale;

                // Since Origin::Center doesn't seem to work, manually offset the child transform
                // SVGs render from top-left, so to center it we need to shift it:
                // - Left by half the width (negative x)
                // - Up by half the height (positive y in Bevy's coordinate system)
                transform.translation.x = -scaled_size.x / 2.0;
                transform.translation.y = scaled_size.y / 2.0;

                // Remove the NeedsScaling marker since we're done
                commands.entity(entity).remove::<NeedsScaling>();
            }
        }
    }
}

/// Installs node SVG scaling.
pub struct NodePlugin;

impl Plugin for NodePlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(PostUpdate, scale_node_svgs);
    }
}
