//! Keeps non-nested terrains from overlapping.
//!
//! Terrains are derived from member positions (see [`crate::terrain`]), so
//! the only way to separate two blobs is to move the nodes they enclose. Two
//! systems do that by writing `Transform` directly — the same technique
//! [`crate::drag::update_node_drag`] uses to move a dynamic body — rather
//! than by accumulating `ExternalForce`:
//!
//! * [`relax_terrain_overlap`] pushes overlapping *sibling* regions apart.
//!   Nested regions are exempt, because nesting is exactly the case where
//!   overlap is meaningful.
//! * [`apply_terrain_cohesion`] reels in members that have drifted far from
//!   their own terrain, so the terrain-blind repulsion in [`crate::layout`]
//!   can't interleave two groups faster than separation pulls them apart.
//!
//! Positional relaxation is deliberate. Rapier's `ExternalForce` is an absolute,
//! persistent body force that nothing in this codebase zeroes, and a node's mass
//! is its collider area (~7854 for a 50-unit ball), so force constants here
//! would be neither stable nor interpretable. Moving the transform is immune to
//! all of that and converges monotonically.

use crate::drag::Dragging;
use crate::terrain::{TerrainMember, TerrainRegion};
use bevy::prelude::*;
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

/// Clearance (world units) required between two non-nested terrain rims, so the
/// gap reads as deliberate rather than as a near-miss.
const SEPARATION_MARGIN: f32 = 60.0;

/// Overlap below this is ignored, so terrains resting at the margin don't churn.
const SEPARATION_DEADZONE: f32 = 6.0;

/// Fraction of the remaining overlap closed per frame, before the speed cap.
const RELAX_FRACTION: f32 = 0.2;

/// Ceiling on separation speed (world units per second). Kept well below the
/// rim's own response rate (`LERP_RATE` = 9.0, ~110ms) so separation doesn't
/// outrun the geometry it measures and overshoot.
const MAX_RELAX_SPEED: f32 = 150.0;

/// How far from its terrain's centroid a member may drift before cohesion acts.
/// Roughly a comfortable cluster radius, so cohesion is inert in the common case
/// and only reels in strays instead of fighting node-node repulsion.
const COHESION_SLACK: f32 = 150.0;

/// Fraction of the excess distance closed per frame, before the speed cap.
const COHESION_FRACTION: f32 = 0.1;

/// Ceiling on cohesion speed. Below [`MAX_RELAX_SPEED`] so a member is never
/// held inside a foreign terrain by its own.
const MAX_COHESION_SPEED: f32 = 60.0;

/// Which parts of the terrain layout run.
///
/// Both are on unless an application arranges terrain members itself and would
/// only be fought by them.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerrainLayoutConfig {
    /// Whether overlapping sibling terrains are pushed apart
    /// ([`relax_terrain_overlap`]).
    pub separation: bool,
    /// Whether members that stray from their terrain are reeled back in
    /// ([`apply_terrain_cohesion`]).
    pub cohesion: bool,
}

impl Default for TerrainLayoutConfig {
    fn default() -> Self {
        Self {
            separation: true,
            cohesion: true,
        }
    }
}

/// Centroid distance below which the separation axis is ill-defined.
const DEGENERATE_EPSILON: f32 = 1e-3;

/// A stable arbitrary direction for two exactly co-located regions, so they
/// separate along a consistent axis instead of flipping frame to frame.
fn fallback_axis(a: &[String], b: &[String]) -> Vec2 {
    let mut hasher = DefaultHasher::new();
    a.hash(&mut hasher);
    b.hash(&mut hasher);
    let angle = (hasher.finish() % 3600) as f32 / 3600.0 * std::f32::consts::TAU;
    Vec2::new(angle.cos(), angle.sin())
}

