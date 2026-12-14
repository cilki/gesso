//! Terrains: soft, colored regions drawn behind groups of nodes.
//!
//! A terrain is an organic ("blob") shaded area of the world view enclosing every
//! node that shares a group. Groups nest: each node maps to an ordered path of
//! group keys (e.g. `["servers", "linux"]`); every prefix of that path is a
//! terrain, and a node belongs to its leaf terrain and all ancestors. A terrain's
//! shape encloses the positions of all of its descendant nodes plus padding, so a
//! parent always contains its children.
//!
//! Membership is carried by [`TerrainMember`], so anything positioned in the
//! world can join a terrain; whoever spawns a node decides where it belongs.
//!
//! Bounds are stored as a centroid plus `RIM` angular radii and are lerped toward
//! their enclosing target every frame, so dragging a node to the edge makes the
//! region grow smoothly to keep the node inside.

use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

/// Number of rim vertices used to approximate each terrain blob.
pub const RIM: usize = 48;

/// Extra space (world units) between the outermost node and the leaf terrain's
/// edge. Roughly a node radius plus margin.
pub const BASE_PADDING: f32 = 90.0;

/// Additional padding granted to each nesting level above the leaf, so an outer
/// terrain sits visibly outside the terrains it contains.
pub const LEVEL_PADDING: f32 = 55.0;

/// Minimum radius so a terrain with a single node is still a pleasant circle.
const MIN_RADIUS: f32 = 100.0;

/// How many rim buckets on each side of a node's bearing it pushes outward.
/// Wider spread yields a rounder envelope.
const MEMBER_SPREAD: i32 = 6;

/// Number of [1,2,1]-kernel smoothing passes applied to the target rim.
const SMOOTH_PASSES: usize = 12;

/// Fraction of the top radius at which the label sits by default, keeping it
/// inside the blob near the upper edge. See [`TerrainLabelPlacement`].
const LABEL_TOP_FRACTION: f32 = 0.72;

/// How quickly current bounds approach their target (per second). Higher is
/// snappier; this drives the "smoothly adjust" behavior.
const LERP_RATE: f32 = 9.0;

/// Base Z for terrain fills. Well behind nodes (Z=0) and selection rings (Z≈-0.1).
const FILL_Z: f32 = -50.0;

/// Z for terrain labels: behind nodes, but in front of every fill.
const LABEL_Z: f32 = -1.0;

/// How many levels deep the terrain hierarchy goes. Outer terrains are padded
/// by how far above the deepest level they sit, so they stay visibly outside the
/// terrains they contain. A change is eased into, like any other change of a
/// terrain's bounds.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerrainLevels(pub usize);

impl Default for TerrainLevels {
    fn default() -> Self {
        Self(1)
    }
}

/// Where a terrain's name is drawn, measured up from the middle of the terrain:
/// `top_fraction` of the way to its top edge, plus `lift` world units.
///
/// By default the name sits inside the terrain, near the top. That keeps it out
/// of the way of whatever is outside, but a node in the top of the terrain
/// covers it; an application that would rather keep the space above its
/// terrains clear can put the name there instead.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct TerrainLabelPlacement {
    pub top_fraction: f32,
    pub lift: f32,
}

impl TerrainLabelPlacement {
    /// Just above the terrain's top edge.
    pub const ABOVE: Self = Self {
        top_fraction: 1.0,
        lift: 16.0,
    };
}

impl Default for TerrainLabelPlacement {
    fn default() -> Self {
        Self {
            top_fraction: LABEL_TOP_FRACTION,
            lift: 0.0,
        }
    }
}

/// Places an entity in the terrain hierarchy as an ordered list of
/// `(key, display)` segments: the key defines terrain identity and the display
/// names the terrain.
///
/// An empty `segments` means "in no terrain"; the component is still inserted so
/// query filters can rely on every terrain-eligible entity having it.
#[derive(Component, Clone, Default)]
pub struct TerrainMember {
    pub segments: Vec<(String, String)>,
}

