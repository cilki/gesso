//! World-space visual effects drawn on nodes.
//!
//! Each effect is a mesh spawned as a child of the node it decorates, so it
//! follows the node for free while dragging and layout are running:
//!
//! - a single selected node gets an animated dashed ring
//! - two or more selected nodes get a flat shading disc each, which reads better
//!   as a batch than a ring per node
//! - a node marked [`Offline`] gets a dimming scrim
//! - a node marked [`NeedsCredentials`] gets a warning ring
//!
//! Selection *state* (the [`Selected`] marker, the click handling, the count
//! badge) lives in [`super::drag`]; this module only renders it.

use crate::node::{NeedsCredentials, NodeHitbox, Offline, Selected};
use crate::ui::theme::{Role, Theme};
use bevy::asset::RenderAssetUsages;
use bevy::ecs::system::SystemParam;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use std::collections::{HashMap, HashSet};
use std::hash::Hash;

/// How far the shading disc extends past the node's hitbox.
const RING_MARGIN: f32 = 5.0;

/// Inner radius of the dashed ring, past the node's hitbox.
const DASH_RING_INNER: f32 = 4.0;

/// Outer radius of the dashed ring, past the node's hitbox.
const DASH_RING_OUTER: f32 = 8.0;

/// Number of dashes making up the ring.
const DASH_COUNT: usize = 12;

/// How much of each dash's slice the dash itself fills; the rest is the gap.
const DASH_DUTY: f32 = 0.5;

/// Segments per dash. A dash only spans 15°, but subdividing keeps its inner and
/// outer edges from visibly flattening.
const SEGMENTS_PER_DASH: usize = 3;

/// How fast the dashed ring turns.
const SPIN_RADIANS_PER_SEC: f32 = 0.6;

/// Opacity of the selection ring and shading disc.
const SELECTION_ALPHA: f32 = 0.6;

/// Opacity of the offline scrim.
const OFFLINE_ALPHA: f32 = 0.55;

/// Opacity of the credential-warning ring.
const CREDENTIAL_ALPHA: f32 = 0.85;

/// Inner radius of the credential-warning ring, past the node's hitbox.
const CREDENTIAL_RING_INNER: f32 = 2.0;

/// Outer radius of the credential-warning ring, past the node's hitbox.
const CREDENTIAL_RING_OUTER: f32 = 6.0;

/// How a selected node is drawn.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum SelectionStyle {
    /// Single selection: an animated dashed ring.
    Ring,
    /// Multi-selection: a flat shading disc.
    Shade,
}

/// Marks a selected node's ring or shading disc.
#[derive(Component, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SelectionRing {
    pub style: SelectionStyle,
}

/// Marks the dimming scrim drawn over an offline node.
#[derive(Component, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OfflineScrim;

/// Marks the warning ring drawn around a node missing credentials.
#[derive(Component, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CredentialWarning;

/// What it takes to put an effect on a node, whichever effect it is.
#[derive(SystemParam)]
pub struct EffectPainter<'w, 's, E: Component + Eq + Hash + Copy> {
    commands: Commands<'w, 's>,
    theme: Res<'w, Theme>,
    meshes: ResMut<'w, Assets<Mesh>>,
    materials: ResMut<'w, Assets<ColorMaterial>>,
    shared: Local<'s, Shared<E>>,
}

/// The assets every effect of one kind is drawn with, made once and shared.
///
/// Every node drawing an effect uses the same material, and every node of the
/// same size the same mesh, so the renderer draws them all in one batch rather
/// than one draw (and one material and mesh to prepare and keep) per node.
pub struct Shared<E> {
    material: Option<Handle<ColorMaterial>>,
    /// By the effect and the bits of the hitbox radius it was made for.
    meshes: HashMap<(E, u32), Handle<Mesh>>,
}

impl<E> Default for Shared<E> {
    fn default() -> Self {
        Shared {
            material: None,
            meshes: HashMap::new(),
        }
    }
}