/// How far to translate `a` (and `-1` times that, `b`) this frame to resolve
/// their rim overlap, or `None` if they already clear each other.
///
/// Split out from the system so the pair math is testable without an `App`.
fn separation_step(a: &TerrainRegion, b: &TerrainRegion, dt: f32) -> Option<Vec2> {
    let axis = b.centroid - a.centroid;
    let distance = axis.length();
    let direction = if distance < DEGENERATE_EPSILON {
        fallback_axis(&a.path, &b.path)
    } else {
        axis / distance
    };

    let reach = a.radius_toward(b.centroid) + b.radius_toward(a.centroid);
    let overlap = reach + SEPARATION_MARGIN - distance;
    if overlap < SEPARATION_DEADZONE {
        return None;
    }

    Some(direction * (overlap * RELAX_FRACTION).min(MAX_RELAX_SPEED * dt))
}

/// Translate overlapping sibling terrains apart until their rims clear.
///
/// Every member of a region receives the *same* offset, which translates the
/// blob rigidly: its rim shape, and therefore the overlap measurement that
/// produced the offset, is unchanged by the response. Scaling by member count or
/// pushing each member individually would deform the blob and make this chase
/// its own tail.
///
/// The region query is read-only and never touches `Transform`, so despite the
/// B0001 warning on `update_terrain_bounds` no `Without<TerrainRegion>` filter is
/// needed here — `TerrainRegion::centroid` is what's read, and
/// `update_terrain_bounds` keeps it identical to the region's transform.
pub fn relax_terrain_overlap(
    time: Res<Time>,
    config: Res<TerrainLayoutConfig>,
    regions: Query<(&TerrainRegion, &Visibility)>,
    dragged: Query<&TerrainMember, With<Dragging>>,
    mut members: Query<(&TerrainMember, &mut Transform), Without<Dragging>>,
) {
    if !config.separation {
        return;
    }

    // Hidden regions have frozen bounds (`update_terrain_bounds` stops tracking
    // a region with no visible members), so acting on them would push nodes
    // around based on stale geometry.
    let mut visible: Vec<&TerrainRegion> = regions
        .iter()
        .filter(|(_, visibility)| **visibility != Visibility::Hidden)
        .map(|(region, _)| region)
        .collect();
    if visible.len() < 2 {
        return;
    }
    // Archetype order isn't a contract; sorting keeps the degenerate-axis
    // tiebreak and the accumulation order reproducible frame to frame.
    visible.sort_unstable_by(|a, b| a.path.cmp(&b.path));

    // A dragged node distends its terrain's rim arbitrarily; separating on that
    // would catapult every other member of the terrain. Don't fight the user.
    let holds_dragged: Vec<bool> = visible
        .iter()
        .map(|region| dragged.iter().any(|member| region.holds(member)))
        .collect();

    // Only siblings are pushed apart, so pairs are only made within each
    // family rather than out of every two regions on screen. Each family keeps
    // the sorted order, and families share no region, so every push is summed
    // in the same order as over all the pairs.
    let mut families: HashMap<&[String], Vec<usize>> = HashMap::new();
    for (index, region) in visible.iter().enumerate() {
        families
            .entry(region.parent_path())
            .or_default()
            .push(index);
    }
    // How far each region is pushed, which is how far each of its members is.
    // Summing per region keeps the pair loop from growing with the members.
    let dt = time.delta_secs();
    let mut pushes = vec![Vec2::ZERO; visible.len()];
    for family in families.values() {
        for (n, &i) in family.iter().enumerate() {
            for &j in &family[n + 1..] {
                if holds_dragged[i] || holds_dragged[j] {
                    continue;
                }
                if let Some(step) = separation_step(visible[i], visible[j], dt) {
                    pushes[i] -= step;
                    pushes[j] += step;
                }
            }
        }
    }

    // Only the regions that are pushed can move a member. Once the terrains
    // clear each other that is none of them, and checking every member against
    // every region to add nothing grows with members * regions.
    let pushed: Vec<(&TerrainRegion, Vec2)> = visible
        .into_iter()
        .zip(pushes)
        .filter(|(_, push)| *push != Vec2::ZERO)
        .collect();
    if pushed.is_empty() {
        return;
    }

    let limit = MAX_RELAX_SPEED * dt;
    for (member, mut transform) in members.iter_mut() {
        // A member goes with its own terrain and with every one around that.
        let offset: Vec2 = pushed
            .iter()
            .filter(|(region, _)| region.holds(member))
            .map(|(_, push)| *push)
            .sum();
        // Most members aren't pushed, and are left unwritten.
        if offset != Vec2::ZERO {
            let offset = offset.clamp_length_max(limit);
            transform.translation.x += offset.x;
            transform.translation.y += offset.y;
        }
    }
}

