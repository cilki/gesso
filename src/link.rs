//! Links: straight lines drawn between two nodes.

use crate::node::NodeId;
use bevy::prelude::*;
use std::collections::HashMap;

/// A link between two nodes, named by their [`NodeId`]s.
///
/// A link whose endpoint has no node yet is simply not drawn until one
/// appears. Give the entity a [`Visibility`] to hide it without despawning it.
#[derive(Component)]
pub struct Link {
    pub from: NodeId,
    pub to: NodeId,
    pub color: Color,
}

/// Render links as lines using Bevy's Gizmos
pub fn render_links(
    mut gizmos: Gizmos,
    link_query: Query<(&Link, Option<&Visibility>)>,
    node_query: Query<(&Transform, &NodeId)>,
) {
    // Build position lookup map once per frame - O(N) instead of O(N*M)
    let node_positions: HashMap<NodeId, Vec2> = node_query
        .iter()
        .map(|(transform, id)| (*id, transform.translation.truncate()))
        .collect();

    for (link, visibility) in link_query.iter() {
        if visibility == Some(&Visibility::Hidden) {
            continue;
        }

        // O(1) lookup instead of O(N) iteration
        let Some(&from) = node_positions.get(&link.from) else {
            continue;
        };
        let Some(&to) = node_positions.get(&link.to) else {
            continue;
        };

        gizmos.line_2d(from, to, link.color);
    }
}

/// Installs link rendering and the activity lines that travel along links.
pub struct LinkPlugin;

impl Plugin for LinkPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(PostUpdate, render_links).add_systems(
            Update,
            (
                crate::activity::update_activity_line_positions,
                crate::activity::animate_activity_lines,
            ),
        );
    }
}
