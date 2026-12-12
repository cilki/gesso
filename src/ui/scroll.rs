//! Mouse-wheel scrolling for `bevy_ui` nodes.
//!
//! `bevy_ui` moves a node's children by its [`ScrollPosition`], but the only
//! thing bevy scrolls with the wheel is a `bevy_ui_widgets::ScrollArea`, which
//! keeps every scroll that reaches it. Here any node with `Overflow::scroll_*`
//! scrolls, and one that is already at its end passes the scroll on to the next
//! one out, so a table at its last row scrolls the panel it is in.
//!
//! Picking sends a [`PointerScroll`] to whatever the pointer is over, and it
//! bubbles up from there.

use bevy::input::mouse::MouseScrollUnit;
use bevy::prelude::*;

/// One wheel "line" in logical pixels, used to scale line-unit scroll deltas.
const LINE_HEIGHT: f32 = 21.0;

/// Installs wheel-driven scrolling for nodes with `Overflow::scroll_*`.
pub struct ScrollPlugin;

impl Plugin for ScrollPlugin {
    fn build(&self, app: &mut App) {
        app.add_observer(on_scroll_handler);
    }
}

/// Scroll the node a [`PointerScroll`] has bubbled up to, along each axis it
/// scrolls on and has somewhere to go. What it takes is taken out of the event,
/// which stops there once nothing is left of it.
fn on_scroll_handler(
    mut scroll: On<PointerScroll>,
    mut query: Query<(&mut ScrollPosition, &Node, &ComputedNode)>,
) {
    let Ok((mut scroll_position, node, computed)) = query.get_mut(scroll.entity) else {
        return;
    };

    let max_offset = (computed.content_size() - computed.size()) * computed.inverse_scale_factor();
    let pixels = match scroll.unit {
        MouseScrollUnit::Line => LINE_HEIGHT,
        MouseScrollUnit::Pixel => 1.0,
    };
    let delta = -Vec2::new(scroll.x, scroll.y) * pixels;

    if node.overflow.x == OverflowAxis::Scroll && delta.x != 0.0 {
        let at_limit = if delta.x > 0.0 {
            scroll_position.x >= max_offset.x
        } else {
            scroll_position.x <= 0.0
        };
        if !at_limit {
            scroll_position.x += delta.x;
            scroll.x = 0.0;
        }
    }

    if node.overflow.y == OverflowAxis::Scroll && delta.y != 0.0 {
        let at_limit = if delta.y > 0.0 {
            scroll_position.y >= max_offset.y
        } else {
            scroll_position.y <= 0.0
        };
        if !at_limit {
            scroll_position.y += delta.y;
            scroll.y = 0.0;
        }
    }

    if scroll.x == 0.0 && scroll.y == 0.0 {
        scroll.propagate(false);
    }
}

#[cfg(test)]
mod test_scroll {
    use super::*;
    use bevy::camera::NormalizedRenderTarget;
    use bevy::input::touch::TouchPhase;
    use bevy::picking::backend::HitData;
    use bevy::picking::pointer::{Location, PointerId};

    /// A node a hundred pixels high that scrolls up and down over `content`
    /// pixels of children.
    fn list(content: f32) -> impl Bundle {
        (
            Node {
                overflow: Overflow::scroll_y(),
                ..default()
            },
            ComputedNode {
                size: Vec2::splat(100.0),
                content_size: Vec2::new(100.0, content),
                ..default()
            },
        )
    }

    /// Turn the wheel `lines` with the pointer over `over`, as picking reports
    /// it: up is positive.
    fn wheel(app: &mut App, over: Entity, lines: f32) {
        let nowhere = Location {
            target: NormalizedRenderTarget::None {
                width: 0,
                height: 0,
            },
            position: Vec2::ZERO,
        };
        app.world_mut().trigger(PointerScroll {
            entity: over,
            pointer: Pointer::new(PointerId::Mouse, nowhere),
            unit: MouseScrollUnit::Line,
            x: 0.0,
            y: lines,
            hit: HitData::new(Entity::PLACEHOLDER, 0.0, None, None),
            phase: TouchPhase::Moved,
        });
    }

    #[test]
    fn a_list_at_its_end_lets_the_one_around_it_scroll() {
        let mut app = App::new();
        app.add_plugins(ScrollPlugin);
        let world = app.world_mut();
        // Picking's events bubble by a query that names `Window`, and in a
        // world where that was never registered they don't bubble at all.
        world.register_component::<Window>();
        let outer = world.spawn(list(300.0)).id();
        // Thirty pixels further down than it shows.
        let inner = world.spawn((list(130.0), ChildOf(outer))).id();
        let row = world.spawn((Node::default(), ChildOf(inner))).id();
        let scrolled = |app: &App| {
            let at = |list| app.world().get::<ScrollPosition>(list).unwrap().y;
            (at(inner), at(outer))
        };

        // Over a row of the inner list, which is the one that scrolls, a line
        // at a time.
        wheel(&mut app, row, -1.0);
        assert_eq!(scrolled(&app), (LINE_HEIGHT, 0.0));
        wheel(&mut app, row, -1.0);
        assert_eq!(scrolled(&app), (2.0 * LINE_HEIGHT, 0.0));

        // It has nowhere further to go, so the outer one does.
        wheel(&mut app, row, -1.0);
        assert_eq!(scrolled(&app), (2.0 * LINE_HEIGHT, LINE_HEIGHT));

        // And back up it is the inner one again.
        wheel(&mut app, row, 1.0);
        assert_eq!(scrolled(&app), (LINE_HEIGHT, LINE_HEIGHT));
    }
}
