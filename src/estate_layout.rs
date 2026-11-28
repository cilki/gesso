//! Arranges the nodes of an estate.
//!
//! The force layout in [`crate::layout`] is built for a graph that changes a
//! node at a time under a user who is watching. An estate arrives all at once,
//! is redrawn whenever its file is saved, and may be drawn once and never
//! looked at again (`gesso render`), so it needs an arrangement that is
//! readable within a second and stays put. [`EstatePlugin`](crate::estate::EstatePlugin)
//! switches the force layout and the terrain layout off and runs this instead.
//!
//! The layout works on _units_. A closed node is a unit, and so is an open
//! composite together with everything inside it, which moves as one piece. The
//! units inside the same thing are _siblings_, and every rule is between
//! siblings, so the estate is arranged one level at a time: the top level
//! first, then the inside of each open composite on its own.
//!
//! - Two siblings are kept apart: by a comfortable gap if both are nodes, and
//!   by enough that their terrains don't touch if either is an open composite.
//! - Two linked siblings are drawn together until they are a link's length
//!   apart.
//! - Siblings that have drifted further from the middle of their group than
//!   the group needs are drawn back in, so nothing is left out on its own.
//!
//! Keeping apart is a constraint, satisfied almost completely every frame,
//! while the other two only pull gently. So a unit linked to several others
//! ends up among them without ever being pulled onto one, and a group is
//! never drawn in tighter than it can pack.
//!
//! The pulls also fade. Links can ask for more than fits (ten nodes all linked
//! to one can't all be a link's length from it and a gap from each other), and
//! an arrangement that keeps trying never comes to rest. So the layout has
//! [`LayoutHeat`]: full when something changes, gone a few seconds later,
//! leaving only the constraints, which are satisfied and so move nothing.
//!
//! Like [`crate::terrain_layout`], this moves `Transform`s directly.

use crate::drag::Dragging;
use crate::estate::{EstateGraph, EstateNode, EstateTerrain};
use crate::link::Link;
use crate::node::NodeId;
use crate::terrain::{BASE_PADDING, LEVEL_PADDING, TerrainLevels};
use bevy::prelude::*;
use std::collections::{BTreeMap, HashMap};

/// The closest two sibling nodes settle to, center to center. Wide enough that
/// the cards under two nodes side by side don't overlap.
const NODE_GAP: f32 = 240.0;

/// The closest a node comes to the edge of a sibling's terrain.
const NODE_CLEARANCE: f32 = 110.0;

/// The closest the edges of two sibling terrains come. More than the terrain
/// layout asks for, so it has nothing left to correct.
const TERRAIN_CLEARANCE: f32 = 90.0;

/// How far apart the edges of two linked units may be before the link pulls
/// them together.
const LINK_LENGTH: f32 = 380.0;

/// How much room a group of siblings is given before the ones on the outside
/// are drawn in, as a multiple of the radius its members would need if they
/// packed perfectly. Loose enough that drawing in never competes with keeping
/// apart.
const GROUP_SLACK: f32 = 1.5;

/// Fraction of a too-long link, or of a sibling's distance outside its group,
/// closed per second.
const PULL_RATE: f32 = 2.5;

/// Ceiling on how fast a link pulls, in world units per second. Low enough
/// that the constraints always win.
const MAX_PULL_SPEED: f32 = 300.0;

/// How long the pulls take to fade once nothing is changing, in seconds.
const COOLING_SECS: f32 = 5.0;

/// How strongly the layout is still pulling, from 1 (something just changed)
/// down to 0 (it has come to rest).
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct LayoutHeat(pub f32);

impl Default for LayoutHeat {
    fn default() -> Self {
        Self(1.0)
    }
}

/// How many times a frame the keep-apart constraints are gone over, and how
/// much of each shortfall one pass closes. Together they close nearly all of
/// it, without the overshoot of closing it in one step when constraints
/// disagree.
const PASSES: usize = 4;
const STIFFNESS: f32 = 0.5;

/// Ceiling on how fast the layout moves a node, in world units per second, so
/// that even a large correction is something the eye can follow.
const MAX_SPEED: f32 = 900.0;