impl TerrainMember {
    /// Just the keys, which is what region paths are matched against.
    pub fn keys(&self) -> Vec<String> {
        self.segments.iter().map(|(key, _)| key.clone()).collect()
    }
}

/// A rendered terrain region. Owns its smoothed bounds; the mesh/material live on
/// the same entity via [`Mesh2d`]/[`MeshMaterial2d`].
#[derive(Component)]
pub struct TerrainRegion {
    /// Group-key path identifying this terrain (its ancestors are prefixes).
    pub path: Vec<String>,
    /// Nesting depth (1 = top level). Deeper terrains get less padding and a
    /// higher Z so they paint over their parents.
    pub depth: usize,
    /// Smoothed center of the blob in world space.
    pub centroid: Vec2,
    /// Smoothed rim radii, one per angular bucket.
    pub radii: [f32; RIM],
}

impl TerrainRegion {
    /// This region's parent path; empty for a top-level region.
    pub fn parent_path(&self) -> &[String] {
        self.path.split_last().map_or(&[], |(_, rest)| rest)
    }

    /// Whether two regions are siblings: same depth, same parent. Top-level
    /// regions are all siblings of each other.
    ///
    /// Nested regions are excluded for free — a prefix path is necessarily
    /// shorter — so callers that only act on siblings never need a separate
    /// nesting check.
    pub fn is_sibling_of(&self, other: &TerrainRegion) -> bool {
        self.path.len() == other.path.len() && self.parent_path() == other.parent_path()
    }

    /// Whether `member` is in this region or in one inside it.
    pub fn holds(&self, member: &TerrainMember) -> bool {
        member.segments.len() >= self.path.len()
            && member
                .segments
                .iter()
                .zip(&self.path)
                .all(|((key, _), wanted)| key == wanted)
    }

    /// Rim radius along the bearing from this region's centroid toward `point`,
    /// interpolated between the two adjacent buckets.
    ///
    /// Interpolating rather than flooring matters for overlap tests: a hard
    /// bucket boundary makes the measured radius jump by whole steps as two
    /// regions drift past each other, which reads as jitter.
    pub fn radius_toward(&self, point: Vec2) -> f32 {
        let scaled = rim_position(point - self.centroid);
        let low = scaled.floor();
        let frac = scaled - low;
        let i = low as usize % RIM;
        self.radii[i] * (1.0 - frac) + self.radii[(i + 1) % RIM] * frac
    }
}

/// A world-space name label for a terrain, matched to its region by `path`.
#[derive(Component)]
pub struct TerrainLabel {
    pub path: Vec<String>,
}

/// Where around the rim a direction vector points, in buckets: the whole part
/// is the bucket it falls in, the rest how far it is toward the next. `0` for
/// a degenerate direction.
fn rim_position(direction: Vec2) -> f32 {
    if direction.length_squared() < 1e-6 {
        return 0.0;
    }
    let angle = direction.y.atan2(direction.x);
    angle.rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU * RIM as f32
}

/// Deterministic fill/label colors for a terrain, keyed on its path so a given
/// group always gets the same hue.
fn colors_for(path: &[String], depth: usize) -> (Color, Color) {
    let mut hasher = DefaultHasher::new();
    path.join("\u{1f}").hash(&mut hasher);
    let hue = (hasher.finish() % 360) as f32;
    // Nested fills are slightly more opaque so overlap reads as depth.
    let fill_alpha = 0.12 + (depth as f32 - 1.0) * 0.05;
    let fill = Color::hsla(hue, 0.55, 0.5, fill_alpha.min(0.35));
    let label = Color::hsla(hue, 0.7, 0.72, 0.95);
    (fill, label)
}

/// Build the blob mesh for the given rim radii, with the right topology/usage.
/// [`update_terrain_bounds`] rewrites the geometry whenever the rim moves.
fn blob_mesh(radii: &[f32; RIM]) -> Mesh {
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD | RenderAssetUsages::MAIN_WORLD,
    );
    write_blob_mesh(&mut mesh, radii);
    mesh
}