impl<E: Component + Eq + Hash + Copy> EffectPainter<'_, '_, E> {
    /// Draw `effect` on every node in `nodes` and on nothing else: effects whose
    /// node stopped asking for them (or asks for a different one now) are
    /// despawned, and the ones that are missing are spawned.
    ///
    /// An effect is a child of the node it decorates, which is also how it is
    /// matched back to that node. `mesh` is given the node's own hitbox radius,
    /// so a small node doesn't get the visual drawn for a full-size one, and `z`
    /// is relative to the node.
    fn sync<M: Component>(
        &mut self,
        nodes: &Query<(Entity, &NodeHitbox), With<M>>,
        drawn: &Query<(Entity, &E, &ChildOf)>,
        effect: E,
        color: Color,
        z: f32,
        mesh: impl Fn(f32) -> Mesh,
    ) {
        // `ColorMaterial` is outside the `ThemedBg` recolor machinery (which only
        // covers `bevy_ui`), so a theme swap has to repaint it by hand.
        let material = match &self.shared.material {
            Some(material) => {
                if self.theme.is_changed()
                    && let Some(mut painted) = self.materials.get_mut(material)
                {
                    painted.color = color;
                }
                material.clone()
            }
            None => {
                let material = self.materials.add(color);
                self.shared.material = Some(material.clone());
                material
            }
        };

        let mut decorated = HashSet::new();
        for (entity, existing, child_of) in drawn {
            let node = child_of.parent();
            if *existing != effect || !nodes.contains(node) {
                self.commands.entity(entity).despawn();
                continue;
            }
            decorated.insert(node);
        }

        for (node, hitbox) in nodes {
            if decorated.contains(&node) {
                continue;
            }
            let shape = self
                .shared
                .meshes
                .entry((effect, hitbox.radius.to_bits()))
                .or_insert_with(|| self.meshes.add(mesh(hitbox.radius)))
                .clone();
            self.commands.entity(node).with_child((
                effect,
                Mesh2d(shape),
                MeshMaterial2d(material.clone()),
                Transform::from_xyz(0.0, 0.0, z),
            ));
        }
    }
}

/// A ring of [`DASH_COUNT`] arc segments between `inner` and `outer`, centered on
/// the origin.
///
/// Dashes rather than a solid `Annulus` because a solid ring looks static however
/// fast it turns, and the motion is what separates this from the shading disc.
fn dashed_ring_mesh(inner: f32, outer: f32) -> Mesh {
    let slice = std::f32::consts::TAU / DASH_COUNT as f32;
    let dash_arc = slice * DASH_DUTY;

    let mut positions = Vec::with_capacity(DASH_COUNT * (SEGMENTS_PER_DASH + 1) * 2);
    let mut indices = Vec::with_capacity(DASH_COUNT * SEGMENTS_PER_DASH * 6);

    for dash in 0..DASH_COUNT {
        // Index of this dash's first vertex, before any are pushed for it.
        let base = positions.len() as u32;
        let start = dash as f32 * slice;

        for segment in 0..=SEGMENTS_PER_DASH {
            let angle = start + dash_arc * (segment as f32 / SEGMENTS_PER_DASH as f32);
            let (sin, cos) = angle.sin_cos();
            positions.push([cos * inner, sin * inner, 0.0]);
            positions.push([cos * outer, sin * outer, 0.0]);
        }

        // Two triangles per segment, stitching the inner/outer pair at one angle
        // step to the pair at the next.
        for segment in 0..SEGMENTS_PER_DASH as u32 {
            let quad = base + segment * 2;
            indices.extend_from_slice(&[quad, quad + 1, quad + 3]);
            indices.extend_from_slice(&[quad, quad + 3, quad + 2]);
        }
    }

    let vertex_count = positions.len();
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 0.0, 1.0]; vertex_count])
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0, 0.0]; vertex_count])
    .with_inserted_indices(Indices::U32(indices))
}

/// Spawn / despawn selection visuals to match the [`Selected`] markers.
pub fn update_selection_visuals(
    mut painter: EffectPainter<SelectionRing>,
    selected: Query<(Entity, &NodeHitbox), With<Selected>>,
    rings: Query<(Entity, &SelectionRing, &ChildOf)>,
) {
    // A batch of nodes reads better shaded than ringed, so the style depends on
    // how many are selected.
    let style = if selected.iter().count() > 1 {
        SelectionStyle::Shade
    } else {
        SelectionStyle::Ring
    };
    let color = painter
        .theme
        .color(Role::Accent)
        .with_alpha(SELECTION_ALPHA);

    // Behind the node.
    painter.sync(
        &selected,
        &rings,
        SelectionRing { style },
        color,
        -0.1,
        |radius| match style {
            SelectionStyle::Ring => {
                dashed_ring_mesh(radius + DASH_RING_INNER, radius + DASH_RING_OUTER)
            }
            SelectionStyle::Shade => Circle::new(radius + RING_MARGIN).into(),
        },
    );
}