/// A node as the layout sees it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Body {
    pub position: Vec2,
    /// Every open composite the node is inside, outermost first. Nodes whose
    /// innermost one is the same are siblings.
    pub inside: Vec<usize>,
    /// Held nodes push others but aren't moved: the user has hold of them.
    pub held: bool,
}

/// One end of a link.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum End {
    /// The body at this index.
    Body(usize),
    /// An open composite: every body with this in its [`Body::inside`].
    Ground(usize),
}

/// Something the layout moves as one piece.
struct Unit {
    /// The bodies that move with it.
    members: Vec<usize>,
    /// What it is inside; units with the same value are siblings.
    parent: Option<usize>,
    /// How far past its outermost member its terrain is drawn. Zero for a
    /// node, which has no terrain.
    padding: f32,
    /// Whether a member is held, which pins the whole unit.
    held: bool,
}

impl Unit {
    fn is_ground(&self) -> bool {
        self.padding > 0.0
    }

    /// The middle of the unit, and how far its edge is from there.
    fn circle(&self, positions: &[Vec2]) -> (Vec2, f32) {
        let center = self
            .members
            .iter()
            .map(|&member| positions[member])
            .sum::<Vec2>()
            / self.members.len() as f32;
        let reach = self
            .members
            .iter()
            .map(|&member| positions[member].distance(center))
            .fold(0.0, f32::max);
        (center, reach + self.padding)
    }
}

/// The units `bodies` make up, by the link end that names each.
fn units(bodies: &[Body], levels: usize) -> BTreeMap<End, Unit> {
    let mut units = BTreeMap::new();
    for (index, body) in bodies.iter().enumerate() {
        units.insert(
            End::Body(index),
            Unit {
                members: vec![index],
                parent: body.inside.last().copied(),
                padding: 0.0,
                held: body.held,
            },
        );
        for (place, &composite) in body.inside.iter().enumerate() {
            let depth = place + 1;
            let ground = units.entry(End::Ground(composite)).or_insert_with(|| Unit {
                members: Vec::new(),
                parent: place.checked_sub(1).map(|outer| body.inside[outer]),
                // What the terrain module pads a terrain of this depth by.
                padding: BASE_PADDING + levels.saturating_sub(depth) as f32 * LEVEL_PADDING,
                held: false,
            });
            ground.members.push(index);
            ground.held |= body.held;
        }
    }
    units
}

/// A direction for two units in exactly the same place to part along, fixed by
/// which two they are so they don't change their minds between frames.
fn fallback_axis(a: usize, b: usize) -> Vec2 {
    let angle = (a * 31 + b * 17) as f32 * 0.618;
    Vec2::new(angle.cos(), angle.sin())
}

/// Move two units along `step`: `a` by it and `b` against it, each by half, or
/// one of them all the way if the other is held.
fn shift(positions: &mut [Vec2], a: &Unit, b: &Unit, step: Vec2) {
    let (share_a, share_b) = match (a.held, b.held) {
        (false, false) => (0.5, 0.5),
        (false, true) => (1.0, 0.0),
        (true, false) => (0.0, 1.0),
        (true, true) => return,
    };
    for &member in &a.members {
        positions[member] += step * share_a;
    }
    for &member in &b.members {
        positions[member] -= step * share_b;
    }
}