/// Pull members that have strayed back toward their own terrain's centroid.
///
/// Neutral with respect to [`relax_terrain_overlap`]: separation translates a
/// blob rigidly, so the intra-terrain distances cohesion acts on are unchanged.
pub fn apply_terrain_cohesion(
    time: Res<Time>,
    config: Res<TerrainLayoutConfig>,
    regions: Query<(&TerrainRegion, &Visibility)>,
    mut members: Query<(&TerrainMember, &mut Transform), Without<Dragging>>,
) {
    if !config.cohesion {
        return;
    }

    // Keyed by borrowed keys, so a member's can be looked up from one buffer
    // rather than by cloning every one of its keys every frame.
    let centroids: HashMap<Vec<&str>, Vec2> = regions
        .iter()
        .filter(|(_, visibility)| **visibility != Visibility::Hidden)
        .map(|(region, _)| {
            let path = region.path.iter().map(String::as_str).collect();
            (path, region.centroid)
        })
        .collect();
    if centroids.is_empty() {
        return;
    }

    let limit = MAX_COHESION_SPEED * time.delta_secs();
    let mut keys: Vec<&str> = Vec::new();
    for (member, mut transform) in members.iter_mut() {
        if member.segments.is_empty() {
            continue;
        }
        keys.clear();
        keys.extend(member.segments.iter().map(|(key, _)| key.as_str()));
        // Absent for the frame between a membership change and the next
        // `rebuild_terrains`.
        let Some(centroid) = centroids.get(keys.as_slice()) else {
            continue;
        };

        let delta = *centroid - transform.translation.truncate();
        let distance = delta.length();
        if distance <= COHESION_SLACK {
            continue;
        }
        let step = delta.normalize_or_zero()
            * ((distance - COHESION_SLACK) * COHESION_FRACTION).min(limit);
        transform.translation.x += step.x;
        transform.translation.y += step.y;
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use crate::terrain::RIM;

    fn region(path: &[&str], centroid: Vec2, radius: f32) -> TerrainRegion {
        TerrainRegion {
            path: path.iter().map(|key| key.to_string()).collect(),
            depth: path.len(),
            centroid,
            radii: [radius; RIM],
        }
    }

    #[test]
    fn clear_regions_are_left_alone() {
        let a = region(&["a"], Vec2::ZERO, 100.0);
        let b = region(&["b"], Vec2::new(1000.0, 0.0), 100.0);
        assert!(separation_step(&a, &b, 1.0 / 60.0).is_none());
    }

    #[test]
    fn overlapping_regions_push_along_the_centroid_axis() {
        let a = region(&["a"], Vec2::ZERO, 100.0);
        let b = region(&["b"], Vec2::new(150.0, 0.0), 100.0);
        let step = separation_step(&a, &b, 1.0).expect("overlapping regions separate");
        // 100 + 100 + 60 margin - 150 apart = 110 of overlap.
        assert!((step.x - 110.0 * RELAX_FRACTION).abs() < 1e-3);
        assert!(step.y.abs() < 1e-3);
    }

    #[test]
    fn separation_speed_is_capped_by_the_timestep() {
        let a = region(&["a"], Vec2::ZERO, 500.0);
        let b = region(&["b"], Vec2::new(10.0, 0.0), 500.0);
        let dt = 1.0 / 60.0;
        let step = separation_step(&a, &b, dt).expect("overlapping regions separate");
        assert!((step.length() - MAX_RELAX_SPEED * dt).abs() < 1e-3);
    }

    #[test]
    fn colocated_regions_separate_deterministically() {
        let a = region(&["a"], Vec2::ZERO, 100.0);
        let b = region(&["b"], Vec2::ZERO, 100.0);
        let first = separation_step(&a, &b, 1.0).expect("co-located regions separate");
        let second = separation_step(&a, &b, 1.0).expect("co-located regions separate");
        assert_eq!(first, second);
        assert!(first.length() > 0.0);
    }

    /// Drive the systems through a real `App`. Query conflicts (B0001) are a
    /// runtime panic rather than a compile error, so the geometry tests above
    /// can't catch them — only actually running the schedule can.
    fn app() -> App {
        let mut app = App::new();
        // No `TimePlugin`: with real time, consecutive `update()` calls are
        // microseconds apart and every step rounds to nothing. A fixed delta
        // makes the assertions below deterministic.
        let mut time = Time::<()>::default();
        time.advance_by(std::time::Duration::from_secs_f32(1.0 / 60.0));
        app.insert_resource(time);
        app.init_resource::<TerrainLayoutConfig>();
        app.add_systems(
            Update,
            (relax_terrain_overlap, apply_terrain_cohesion).chain(),
        );
        app
    }

    fn spawn_region(app: &mut App, path: &[&str], centroid: Vec2, radius: f32) {
        app.world_mut()
            .spawn((region(path, centroid, radius), Visibility::Inherited));
    }

    fn spawn_member(app: &mut App, keys: &[&str], position: Vec2) -> Entity {
        app.world_mut()
            .spawn((
                TerrainMember {
                    segments: keys
                        .iter()
                        .map(|k| (k.to_string(), k.to_string()))
                        .collect(),
                },
                Transform::from_xyz(position.x, position.y, 0.0),
            ))
            .id()
    }

    fn position(app: &App, entity: Entity) -> Vec2 {
        app.world()
            .entity(entity)
            .get::<Transform>()
            .expect("member keeps its transform")
            .translation
            .truncate()
    }

    #[test]
    fn overlapping_siblings_drift_apart() {
        let mut app = app();
        spawn_region(&mut app, &["a"], Vec2::ZERO, 100.0);
        spawn_region(&mut app, &["b"], Vec2::new(150.0, 0.0), 100.0);
        let left = spawn_member(&mut app, &["a"], Vec2::ZERO);
        let right = spawn_member(&mut app, &["b"], Vec2::new(150.0, 0.0));

        for _ in 0..10 {
            app.update();
        }

        // The regions' own bounds are frozen here (`update_terrain_bounds` isn't
        // in this schedule), so separation keeps pushing at a constant rate; all
        // that's asserted is direction and the per-frame speed cap.
        assert!(position(&app, left).x < -1.0);
        assert!(position(&app, right).x > 151.0);
        assert!(position(&app, left).y.abs() < 1e-3);
    }

    #[test]
    fn only_terrains_inside_the_same_one_push_each_other() {
        let mut app = app();
        // Three clear parents. Inside `a` and `b`, two cousins on top of each
        // other; inside `c`, two siblings.
        for (parent, x) in [("a", -4000.0), ("b", 0.0), ("c", 4000.0)] {
            spawn_region(&mut app, &[parent], Vec2::new(x, 2000.0), 100.0);
        }
        spawn_region(&mut app, &["a", "x"], Vec2::ZERO, 100.0);
        spawn_region(&mut app, &["b", "y"], Vec2::new(50.0, 0.0), 100.0);
        spawn_region(&mut app, &["c", "p"], Vec2::new(0.0, -1000.0), 100.0);
        spawn_region(&mut app, &["c", "q"], Vec2::new(50.0, -1000.0), 100.0);
        let cousins = [
            spawn_member(&mut app, &["a", "x"], Vec2::ZERO),
            spawn_member(&mut app, &["b", "y"], Vec2::new(50.0, 0.0)),
        ];
        let left = spawn_member(&mut app, &["c", "p"], Vec2::new(0.0, -1000.0));
        let right = spawn_member(&mut app, &["c", "q"], Vec2::new(50.0, -1000.0));

        for _ in 0..10 {
            app.update();
        }

        assert_eq!(position(&app, cousins[0]), Vec2::ZERO);
        assert_eq!(position(&app, cousins[1]), Vec2::new(50.0, 0.0));
        assert!(position(&app, left).x < -1.0);
        assert!(position(&app, right).x > 51.0);
    }

    #[test]
    fn nested_terrains_are_left_alone() {
        let mut app = app();
        spawn_region(&mut app, &["a"], Vec2::ZERO, 400.0);
        spawn_region(&mut app, &["a", "b"], Vec2::ZERO, 100.0);
        let member = spawn_member(&mut app, &["a", "b"], Vec2::ZERO);

        for _ in 0..10 {
            app.update();
        }

        // A child sitting entirely inside its parent is the intended case.
        assert_eq!(position(&app, member), Vec2::ZERO);
    }

    #[test]
    fn a_nested_terrain_goes_with_the_one_around_it() {
        let mut app = app();
        spawn_region(&mut app, &["a"], Vec2::ZERO, 100.0);
        spawn_region(&mut app, &["a", "b"], Vec2::ZERO, 50.0);
        spawn_region(&mut app, &["c"], Vec2::new(150.0, 0.0), 100.0);
        let outer = spawn_member(&mut app, &["a"], Vec2::new(0.0, 30.0));
        let inner = spawn_member(&mut app, &["a", "b"], Vec2::ZERO);
        let other = spawn_member(&mut app, &["c"], Vec2::new(150.0, 0.0));

        app.update();

        // One step, capped by the timestep: everything in `a` one way, however
        // deep, and everything in `c` the other.
        let step = Vec2::X * MAX_RELAX_SPEED / 60.0;
        let moved = |member: Entity, from: Vec2, by: Vec2| {
            let at = position(&app, member);
            assert!((at - from - by).length() < 1e-4, "{at} from {from}");
        };
        moved(outer, Vec2::new(0.0, 30.0), -step);
        moved(inner, Vec2::ZERO, -step);
        moved(other, Vec2::new(150.0, 0.0), step);
    }

    #[test]
    fn hidden_regions_do_not_move_anything() {
        let mut app = app();
        app.world_mut()
            .spawn((region(&["a"], Vec2::ZERO, 100.0), Visibility::Hidden));
        app.world_mut().spawn((
            region(&["b"], Vec2::new(150.0, 0.0), 100.0),
            Visibility::Hidden,
        ));
        let member = spawn_member(&mut app, &["a"], Vec2::ZERO);

        for _ in 0..10 {
            app.update();
        }

        assert_eq!(position(&app, member), Vec2::ZERO);
    }

    #[test]
    fn a_dragged_terrain_is_not_pushed() {
        let mut app = app();
        spawn_region(&mut app, &["a"], Vec2::ZERO, 100.0);
        spawn_region(&mut app, &["b"], Vec2::new(150.0, 0.0), 100.0);
        let member = spawn_member(&mut app, &["a"], Vec2::ZERO);
        let other = spawn_member(&mut app, &["b"], Vec2::new(150.0, 0.0));
        app.world_mut()
            .entity_mut(member)
            .insert(Dragging::default());

        for _ in 0..10 {
            app.update();
        }

        assert_eq!(position(&app, other), Vec2::new(150.0, 0.0));
    }

    #[test]
    fn cohesion_reels_in_a_stray_member() {
        let mut app = app();
        spawn_region(&mut app, &["a"], Vec2::ZERO, 100.0);
        let stray = spawn_member(&mut app, &["a"], Vec2::new(1000.0, 0.0));
        let near = spawn_member(&mut app, &["a"], Vec2::new(50.0, 0.0));

        for _ in 0..10 {
            app.update();
        }

        assert!(position(&app, stray).x < 1000.0);
        // Inside the slack radius, cohesion is inert.
        assert_eq!(position(&app, near), Vec2::new(50.0, 0.0));
    }

    #[test]
    fn switched_off_it_moves_nothing() {
        let mut app = app();
        app.insert_resource(TerrainLayoutConfig {
            separation: false,
            cohesion: false,
        });
        // Two overlapping siblings, and a member far from its own terrain.
        spawn_region(&mut app, &["a"], Vec2::ZERO, 100.0);
        spawn_region(&mut app, &["b"], Vec2::new(50.0, 0.0), 100.0);
        let near = spawn_member(&mut app, &["a"], Vec2::ZERO);
        let stray = spawn_member(&mut app, &["b"], Vec2::new(5000.0, 0.0));

        app.update();

        assert_eq!(position(&app, near), Vec2::ZERO);
        assert_eq!(position(&app, stray), Vec2::new(5000.0, 0.0));
    }
}