/// Rewrite `mesh` as a centroid-fan blob from the given rim radii (local space,
/// centered on the entity's transform).
fn write_blob_mesh(mesh: &mut Mesh, radii: &[f32; RIM]) {
    let mut positions: Vec<[f32; 3]> = Vec::with_capacity(RIM + 1);
    positions.push([0.0, 0.0, 0.0]);
    for (i, &r) in radii.iter().enumerate() {
        let theta = i as f32 / RIM as f32 * std::f32::consts::TAU;
        positions.push([r * theta.cos(), r * theta.sin(), 0.0]);
    }

    let mut indices: Vec<u32> = Vec::with_capacity(RIM * 3);
    for i in 0..RIM {
        let a = (i + 1) as u32;
        let b = ((i + 1) % RIM + 1) as u32;
        indices.extend_from_slice(&[0, a, b]);
    }

    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_indices(Indices::U32(indices));
}

/// Spawn/despawn terrain regions (and their labels) to match the current
/// members. Only runs when the membership changes.
pub fn rebuild_terrains(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<ColorMaterial>>,
    members: Query<(&TerrainMember, &Transform)>,
    regions: Query<(Entity, &TerrainRegion)>,
    labels: Query<(Entity, &TerrainLabel)>,
    mut last_signature: Local<Option<u64>>,
) {
    // A hash of the membership. Hashing the paths rather than the members
    // means a node whose group changed also triggers a rebuild. The paths'
    // hashes are summed, so the order the query yields them in doesn't
    // matter, and nothing is copied or sorted in the frames (nearly all of
    // them) where nothing changed.
    let signature = members.iter().fold(0u64, |signature, (member, _)| {
        let mut hasher = DefaultHasher::new();
        for (key, _) in &member.segments {
            key.hash(&mut hasher);
        }
        member.segments.len().hash(&mut hasher);
        signature.wrapping_add(hasher.finish())
    });
    if *last_signature == Some(signature) {
        return;
    }
    *last_signature = Some(signature);

    // Wanted terrains: every path prefix, with its display name and where its
    // members are (their sum, and how many), so a newly spawned region starts
    // among them rather than visibly growing out of the world origin.
    // Visibility deliberately plays no part here — a hidden member's region is
    // hidden by `update_terrain_bounds` instead, so hiding and showing members
    // doesn't despawn and respawn every region.
    let mut wanted: HashMap<Vec<String>, (String, Vec2, f32)> = HashMap::new();
    for (member, transform) in members.iter() {
        let mut prefix = Vec::new();
        for (key, display) in &member.segments {
            prefix.push(key.clone());
            let (_, sum, count) = wanted
                .entry(prefix.clone())
                .or_insert_with(|| (display.clone(), Vec2::ZERO, 0.0));
            *sum += transform.translation.truncate();
            *count += 1.0;
        }
    }

    // Despawn regions/labels that are no longer wanted, which leaves the
    // newly wanted ones in the map.
    for (entity, label) in labels.iter() {
        if !wanted.contains_key(&label.path) {
            commands.entity(entity).despawn();
        }
    }
    for (entity, region) in regions.iter() {
        if wanted.remove(&region.path).is_none() {
            commands.entity(entity).despawn();
        }
    }

    for (path, (name, sum, count)) in wanted {
        let depth = path.len();
        let (fill, label_color) = colors_for(&path, depth);
        // Drawn as it starts out, so the mesh always matches the region's
        // radii and `update_terrain_bounds` only has to write what changes.
        let radii = [MIN_RADIUS; RIM];
        let mesh = meshes.add(blob_mesh(&radii));
        let z = FILL_Z + depth as f32;
        let centroid = sum / count;
        commands.spawn((
            TerrainRegion {
                path: path.clone(),
                depth,
                centroid,
                radii,
            },
            Mesh2d(mesh),
            MeshMaterial2d(materials.add(ColorMaterial::from(fill))),
            Transform::from_xyz(centroid.x, centroid.y, z),
        ));
        commands.spawn((
            TerrainLabel { path },
            Text2d::new(name),
            TextFont::from_font_size(18.0),
            TextColor(label_color),
            Transform::from_xyz(centroid.x, centroid.y, LABEL_Z),
        ));
    }
}