/// How far each body should move this frame.
///
/// `levels` is how many levels of terrain are drawn, which sets how far each
/// one is padded. `heat` scales the pulls, from 1 down to none at 0.
pub(crate) fn relax(
    bodies: &[Body],
    links: &[(End, End)],
    levels: usize,
    heat: f32,
    dt: f32,
) -> Vec<Vec2> {
    let mut positions: Vec<Vec2> = bodies.iter().map(|body| body.position).collect();
    let units = units(bodies, levels);

    // Links pull.
    let pull = (PULL_RATE * dt).min(0.5) * heat;
    let max_pull = MAX_PULL_SPEED * dt * heat;
    for (from, to) in links {
        let (Some(from), Some(to)) = (units.get(from), units.get(to)) else {
            continue;
        };
        if from.parent != to.parent {
            continue;
        }
        let (from_center, from_edge) = from.circle(&positions);
        let (to_center, to_edge) = to.circle(&positions);
        let delta = to_center - from_center;
        let distance = delta.length();
        let length = LINK_LENGTH + from_edge + to_edge;
        if distance <= length {
            continue;
        }
        let closing = ((distance - length) * pull).min(max_pull);
        shift(&mut positions, from, to, delta / distance * closing);
    }

    let mut siblings: BTreeMap<Option<usize>, Vec<&Unit>> = BTreeMap::new();
    for unit in units.values() {
        siblings.entry(unit.parent).or_default().push(unit);
    }

    // Groups draw in.
    for group in siblings.values() {
        if group.len() < 2 {
            continue;
        }
        let circles: Vec<(Vec2, f32)> = group.iter().map(|unit| unit.circle(&positions)).collect();
        let middle = circles.iter().map(|(center, _)| *center).sum::<Vec2>() / group.len() as f32;
        // Circles of these sizes, each with half a gap around it, cover this
        // much; a disc of the same area is the least the group can take up.
        let area: f32 = circles
            .iter()
            .map(|(_, edge)| (edge + NODE_GAP / 2.0).powi(2))
            .sum();
        let room = area.sqrt() * GROUP_SLACK;
        for (unit, (center, edge)) in group.iter().zip(circles) {
            if unit.held {
                continue;
            }
            let delta = middle - center;
            let outside = delta.length() + edge - room;
            if outside <= 0.0 {
                continue;
            }
            let closing = (outside * pull).min(max_pull);
            let step = delta.normalize_or_zero() * closing;
            for &member in &unit.members {
                positions[member] += step;
            }
        }
    }

    // Siblings keep apart.
    for _ in 0..PASSES {
        for group in siblings.values() {
            for (place, a) in group.iter().enumerate() {
                for (offset, b) in group[place + 1..].iter().enumerate() {
                    let (a_center, a_edge) = a.circle(&positions);
                    let (b_center, b_edge) = b.circle(&positions);
                    let apart = a_edge
                        + b_edge
                        + match (a.is_ground(), b.is_ground()) {
                            (false, false) => NODE_GAP,
                            (true, true) => TERRAIN_CLEARANCE,
                            _ => NODE_CLEARANCE,
                        };
                    let delta = b_center - a_center;
                    let distance = delta.length();
                    if distance >= apart {
                        continue;
                    }
                    let axis = if distance < 1e-3 {
                        fallback_axis(place, place + 1 + offset)
                    } else {
                        delta / distance
                    };
                    shift(&mut positions, a, b, -axis * (apart - distance) * STIFFNESS);
                }
            }
        }
    }

    let limit = MAX_SPEED * dt;
    bodies
        .iter()
        .zip(positions)
        .map(|(body, position)| {
            if body.held {
                Vec2::ZERO
            } else {
                (position - body.position).clamp_length_max(limit)
            }
        })
        .collect()
}

/// Move every estate node a step toward a readable arrangement.
#[allow(clippy::too_many_arguments)]
pub fn relax_estate_layout(
    time: Res<Time>,
    graph: Res<EstateGraph>,
    levels: Res<TerrainLevels>,
    mut heat: ResMut<LayoutHeat>,
    added: Query<(), Added<EstateNode>>,
    links: Query<&Link>,
    terrains: Query<(&EstateTerrain, &NodeId)>,
    mut nodes: Query<(&EstateNode, &NodeId, &mut Transform, Has<Dragging>)>,
) {
    let mut ends: HashMap<NodeId, End> = HashMap::new();
    for (terrain, id) in &terrains {
        if let Some(composite) = graph.0.index_of(&terrain.path) {
            ends.insert(*id, End::Ground(composite));
        }
    }
    let mut bodies = Vec::new();
    for (node, id, transform, held) in &nodes {
        ends.insert(*id, End::Body(bodies.len()));
        bodies.push(Body {
            position: transform.translation.truncate(),
            inside: graph
                .0
                .index_of(&node.path)
                .map(|index| graph.0.ancestors(index))
                .unwrap_or_default(),
            held,
        });
    }
    if bodies.len() < 2 {
        return;
    }

    // Anything new on screen, or the user moving something, is a reason to
    // arrange again. Otherwise the layout cools.
    let disturbed = !added.is_empty() || bodies.iter().any(|body| body.held);
    let wanted = if disturbed {
        1.0
    } else {
        (heat.0 - time.delta_secs() / COOLING_SECS).max(0.0)
    };
    if heat.0 != wanted {
        heat.0 = wanted;
    }

    let links: Vec<(End, End)> = links
        .iter()
        .filter_map(|link| Some((*ends.get(&link.from)?, *ends.get(&link.to)?)))
        .collect();

    // A long frame (a stall, a breakpoint) is treated as a normal one, so the
    // layout never takes a leap.
    let dt = time.delta_secs().min(1.0 / 30.0);
    let moves = relax(&bodies, &links, levels.0, heat.0, dt);

    for ((_, _, mut transform, _), movement) in nodes.iter_mut().zip(moves) {
        if movement.length_squared() > 1e-6 {
            transform.translation.x += movement.x;
            transform.translation.y += movement.y;
        }
    }
}

