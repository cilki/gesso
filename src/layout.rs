use crate::link::Link;
use crate::node::NodeId;
use bevy::prelude::*;
use bevy_rapier2d::prelude::*;

/// Configuration parameters for force-directed layout algorithm
#[derive(Resource, Clone)]
pub struct LayoutConfig {
    /// Repulsion strength between nodes (Coulomb's law constant)
    pub repulsion_strength: f32,

    /// Spring attraction strength along edges (Hooke's law constant)
    pub spring_strength: f32,

    /// Desired rest length for springs (edges)
    pub rest_length: f32,

    /// Velocity damping factor (0.0 = no damping, 1.0 = instant stop)
    pub damping: f32,

    /// Maximum force magnitude to prevent instability
    pub max_force: f32,
}

impl Default for LayoutConfig {
    fn default() -> Self {
        Self {
            repulsion_strength: 50000.0,
            spring_strength: 0.1,
            rest_length: 200.0,
            damping: 0.85,
            max_force: 1000.0,
        }
    }
}

/// Apply Coulomb's law repulsion forces between all node pairs
/// F_repel = k_repel / distance²
///
/// The push is the same both ways, so each pair is worked out once and given
/// to both nodes, and each node's force is written once with its total.
///
/// With no strength there is no force, so the pairs aren't visited at all.
/// That is how the estate view switches this off, and visiting every pair of
/// nodes on screen each frame to add nothing grows with their square.
pub fn apply_repulsion_forces(
    mut nodes: Query<(&Transform, &mut ExternalForce), With<NodeId>>,
    config: Res<LayoutConfig>,
) {
    if config.repulsion_strength == 0.0 {
        return;
    }

    // Each coordinate in a column of its own, and no branch in the loop over
    // the pairs, so that the compiler works out several pairs at once.
    let (mut xs, mut ys, mut zs) = (Vec::new(), Vec::new(), Vec::new());
    for (transform, _) in &nodes {
        let Vec3 { x, y, z } = transform.translation;
        xs.push(x);
        ys.push(y);
        zs.push(z);
    }
    let mut push_x = vec![0.0f32; xs.len()];
    let mut push_y = vec![0.0f32; xs.len()];
    let (strength, max_force) = (config.repulsion_strength, config.max_force);

    for a in 0..xs.len() {
        let (ax, ay, az) = (xs[a], ys[a], zs[a]);
        let (mut sum_x, mut sum_y) = (0.0f32, 0.0f32);
        let rest = a + 1..;
        for (((&bx, &by), &bz), (out_x, out_y)) in xs[rest.clone()]
            .iter()
            .zip(&ys[rest.clone()])
            .zip(&zs[rest.clone()])
            .zip(push_x[rest.clone()].iter_mut().zip(&mut push_y[rest]))
        {
            let (dx, dy, dz) = (ax - bx, ay - by, az - bz);
            let length_squared = dx * dx + dy * dy + dz * dz;
            // Coulomb's law: F = k / r², with r at least 1 so that it is never
            // divided by zero.
            let distance_squared = length_squared.max(1.0);
            // The push is `delta / length * min(k / r², max_force)`, which
            // takes this one division.
            let scale = (distance_squared * length_squared.sqrt()).recip();
            let factor = (strength * scale).min(max_force * distance_squared * scale);
            // What `normalize_or_zero` rules out: no direction to push in.
            let factor = if scale > 0.0 && scale < f32::INFINITY {
                factor
            } else {
                0.0
            };
            let (px, py) = (dx * factor, dy * factor);
            sum_x += px;
            sum_y += py;
            *out_x -= px;
            *out_y -= py;
        }
        push_x[a] += sum_x;
        push_y[a] += sum_y;
    }
    let pushes = push_x.into_iter().zip(push_y).map(|(x, y)| Vec2::new(x, y));

    // The same query in the same frame visits the nodes in the same order.
    for ((_, mut force), push) in nodes.iter_mut().zip(pushes) {
        if push != Vec2::ZERO {
            force.force += push;
        }
    }
}