/// The shape a terrain settles to around `members`, which must not be empty:
/// its centroid and its rim radii, `padding` beyond the outermost member.
///
/// A pure function of where the members are, so a layout can ask how much room
/// a terrain will take before anything is drawn.
pub fn enclosing_rim(members: &[Vec2], padding: f32) -> (Vec2, [f32; RIM]) {
    let centroid = members.iter().copied().sum::<Vec2>() / members.len() as f32;

    // Target rim radii: for each member, require the buckets around its
    // bearing to reach it (plus padding). Spreading the influence over a wide
    // arc of neighbors keeps the rim rounded rather than spiking toward each
    // node.
    let mut target = [MIN_RADIUS; RIM];
    for pos in members {
        let delta = *pos - centroid;
        let dist = delta.length() + padding;
        let bucket = rim_position(delta) as usize % RIM;
        for offset in -MEMBER_SPREAD..=MEMBER_SPREAD {
            let i = (bucket as i32 + offset).rem_euclid(RIM as i32) as usize;
            if dist > target[i] {
                target[i] = dist;
            }
        }
    }

    // Round the target with several passes of a [1,2,1] smoothing kernel. The
    // generous padding keeps every node enclosed despite the peak flattening.
    let mut smoothed = target;
    for _ in 0..SMOOTH_PASSES {
        let previous = smoothed;
        for i in 0..RIM {
            let prev = previous[(i + RIM - 1) % RIM];
            let next = previous[(i + 1) % RIM];
            smoothed[i] = (prev + 2.0 * previous[i] + next) / 4.0;
        }
    }

    (centroid, smoothed)
}

/// The box around a rim: as far as it reaches from `centroid` each way.
pub fn rim_bounds(centroid: Vec2, radii: &[f32; RIM]) -> Rect {
    let mut bounds = Rect::from_corners(centroid, centroid);
    for (i, radius) in radii.iter().enumerate() {
        let angle = i as f32 / RIM as f32 * std::f32::consts::TAU;
        bounds = bounds.union_point(centroid + Vec2::from_angle(angle) * *radius);
    }
    bounds
}