#[cfg(test)]
mod test_estate_layout {
    use super::*;

    const DT: f32 = 1.0 / 60.0;

    /// A link between the first two bodies.
    const LINK: (End, End) = (End::Body(0), End::Body(1));

    fn body(x: f32, y: f32, inside: &[usize]) -> Body {
        Body {
            position: Vec2::new(x, y),
            inside: inside.to_vec(),
            held: false,
        }
    }

    /// Run the layout until it stops moving anything, or for twenty seconds.
    /// Returns how many frames that took.
    fn settle(bodies: &mut [Body], links: &[(End, End)], levels: usize) -> usize {
        for frame in 0..1200 {
            let moves = relax(bodies, links, levels, 1.0, DT);
            if moves.iter().all(|movement| movement.length() < 1e-3) {
                return frame;
            }
            for (body, movement) in bodies.iter_mut().zip(moves) {
                body.position += movement;
            }
        }
        1200
    }

    fn middle(bodies: &[Body]) -> Vec2 {
        bodies.iter().map(|body| body.position).sum::<Vec2>() / bodies.len() as f32
    }

    #[test]
    fn crowded_nodes_spread_out() {
        let mut bodies = [
            body(0.0, 0.0, &[]),
            body(30.0, 0.0, &[]),
            body(0.0, 30.0, &[]),
        ];
        let frames = settle(&mut bodies, &[], 1);
        assert!(frames < 1200, "the layout never settled");
        for a in 0..bodies.len() {
            for b in (a + 1)..bodies.len() {
                let distance = bodies[a].position.distance(bodies[b].position);
                assert!(
                    distance > NODE_GAP - 1.0,
                    "{a} and {b} are {distance} apart"
                );
            }
        }
    }

    #[test]
    fn a_link_draws_its_ends_together() {
        let mut bodies = [body(0.0, 0.0, &[]), body(2000.0, 0.0, &[])];
        let frames = settle(&mut bodies, &[LINK], 1);
        assert!(frames < 1200, "the layout never settled");
        let distance = bodies[0].position.distance(bodies[1].position);
        assert!(distance < LINK_LENGTH + 1.0, "{distance}");
        // But not into each other.
        assert!(distance > NODE_GAP - 1.0, "{distance}");
    }

    #[test]
    fn a_link_between_nodes_inside_different_things_pulls_nothing() {
        // Arranging one level at a time means a link only acts within a level:
        // with it or without it, the same thing happens.
        let bodies = [body(0.0, 0.0, &[1]), body(5000.0, 0.0, &[2])];
        assert_eq!(
            relax(&bodies, &[LINK], 1, 1.0, DT),
            relax(&bodies, &[], 1, 1.0, DT)
        );
    }

    #[test]
    fn nodes_on_the_same_spot_still_part() {
        let mut bodies = [body(5.0, 5.0, &[]), body(5.0, 5.0, &[])];
        settle(&mut bodies, &[], 1);
        assert!(bodies[0].position.distance(bodies[1].position) > NODE_GAP - 1.0);
    }