/// Slowly rotate single-selection rings.
///
/// The shading disc is radially symmetric, so spinning it would do nothing.
pub fn spin_selection_rings(time: Res<Time>, mut rings: Query<(&SelectionRing, &mut Transform)>) {
    for (ring, mut transform) in rings.iter_mut() {
        if ring.style == SelectionStyle::Ring {
            transform.rotate_z(SPIN_RADIANS_PER_SEC * time.delta_secs());
        }
    }
}

/// Spawn / despawn the dimming scrim to match the [`Offline`] markers.
pub fn update_offline_visuals(
    mut painter: EffectPainter<OfflineScrim>,
    offline: Query<(Entity, &NodeHitbox), With<Offline>>,
    scrims: Query<(Entity, &OfflineScrim, &ChildOf)>,
) {
    // Fading toward the app background rather than toward black, which would read
    // as a highlight under a light theme.
    let color = painter
        .theme
        .color(Role::Background)
        .with_alpha(OFFLINE_ALPHA);

    // In front of the node.
    painter.sync(&offline, &scrims, OfflineScrim, color, 0.1, |radius| {
        Circle::new(radius).into()
    });
}

/// Spawn / despawn the credential-warning ring to match the
/// [`NeedsCredentials`] markers.
///
/// A solid [`Role::Warn`] annulus hugging the node's edge, drawn in front of it
/// (and of the offline scrim) so a node that still needs credentials reads
/// distinctly from the accent selection ring and the background offline scrim.
pub fn update_credential_visuals(
    mut painter: EffectPainter<CredentialWarning>,
    flagged: Query<(Entity, &NodeHitbox), With<NeedsCredentials>>,
    rings: Query<(Entity, &CredentialWarning, &ChildOf)>,
) {
    let color = painter.theme.color(Role::Warn).with_alpha(CREDENTIAL_ALPHA);

    // In front, above the offline scrim.
    painter.sync(&flagged, &rings, CredentialWarning, color, 0.2, |radius| {
        Annulus::new(
            radius + CREDENTIAL_RING_INNER,
            radius + CREDENTIAL_RING_OUTER,
        )
        .into()
    });
}

/// Installs the node effects.
pub struct NodeEffectsPlugin;

impl Plugin for NodeEffectsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (
                update_selection_visuals,
                spin_selection_rings,
                update_offline_visuals,
                update_credential_visuals,
            ),
        );
    }
}

#[cfg(test)]
mod test_node_effects {
    use super::*;

    #[test]
    fn dashed_ring_mesh_is_well_formed() {
        let mesh = dashed_ring_mesh(10.0, 14.0);

        let expected_vertices = DASH_COUNT * (SEGMENTS_PER_DASH + 1) * 2;
        assert_eq!(mesh.count_vertices(), expected_vertices);

        let Some(Indices::U32(indices)) = mesh.indices() else {
            panic!("expected u32 indices");
        };
        assert_eq!(indices.len(), DASH_COUNT * SEGMENTS_PER_DASH * 6);

        // Every index must address a vertex that exists; an off-by-one in the
        // per-dash base would otherwise only show up as corrupt geometry.
        assert!(indices.iter().all(|i| (*i as usize) < expected_vertices));
    }