/// Recompute each terrain's enclosing target from its descendant node positions,
/// lerp the smoothed bounds toward it, rewrite the blob mesh, and reposition the
/// label. This is what keeps every node inside its terrain and makes the bounds
/// grow smoothly when a node is dragged out.
#[allow(clippy::too_many_arguments)]
pub fn update_terrain_bounds(
    time: Res<Time>,
    levels: Res<TerrainLevels>,
    placement: Res<TerrainLabelPlacement>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut regions: Query<(&mut TerrainRegion, &Mesh2d, &mut Transform, &mut Visibility)>,
    // `Without<TerrainRegion>` here and `Without<TerrainMember>` on the labels
    // are what keep these three `Transform` accesses disjoint; dropping either
    // is a runtime B0001 panic, not a compile error.
    members: Query<
        (Ref<TerrainMember>, Ref<Transform>, Option<Ref<Visibility>>),
        Without<TerrainRegion>,
    >,
    mut labels: Query<
        (Ref<TerrainLabel>, &mut Transform, &mut Visibility),
        (Without<TerrainRegion>, Without<TerrainMember>),
    >,
    mut removed_members: RemovedComponents<TerrainMember>,
    mut removed_visibilities: RemovedComponents<Visibility>,
    // Whether the last run left every region where it already was. Nothing
    // eases any further from there until something it is worked out from
    // changes, so until then there is nothing to do.
    mut settled: Local<bool>,
) {
    // Read in full whatever else is true, so an old removal isn't seen again.
    let removed = removed_members.read().count() + removed_visibilities.read().count() > 0;
    let changed = removed
        || levels.is_changed()
        || placement.is_changed()
        || members.iter().any(|(member, transform, visibility)| {
            member.is_changed()
                || transform.is_changed()
                || visibility.is_some_and(|visibility| visibility.is_changed())
        })
        || regions
            .iter_mut()
            .any(|(region, _, transform, visibility)| {
                region.is_changed() || transform.is_changed() || visibility.is_changed()
            })
        || labels.iter().any(|(label, _, _)| label.is_changed());
    if *settled && !changed {
        return;
    }
    let t = (LERP_RATE * time.delta_secs()).clamp(0.0, 1.0);
    // A frame that took no time eases nothing, which isn't being settled.
    *settled = t > 0.0;

    // Visible members, and under the hash of each prefix of their path the
    // ones it is a prefix of, in query order. Hidden members are left out so a
    // region whose members are all filtered away stops tracking them. Looking
    // a region up by the hash of its path touches only its own members rather
    // than every member for every region.
    let visible: Vec<(Vec2, &TerrainMember)> = members
        .iter()
        .filter(|(_, _, visibility)| visibility.as_deref() != Some(&Visibility::Hidden))
        .map(|(member, transform, _)| (transform.translation.truncate(), member.into_inner()))
        .collect();
    let mut by_prefix: HashMap<u64, Vec<usize>> = HashMap::new();
    for (index, (_, member)) in visible.iter().enumerate() {
        // The empty prefix too: a region with no path holds every member.
        let mut hasher = DefaultHasher::new();
        by_prefix.entry(hasher.finish()).or_default().push(index);
        for (key, _) in &member.segments {
            key.hash(&mut hasher);
            by_prefix.entry(hasher.finish()).or_default().push(index);
        }
    }
    let mut positions: Vec<Vec2> = Vec::new();

    // Where each terrain's label should sit (top of its blob), filled while we
    // update regions and consumed afterwards.
    let mut label_anchors: HashMap<Vec<String>, Vec2> = HashMap::new();
    // Regions with no visible members are hidden rather than despawned, so
    // their bounds are still correct when their members come back.
    let mut hidden_paths: HashSet<Vec<String>> = HashSet::new();

    for (mut region, mesh_handle, mut transform, mut visibility) in regions.iter_mut() {
        // Descendant member positions: those whose path starts with this terrain.
        // The hash only narrows them down; the keys are still compared.
        let mut hasher = DefaultHasher::new();
        for key in &region.path {
            key.hash(&mut hasher);
        }
        positions.clear();
        if let Some(indices) = by_prefix.get(&hasher.finish()) {
            positions.extend(
                indices
                    .iter()
                    .map(|&index| visible[index])
                    .filter_map(|(position, member)| region.holds(member).then_some(position)),
            );
        }

        if positions.is_empty() {
            if *visibility != Visibility::Hidden {
                *visibility = Visibility::Hidden;
                *settled = false;
            }
            hidden_paths.insert(region.path.clone());
            continue;
        }
        if *visibility != Visibility::Inherited {
            *visibility = Visibility::Inherited;
            *settled = false;
        }

        let padding = BASE_PADDING + (levels.0.saturating_sub(region.depth)) as f32 * LEVEL_PADDING;
        let (target_centroid, smoothed) = enclosing_rim(&positions, padding);

        // Ease current bounds toward the (rounded) target.
        let centroid = region.centroid.lerp(target_centroid, t);
        if centroid != region.centroid {
            region.centroid = centroid;
            *settled = false;
        }
        let mut radii = region.radii;
        for i in 0..RIM {
            radii[i] += (smoothed[i] - radii[i]) * t;
        }

        transform.translation.x = region.centroid.x;
        transform.translation.y = region.centroid.y;

        // The easing stops at the target a second or two after the members
        // do, and from then on the mesh is already right. Writing it anyway
        // would mark it changed, and a changed mesh is uploaded again.
        if radii != region.radii {
            region.radii = radii;
            *settled = false;
            if let Some(mut mesh) = meshes.get_mut(&mesh_handle.0) {
                write_blob_mesh(&mut mesh, &region.radii);
            }
        }

        // Place the label against the blob's top edge (inside it, by
        // default). `RIM / 4` is the bucket pointing straight up (+Y), so its
        // radius is the local top.
        let top_radius = region.radii[RIM / 4];
        label_anchors.insert(
            region.path.clone(),
            region.centroid + Vec2::new(0.0, top_radius * placement.top_fraction + placement.lift),
        );
    }

    for (label, mut transform, mut visibility) in labels.iter_mut() {
        if let Some(anchor) = label_anchors.get(&label.path) {
            transform.translation.x = anchor.x;
            transform.translation.y = anchor.y;
        }
        let hidden = hidden_paths.contains(&label.path);
        let wanted = if hidden {
            Visibility::Hidden
        } else {
            Visibility::Inherited
        };
        if *visibility != wanted {
            *visibility = wanted;
        }
    }
}