    #[test]
    fn a_held_node_stays_where_the_user_has_it() {
        let mut bodies = [body(0.0, 0.0, &[]), body(30.0, 0.0, &[])];
        bodies[0].held = true;
        settle(&mut bodies, &[], 1);
        assert_eq!(bodies[0].position, Vec2::ZERO);
        // The other one made all the room.
        assert!(bodies[1].position.x > NODE_GAP - 1.0);
    }

    #[test]
    fn a_settled_layout_is_left_alone() {
        let bodies = [body(0.0, 0.0, &[]), body(NODE_GAP + 1.0, 0.0, &[])];
        assert_eq!(
            relax(&bodies, &[LINK], 1, 1.0, DT),
            [Vec2::ZERO, Vec2::ZERO]
        );
    }

    #[test]
    fn a_node_leaves_a_terrain_it_is_not_inside() {
        // Four children of composite 7 around the origin, and a top-level node
        // caught in the middle of them.
        let mut bodies = [
            body(-300.0, 0.0, &[7]),
            body(300.0, 0.0, &[7]),
            body(0.0, -300.0, &[7]),
            body(0.0, 300.0, &[7]),
            body(10.0, 0.0, &[]),
        ];
        let frames = settle(&mut bodies, &[], 1);
        assert!(frames < 1200, "the layout never settled");

        let center = middle(&bodies[..4]);
        let reach = bodies[..4]
            .iter()
            .map(|body| body.position.distance(center))
            .fold(0.0, f32::max);
        // The terrain kept its shape while the node left it.
        assert!((reach - 300.0).abs() < 1.0, "{reach}");
        let distance = bodies[4].position.distance(center);
        assert!(
            distance > reach + BASE_PADDING + NODE_CLEARANCE - 1.0,
            "the node is {distance} from the middle of a terrain reaching {reach}"
        );
    }

    #[test]
    fn two_open_composites_keep_their_terrains_apart() {
        let mut bodies = [
            body(-120.0, 0.0, &[1]),
            body(120.0, 0.0, &[1]),
            body(0.0, -120.0, &[2]),
            body(0.0, 120.0, &[2]),
        ];
        let frames = settle(&mut bodies, &[], 1);
        assert!(frames < 1200, "the layout never settled");

        let between = middle(&bodies[..2]).distance(middle(&bodies[2..]));
        let edges = 2.0 * (120.0 + BASE_PADDING);
        assert!(between > edges + TERRAIN_CLEARANCE - 1.0, "{between}");
        // Each moved as one piece.
        assert!((bodies[0].position.distance(bodies[1].position) - 240.0).abs() < 1.0);
        assert!((bodies[2].position.distance(bodies[3].position) - 240.0).abs() < 1.0);
    }

    #[test]
    fn what_is_inside_a_composite_is_arranged_on_its_own() {
        // Composite 2 is open inside composite 1, which makes it a sibling of
        // 1's two other children. Its own child is a sibling of nobody: how
        // close that is to 1's children is composite 2's business, and it is
        // far enough from both.
        let bodies = [
            body(0.0, 0.0, &[1]),
            body(NODE_GAP + 1.0, 0.0, &[1]),
            body(0.0, BASE_PADDING + NODE_CLEARANCE + 1.0, &[1, 2]),
        ];
        assert_eq!(relax(&bodies, &[], 2, 1.0, DT), [Vec2::ZERO; 3]);

        // Any closer and composite 2 is moved off, taking its child with it.
        let mut crowded = bodies.clone();
        crowded[2].position.y -= 50.0;
        let moves = relax(&crowded, &[], 2, 1.0, DT);
        assert!(moves[2].y > 0.0 && moves[0].y < 0.0, "{moves:?}");
    }

    #[test]
    fn an_outer_terrain_is_padded_for_the_levels_inside_it() {
        let bodies = [body(0.0, 0.0, &[1]), body(0.0, 0.0, &[1, 2])];
        let units = units(&bodies, 2);
        assert_eq!(units[&End::Ground(2)].padding, BASE_PADDING);
        assert_eq!(units[&End::Ground(1)].padding, BASE_PADDING + LEVEL_PADDING);
        assert_eq!(units[&End::Ground(1)].members, [0, 1]);
        assert_eq!(units[&End::Ground(2)].parent, Some(1));
        assert_eq!(units[&End::Ground(1)].parent, None);
        assert_eq!(units[&End::Body(1)].parent, Some(2));
    }