    /// The effect systems on their own, with nothing to draw them.
    fn app() -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Mesh>()
            .init_asset::<ColorMaterial>()
            .init_resource::<Theme>()
            .add_plugins(NodeEffectsPlugin);
        app
    }

    fn spawn_node(app: &mut App) -> Entity {
        app.world_mut()
            .spawn((NodeHitbox { radius: 50.0 }, Transform::default()))
            .id()
    }

    /// The nodes carrying an effect of this kind, one entry per effect.
    fn drawn_on<E: Component>(app: &mut App) -> Vec<Entity> {
        let world = app.world_mut();
        let mut nodes: Vec<Entity> = world
            .query_filtered::<&ChildOf, With<E>>()
            .iter(world)
            .map(ChildOf::parent)
            .collect();
        nodes.sort();
        nodes
    }

    fn selection_styles(app: &mut App) -> Vec<SelectionStyle> {
        let world = app.world_mut();
        world
            .query::<&SelectionRing>()
            .iter(world)
            .map(|ring| ring.style)
            .collect()
    }

    #[test]
    fn one_selected_node_is_ringed_and_a_batch_is_shaded() {
        let mut app = app();
        let first = spawn_node(&mut app);
        let second = spawn_node(&mut app);
        app.update();
        assert!(drawn_on::<SelectionRing>(&mut app).is_empty());

        app.world_mut().entity_mut(first).insert(Selected);
        // More than one frame: an effect that is there is not drawn again.
        for _ in 0..3 {
            app.update();
        }
        assert_eq!(drawn_on::<SelectionRing>(&mut app), [first]);
        assert_eq!(selection_styles(&mut app), [SelectionStyle::Ring]);

        // The ring on the first node is swapped for a disc, not kept beside it.
        app.world_mut().entity_mut(second).insert(Selected);
        for _ in 0..3 {
            app.update();
        }
        let mut both = [first, second];
        both.sort();
        assert_eq!(drawn_on::<SelectionRing>(&mut app), both);
        assert_eq!(selection_styles(&mut app), [SelectionStyle::Shade; 2]);

        app.world_mut().entity_mut(first).remove::<Selected>();
        for _ in 0..3 {
            app.update();
        }
        assert_eq!(drawn_on::<SelectionRing>(&mut app), [second]);
        assert_eq!(selection_styles(&mut app), [SelectionStyle::Ring]);
    }

    #[test]
    fn the_scrim_and_the_warning_follow_their_markers() {
        let mut app = app();
        let node = spawn_node(&mut app);
        let other = spawn_node(&mut app);
        app.world_mut()
            .entity_mut(node)
            .insert((Offline, NeedsCredentials));
        for _ in 0..3 {
            app.update();
        }
        assert_eq!(drawn_on::<OfflineScrim>(&mut app), [node]);
        assert_eq!(drawn_on::<CredentialWarning>(&mut app), [node]);

        // Each effect answers to its own marker and to nothing else.
        app.world_mut().entity_mut(node).remove::<Offline>();
        app.world_mut().entity_mut(other).insert(Offline);
        for _ in 0..3 {
            app.update();
        }
        assert_eq!(drawn_on::<OfflineScrim>(&mut app), [other]);
        assert_eq!(drawn_on::<CredentialWarning>(&mut app), [node]);

        app.world_mut()
            .entity_mut(node)
            .remove::<NeedsCredentials>();
        app.update();
        assert!(drawn_on::<CredentialWarning>(&mut app).is_empty());
    }

    #[test]
    fn nodes_of_one_size_share_their_effect_assets() {
        let mut app = app();
        let nodes = [spawn_node(&mut app), spawn_node(&mut app)];
        let small = app
            .world_mut()
            .spawn((NodeHitbox { radius: 20.0 }, Transform::default()))
            .id();
        for node in nodes.into_iter().chain([small]) {
            app.world_mut().entity_mut(node).insert(Offline);
        }
        app.update();

        let world = app.world_mut();
        let drawn: Vec<(Entity, AssetId<Mesh>, AssetId<ColorMaterial>)> = world
            .query_filtered::<(&ChildOf, &Mesh2d, &MeshMaterial2d<ColorMaterial>), With<OfflineScrim>>()
            .iter(world)
            .map(|(child_of, mesh, material)| (child_of.parent(), mesh.id(), material.id()))
            .collect();
        let mesh_of = |node: Entity| drawn.iter().find(|d| d.0 == node).unwrap().1;
        assert_eq!(drawn.len(), 3);
        assert!(drawn.iter().all(|d| d.2 == drawn[0].2), "one material");
        assert_eq!(mesh_of(nodes[0]), mesh_of(nodes[1]));
        assert_ne!(mesh_of(nodes[0]), mesh_of(small));
        assert_eq!(world.resource::<Assets<Mesh>>().len(), 2);
    }

    #[test]
    fn a_theme_change_repaints_what_is_already_drawn() {
        let mut app = app();
        let node = spawn_node(&mut app);
        app.world_mut().entity_mut(node).insert(Offline);
        app.update();

        let background = Color::srgb(0.9, 0.9, 0.8);
        app.world_mut().resource_mut::<Theme>().palette.background = background;
        app.update();

        let world = app.world_mut();
        let material = world
            .query_filtered::<&MeshMaterial2d<ColorMaterial>, With<OfflineScrim>>()
            .single(world)
            .expect("the scrim is still the only one")
            .0
            .clone();
        let painted = world
            .resource::<Assets<ColorMaterial>>()
            .get(&material)
            .expect("the scrim has a material")
            .color;
        assert_eq!(painted, background.with_alpha(OFFLINE_ALPHA));
    }
}