/// Installs terrain rendering and the layout that keeps terrains apart.
pub struct TerrainPlugin;

impl Plugin for TerrainPlugin {
    fn build(&self, app: &mut App) {
        use crate::terrain_layout::{
            TerrainLayoutConfig, apply_terrain_cohesion, relax_terrain_overlap,
        };

        app.init_resource::<TerrainLevels>()
            .init_resource::<TerrainLayoutConfig>()
            .init_resource::<TerrainLabelPlacement>()
            // Terrain layout writes node transforms directly (like dragging), so
            // it runs after the drag systems have placed the held node and
            // before rapier picks up transform changes in PostUpdate.
            .add_systems(
                Update,
                (relax_terrain_overlap, apply_terrain_cohesion)
                    .chain()
                    .after(crate::drag::update_node_drag),
            )
            // Terrain bounds follow the frame's final node positions
            .add_systems(
                PostUpdate,
                (
                    rebuild_terrains,
                    update_terrain_bounds.after(rebuild_terrains),
                ),
            );
    }
}

#[cfg(test)]
mod test {
    use super::*;

    fn region(path: &[&str], radii: [f32; RIM]) -> TerrainRegion {
        TerrainRegion {
            path: path.iter().map(|key| key.to_string()).collect(),
            depth: path.len(),
            centroid: Vec2::ZERO,
            radii,
        }
    }

    /// How many times a terrain's mesh has been rewritten.
    #[derive(Resource, Default)]
    struct Rewrites(usize);

    fn count_rewrites(mut events: MessageReader<AssetEvent<Mesh>>, mut rewrites: ResMut<Rewrites>) {
        rewrites.0 += events
            .read()
            .filter(|event| matches!(event, AssetEvent::Modified { .. }))
            .count();
    }