    #[test]
    fn a_link_to_an_open_composite_pulls_all_of_it() {
        // A node far to the left, linked to composite 7, whose two children
        // are far to the right. Both are top-level.
        let mut bodies = [
            body(-3000.0, 0.0, &[]),
            body(0.0, -120.0, &[7]),
            body(0.0, 120.0, &[7]),
        ];
        let frames = settle(&mut bodies, &[(End::Body(0), End::Ground(7))], 1);
        assert!(frames < 1200, "the layout never settled");

        let distance = bodies[0].position.distance(middle(&bodies[1..]));
        let edge = 120.0 + BASE_PADDING;
        assert!(distance < edge + LINK_LENGTH + 1.0, "{distance}");
        assert!(distance > edge + NODE_CLEARANCE - 1.0, "{distance}");
        // The children came along together.
        assert!((bodies[1].position.distance(bodies[2].position) - 240.0).abs() < 1.0);
    }

    #[test]
    fn a_stray_is_drawn_back_to_its_group() {
        let mut bodies = [
            body(0.0, 0.0, &[]),
            body(NODE_GAP, 0.0, &[]),
            body(0.0, NODE_GAP, &[]),
            body(9000.0, 0.0, &[]),
        ];
        let frames = settle(&mut bodies, &[], 1);
        assert!(frames < 1200, "the layout never settled");

        let center = middle(&bodies);
        for (index, body) in bodies.iter().enumerate() {
            let distance = body.position.distance(center);
            assert!(distance < 2.0 * NODE_GAP, "{index} is {distance} out");
        }
        // And the group it came back to is still spread out.
        for a in 0..bodies.len() {
            for b in (a + 1)..bodies.len() {
                assert!(bodies[a].position.distance(bodies[b].position) > NODE_GAP - 1.0);
            }
        }
    }

    #[test]
    fn a_group_with_room_is_left_alone() {
        // Eight nodes on the ring a composite opens them onto, each a gap from
        // the next.
        let radius = (NODE_GAP + 0.1) / (2.0 * (std::f32::consts::PI / 8.0).sin());
        let bodies: Vec<Body> = (0..8)
            .map(|i| {
                let angle = i as f32 / 8.0 * std::f32::consts::TAU;
                body(radius * angle.cos(), radius * angle.sin(), &[3])
            })
            .collect();
        for movement in relax(&bodies, &[], 1, 1.0, DT) {
            assert!(movement.length() < 1e-3, "{movement}");
        }
    }

    #[test]
    fn a_cold_layout_only_keeps_things_apart() {
        // Linked and far apart, which a warm layout would do something about.
        let apart = [body(0.0, 0.0, &[]), body(5000.0, 0.0, &[])];
        assert_ne!(relax(&apart, &[LINK], 1, 1.0, DT), [Vec2::ZERO; 2]);
        assert_eq!(relax(&apart, &[LINK], 1, 0.0, DT), [Vec2::ZERO; 2]);

        // Too close is still too close.
        let crowded = [body(0.0, 0.0, &[]), body(50.0, 0.0, &[])];
        assert_ne!(relax(&crowded, &[], 1, 0.0, DT), [Vec2::ZERO; 2]);
    }

    #[test]
    fn a_link_never_pulls_a_node_onto_another() {
        // A node far to the left, linked to one far to the right, with a third
        // standing between them. The other two are held, so only the first
        // can move, and its link drags it straight at the one in the way.
        let mut bodies = [
            body(-2000.0, 0.0, &[]),
            body(2000.0, 0.0, &[]),
            body(0.0, 0.0, &[]),
        ];
        bodies[1].held = true;
        bodies[2].held = true;
        let frames = settle(&mut bodies, &[LINK], 1);
        assert!(frames < 1200, "the layout never settled");

        let distance = bodies[0].position.distance(bodies[2].position);
        assert!(distance > NODE_GAP - 1.0, "{distance}");
        // It did get as far as the one in the way.
        assert!(distance < NODE_GAP + 1.0, "{distance}");
    }
}