/// Apply Hooke's law spring attraction forces along edges
/// F_spring = k_spring * (distance - rest_length)
pub fn apply_spring_forces(
    links: Query<&Link>,
    mut nodes: Query<(Entity, &Transform, &mut ExternalForce, &NodeId)>,
    config: Res<LayoutConfig>,
) {
    // With no strength a spring pulls on nothing, wherever its ends are.
    if config.spring_strength == 0.0 {
        return;
    }

    // Build a map of NodeId to Entity for quick lookup
    let mut id_to_entity = std::collections::HashMap::new();
    for (entity, _, _, id) in nodes.iter() {
        id_to_entity.insert(*id, entity);
    }

    // Apply spring forces for each link
    for link in links.iter() {
        let Some(&entity_a) = id_to_entity.get(&link.from) else {
            continue;
        };
        let Some(&entity_b) = id_to_entity.get(&link.to) else {
            continue;
        };

        // Get positions
        let Ok([(_, transform_a, _, _), (_, transform_b, _, _)]) =
            nodes.get_many([entity_a, entity_b])
        else {
            continue;
        };

        let pos_a = transform_a.translation;
        let pos_b = transform_b.translation;
        let delta = pos_b - pos_a;
        let distance = delta.length().max(1.0);

        // Hooke's law: F = k * (distance - rest_length)
        let displacement = distance - config.rest_length;
        let force_magnitude = config.spring_strength * displacement;
        let force_magnitude = force_magnitude.clamp(-config.max_force, config.max_force);

        let force_direction = delta.normalize_or_zero();
        let spring_force = force_direction * force_magnitude;

        // Apply forces (equal and opposite)
        if let Ok((_, _, mut force_a, _)) = nodes.get_mut(entity_a) {
            force_a.force += spring_force.truncate();
        }
        if let Ok((_, _, mut force_b, _)) = nodes.get_mut(entity_b) {
            force_b.force -= spring_force.truncate();
        }
    }
}

/// Apply velocity damping to stabilize the layout
pub fn apply_damping(mut nodes: Query<&mut Velocity, With<NodeId>>, config: Res<LayoutConfig>) {
    for mut velocity in nodes.iter_mut() {
        velocity.linear *= config.damping;
        velocity.angular *= config.damping;
    }
}

/// Installs the force-directed layout.
pub struct LayoutPlugin;

impl Plugin for LayoutPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<LayoutConfig>().add_systems(
            Update,
            (apply_repulsion_forces, apply_spring_forces, apply_damping),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;

    /// Each node is pushed by every other one, as if the pairs were visited
    /// from both ends: overlapping nodes push nothing, close ones are held to
    /// the force limit, and z counts towards the distance.
    #[test]
    fn every_node_is_pushed_by_every_other() {
        let config = LayoutConfig::default();
        let positions = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(100.0, 0.0, 0.0),
            Vec3::new(30.0, -80.0, 5.0),
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.5, 0.25, 0.0),
            Vec3::new(-400.0, 250.0, 1.0),
        ];
        let mut world = World::new();
        world.insert_resource(config.clone());
        let nodes = positions.map(|position| {
            world
                .spawn((
                    NodeId(0),
                    Transform::from_translation(position),
                    ExternalForce::default(),
                ))
                .id()
        });
        world.run_system_once(apply_repulsion_forces).unwrap();

        for (node, position) in nodes.iter().zip(positions) {
            let expected: Vec2 = positions
                .iter()
                .map(|other| {
                    let delta = position - *other;
                    let distance = delta.length().max(1.0);
                    let magnitude =
                        (config.repulsion_strength / (distance * distance)).min(config.max_force);
                    (delta.normalize_or_zero() * magnitude).truncate()
                })
                .sum();
            let force = world.get::<ExternalForce>(*node).unwrap().force;
            assert!(
                force.abs_diff_eq(expected, 1e-3),
                "{position}: pushed {force}, expected {expected}"
            );
        }
    }

    /// Two nodes 100 apart, pushed apart by the layout for one frame.
    fn pushed(config: LayoutConfig) -> (App, [Entity; 2]) {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_plugins(LayoutPlugin)
            .insert_resource(config);
        let nodes = [0.0, 100.0].map(|x| {
            app.world_mut()
                .spawn((
                    NodeId(x as u64),
                    Transform::from_xyz(x, 0.0, 0.0),
                    ExternalForce::default(),
                    Velocity::default(),
                ))
                .id()
        });
        app.update();
        (app, nodes)
    }

    /// Switched off, the layout doesn't touch a node's force, not even to add
    /// nothing to it: every node's force changing every frame is work for
    /// whatever watches it.
    #[test]
    fn with_no_strength_no_force_is_touched() {
        let (mut app, nodes) = pushed(LayoutConfig {
            repulsion_strength: 0.0,
            spring_strength: 0.0,
            ..default()
        });
        let changed = |app: &App| {
            nodes.map(|node| {
                let force = app.world().entity(node).get_ref::<ExternalForce>().unwrap();
                assert_eq!(force.force, Vec2::ZERO);
                force.last_changed()
            })
        };
        let before = changed(&app);
        app.update();
        assert_eq!(changed(&app), before);
    }
}