    /// The terrain systems on their own, at sixty frames a second.
    fn app() -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Mesh>()
            .init_asset::<ColorMaterial>()
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_secs_f32(1.0 / 60.0),
            ))
            .init_resource::<TerrainLevels>()
            .init_resource::<TerrainLabelPlacement>()
            .init_resource::<Rewrites>()
            // The sprite plugin's doing in the program, and what makes a region
            // something `update_terrain_bounds` can see.
            .register_required_components::<Mesh2d, Visibility>()
            .add_systems(
                PostUpdate,
                (rebuild_terrains, update_terrain_bounds).chain(),
            )
            .add_systems(Last, count_rewrites);
        app
    }

    fn spawn_member(app: &mut App, key: &str, x: f32, y: f32) -> Entity {
        app.world_mut()
            .spawn((
                TerrainMember {
                    segments: vec![(key.to_string(), key.to_string())],
                },
                Transform::from_xyz(x, y, 0.0),
            ))
            .id()
    }

    /// How many vertices the mesh of the only terrain has.
    fn drawn_vertices(app: &mut App) -> usize {
        let world = app.world_mut();
        let handle = world
            .query_filtered::<&Mesh2d, With<TerrainRegion>>()
            .single(world)
            .expect("there is one terrain")
            .0
            .clone();
        world
            .resource::<Assets<Mesh>>()
            .get(&handle)
            .expect("the terrain has a mesh")
            .count_vertices()
    }

    #[test]
    fn a_terrain_is_drawn_even_if_it_never_has_to_grow() {
        // One member, so the terrain wants to be the smallest circle there is,
        // which is what it starts out as: its rim never moves.
        let mut app = app();
        spawn_member(&mut app, "a", 0.0, 0.0);
        for _ in 0..3 {
            app.update();
        }
        assert_eq!(drawn_vertices(&mut app), RIM + 1);
        assert_eq!(app.world().resource::<Rewrites>().0, 0);
    }

    #[test]
    fn a_terrain_at_rest_stops_rewriting_its_mesh() {
        let mut app = app();
        let member = spawn_member(&mut app, "a", 0.0, 0.0);
        spawn_member(&mut app, "a", 600.0, 0.0);

        // Ten seconds, which is far longer than the rim takes to ease out to
        // its members.
        for _ in 0..600 {
            app.update();
        }
        let growing = app.world().resource::<Rewrites>().0;
        assert!(growing > 0, "the terrain never grew to take in its members");
        let region = app
            .world_mut()
            .query::<&TerrainRegion>()
            .single(app.world())
            .unwrap();
        assert!(
            region.radius_toward(Vec2::new(600.0, 0.0)) > 300.0,
            "{:?}",
            region.radii
        );

        // A changed mesh is uploaded again, so one that is right is left be.
        for _ in 0..60 {
            app.update();
        }
        assert_eq!(app.world().resource::<Rewrites>().0, growing);

        // Until a member moves.
        app.world_mut()
            .entity_mut(member)
            .get_mut::<Transform>()
            .unwrap()
            .translation
            .y = -400.0;
        for _ in 0..3 {
            app.update();
        }
        assert!(app.world().resource::<Rewrites>().0 > growing);
    }

    /// How far the only terrain reaches toward `point`.
    fn reach(app: &mut App, point: Vec2) -> f32 {
        let world = app.world_mut();
        world
            .query::<&TerrainRegion>()
            .single(world)
            .unwrap()
            .radius_toward(point)
    }

    #[test]
    fn a_terrain_at_rest_still_lets_go_of_a_member_that_is_hidden_or_gone() {
        let far = Vec2::new(800.0, 0.0);
        for despawn in [false, true] {
            let mut app = app();
            spawn_member(&mut app, "a", 0.0, 0.0);
            spawn_member(&mut app, "a", 0.0, 100.0);
            let member = spawn_member(&mut app, "a", far.x, far.y);
            for _ in 0..600 {
                app.update();
            }
            let at_rest = reach(&mut app, far);
            assert!(at_rest > 400.0, "{at_rest}");

            // Neither moves anything, so all that says the terrain has to
            // change is the member leaving.
            if despawn {
                app.world_mut().entity_mut(member).despawn();
            } else {
                app.world_mut()
                    .entity_mut(member)
                    .insert(Visibility::Hidden);
            }
            for _ in 0..600 {
                app.update();
            }
            let shrunk = reach(&mut app, far);
            assert!(
                shrunk < at_rest / 2.0,
                "despawn={despawn}: {shrunk} of {at_rest}"
            );

            // And a hidden member coming back is taken in again.
            if !despawn {
                *app.world_mut().get_mut::<Visibility>(member).unwrap() = Visibility::Inherited;
                for _ in 0..600 {
                    app.update();
                }
                assert!(reach(&mut app, far) > 400.0);
            }
        }
    }

    /// Every terrain there is: its entity, its path and where it is.
    fn regions(app: &mut App) -> Vec<(Entity, String, Vec2)> {
        let world = app.world_mut();
        let mut regions: Vec<_> = world
            .query::<(Entity, &TerrainRegion)>()
            .iter(world)
            .map(|(entity, region)| (entity, region.path.join("/"), region.centroid))
            .collect();
        regions.sort_by(|a, b| a.1.cmp(&b.1));
        regions
    }

    fn labels(app: &mut App) -> Vec<String> {
        let world = app.world_mut();
        let mut labels: Vec<_> = world
            .query::<&TerrainLabel>()
            .iter(world)
            .map(|label| label.path.join("/"))
            .collect();
        labels.sort();
        labels
    }

    #[test]
    fn terrains_come_and_go_with_their_members() {
        let mut app = app();
        spawn_member(&mut app, "a", 100.0, 40.0);
        let inner = spawn_member(&mut app, "a", 500.0, 40.0);
        app.world_mut()
            .get_mut::<TerrainMember>(inner)
            .unwrap()
            .segments
            .push(("b".to_string(), "b".to_string()));
        app.update();

        // One for every prefix of a member's path, each starting out in the
        // middle of its own members rather than at the origin.
        let before = regions(&mut app);
        let places: Vec<(&str, Vec2)> = before
            .iter()
            .map(|(_, path, centroid)| (path.as_str(), *centroid))
            .collect();
        assert_eq!(
            places,
            [
                ("a", Vec2::new(300.0, 40.0)),
                ("a/b", Vec2::new(500.0, 40.0))
            ]
        );
        assert_eq!(labels(&mut app), ["a", "a/b"]);

        // The terrain nothing is in any more goes, with its label. The one
        // that is still wanted is the entity it was, and stays that entity
        // when it is only the levels that change.
        app.world_mut().entity_mut(inner).despawn();
        for levels in [1, 3] {
            app.world_mut().resource_mut::<TerrainLevels>().0 = levels;
            app.update();
            let after: Vec<Entity> = regions(&mut app).iter().map(|region| region.0).collect();
            assert_eq!(after, [before[0].0], "{levels}");
            assert_eq!(labels(&mut app), ["a"], "{levels}");
        }
    }

    #[test]
    fn top_level_regions_are_siblings() {
        let a = region(&["a"], [100.0; RIM]);
        let b = region(&["b"], [100.0; RIM]);
        assert!(a.is_sibling_of(&b));
        assert!(a.parent_path().is_empty());
    }

    #[test]
    fn nested_regions_are_not_siblings() {
        let parent = region(&["a"], [100.0; RIM]);
        let child = region(&["a", "b"], [100.0; RIM]);
        assert!(!parent.is_sibling_of(&child));
        assert!(!child.is_sibling_of(&parent));
        // ...but cousins under different parents are also not siblings; only
        // same-parent, same-depth pairs are.
        let cousin = region(&["c", "d"], [100.0; RIM]);
        assert!(!child.is_sibling_of(&cousin));
    }

    #[test]
    fn a_region_holds_its_members_and_theirs() {
        let member = |keys: &[&str]| TerrainMember {
            segments: keys
                .iter()
                .map(|key| (key.to_string(), String::new()))
                .collect(),
        };
        let parent = region(&["a"], [100.0; RIM]);
        assert!(parent.holds(&member(&["a"])));
        assert!(parent.holds(&member(&["a", "b"])));
        assert!(!parent.holds(&member(&["b"])));
        assert!(!parent.holds(&member(&["b", "a"])));
        assert!(!parent.holds(&member(&[])));
    }

    #[test]
    fn radius_toward_is_constant_for_a_uniform_rim() {
        let uniform = region(&["a"], [140.0; RIM]);
        for i in 0..RIM {
            let theta = i as f32 / RIM as f32 * std::f32::consts::TAU + 0.03;
            let point = Vec2::new(theta.cos(), theta.sin()) * 500.0;
            assert!((uniform.radius_toward(point) - 140.0).abs() < 1e-3);
        }
    }

    #[test]
    fn radius_toward_interpolates_across_a_bucket_boundary() {
        let mut radii = [100.0; RIM];
        radii[1] = 200.0;
        let stepped = region(&["a"], radii);

        // Halfway between bucket 0 and bucket 1 is halfway between their radii.
        let half = std::f32::consts::TAU / RIM as f32 / 2.0;
        let midpoint = Vec2::new(half.cos(), half.sin()) * 500.0;
        assert!((stepped.radius_toward(midpoint) - 150.0).abs() < 1.0);

        // And the value is continuous: nudging the bearing barely moves it.
        let nudged = half + 1e-4;
        let before = stepped.radius_toward(Vec2::new(half.cos(), half.sin()) * 500.0);
        let after = stepped.radius_toward(Vec2::new(nudged.cos(), nudged.sin()) * 500.0);
        assert!((before - after).abs() < 1.0);
    }
}
