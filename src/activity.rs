//! Activity lines: markers that travel from one node to another, showing that
//! something is moving between them.

use crate::node::NodeId;
use bevy::prelude::*;

/// Component for animated activity lines moving between two nodes
#[derive(Component)]
pub struct ActivityLine {
    /// Source node
    pub from: NodeId,
    /// Destination node
    pub to: NodeId,
    /// Progress along the edge (0.0 to 1.0)
    pub progress: f32,
    /// Speed of movement (units per second)
    pub speed: f32,
}

/// Update activity line positions along their edges
pub fn update_activity_line_positions(
    mut activity_query: Query<(&ActivityLine, &mut Transform)>,
    node_query: Query<(&Transform, &NodeId), Without<ActivityLine>>,
    _time: Res<Time>,
) {
    // Build map of node ids to positions
    let mut positions = std::collections::HashMap::new();
    for (transform, id) in node_query.iter() {
        positions.insert(*id, transform.translation.truncate());
    }

    // Update each activity line
    for (activity, mut transform) in activity_query.iter_mut() {
        // Get source and destination positions
        let Some(&from_pos) = positions.get(&activity.from) else {
            continue;
        };
        let Some(&to_pos) = positions.get(&activity.to) else {
            continue;
        };

        // Calculate position along the edge based on progress
        let position = from_pos.lerp(to_pos, activity.progress);
        transform.translation = position.extend(1.0); // Z=1 to render above edges
    }
}

/// Animate activity lines along their paths
pub fn animate_activity_lines(mut activity_query: Query<&mut ActivityLine>, time: Res<Time>) {
    for mut activity in activity_query.iter_mut() {
        // Update progress
        activity.progress += activity.speed * time.delta_secs();

        // Loop back to start when reaching the end
        if activity.progress >= 1.0 {
            activity.progress = 0.0;
        }
    }
}
