//! Moving the selection around the estate, the way vim moves its cursor.
//!
//! | Key | Motion |
//! | --- | --- |
//! | `h` `j` `k` `l` | To the nearest node left, down, up or right |
//! | `w` `b` | To the next or previous node inside the same thing, wrapping round |
//! | Enter | Into the selected composite: open it and select what is first inside |
//! | `-` | Out of what the selection is inside: close it and select it |
//!
//! With nothing selected, any of them but `-` selects the node nearest the
//! middle of the view, and `-` closes the composite opened last and selects
//! it. A key held with Ctrl, Alt, Super or Shift is left alone, and so is
//! everything while a text field has the keyboard, or while the details of a node
//! cover a narrow window. Escape puts those away
//! ([`put_sheet_away`](crate::estate::put_sheet_away)). The keys are the ones that
//! type these characters, wherever the keyboard layout has them ([`hotkey`]).
//!
//! Anything else that offers the motions asks for one with [`MotionRequest`], as
//! [`crate::menu`] does for a touch screen.
//!
//! What a motion does is worked out by [`step`], a pure function of the graph,
//! what is on screen and what is selected; [`move_selection`] reads the keys and
//! the request, and carries the step out. Moving across what is on screen keeps
//! the zoom where it is. Going in and out goes through [`GoTo`], as finding
//! does, and flies in as close as opening by double-click does.

use crate::drag::{is_visible, select_only};
use crate::estate::{CameraFlight, EstateGraph, EstateNode, GoTo, Opened};
use crate::estate_layout::Slot;
use crate::graph::Graph;
use crate::input::hotkey;
use crate::node::{Selected, WorldView};
use crate::ui::gating::UiPointerState;
use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::prelude::*;

/// A way of moving the selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    Left,
    Down,
    Up,
    Right,
    /// The next node inside the same thing, in the order the estate lists them.
    Next,
    /// The previous node inside the same thing.
    Previous,
    /// Into the selected composite.
    In,
    /// Out of what the selection is inside.
    Out,
}

impl Motion {
    /// The motion a key press stands for.
    pub fn of_key(press: &KeyboardInput) -> Option<Self> {
        if press.logical_key == Key::Enter {
            return (press.state.is_pressed() && !press.repeat).then_some(Self::In);
        }
        Some(match hotkey(press)? {
            'h' => Self::Left,
            'j' => Self::Down,
            'k' => Self::Up,
            'l' => Self::Right,
            'w' => Self::Next,
            'b' => Self::Previous,
            '-' => Self::Out,
            _ => return None,
        })
    }

    /// What the key for the motion is called.
    pub fn key_name(self) -> &'static str {
        match self {
            Self::Left => "h",
            Self::Down => "j",
            Self::Up => "k",
            Self::Right => "l",
            Self::Next => "w",
            Self::Previous => "b",
            Self::In => "Enter",
            Self::Out => "-",
        }
    }

    /// Which way across the world a motion goes, for the four that do.
    fn direction(self) -> Option<Vec2> {
        match self {
            Self::Left => Some(Vec2::NEG_X),
            Self::Down => Some(Vec2::NEG_Y),
            Self::Up => Some(Vec2::Y),
            Self::Right => Some(Vec2::X),
            _ => None,
        }
    }
}

/// A motion asked for by something other than a key. [`move_selection`] makes
/// it on its next run, and clears this again.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct MotionRequest(pub Option<Motion>);

/// What a motion comes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Select the node at this path, which is on screen.
    Select(String),
    /// Go to the node at this path, which isn't on screen yet: see [`GoTo`].
    GoTo(String),
    /// Close the composite at this path, and go to it.
    Close(String),
}

/// Where `motion` takes the selection.
///
/// `on_screen` is every node that can be selected, with where it is, in the
/// order ties are settled in. `from` is the selected node, if one of those is
/// selected, and `center` is the middle of the view.
pub fn step(
    graph: &Graph,
    opened: &Opened,
    on_screen: &[(&str, Vec2)],
    from: Option<&str>,
    center: Vec2,
    motion: Motion,
) -> Option<Step> {
    let at = |path: &str| {
        on_screen
            .iter()
            .find(|(there, _)| *there == path)
            .map(|(_, position)| *position)
    };
    let Some((from, position)) = from.and_then(|from| Some((from, at(from)?))) else {
        return match motion {
            Motion::Out => opened.paths().last().cloned().map(Step::Close),
            _ => nearest(center, on_screen.iter().copied()).map(|path| Step::Select(path.into())),
        };
    };

    if let Some(direction) = motion.direction() {
        let toward = on_screen.iter().filter(|(path, there)| {
            let offset = *there - position;
            let along = offset.dot(direction);
            *path != from && along > 0.0 && along >= offset.perp_dot(direction).abs()
        });
        return nearest(position, toward.copied()).map(|path| Step::Select(path.into()));
    }

    let node = graph.node(from)?;
    match motion {
        Motion::Next | Motion::Previous => {
            let siblings: Vec<&str> = match node.parent {
                Some(parent) => graph.nodes[parent]
                    .children
                    .iter()
                    .map(|&child| graph.nodes[child].path.as_str())
                    .collect(),
                None => graph
                    .nodes
                    .iter()
                    .filter(|node| node.parent.is_none())
                    .map(|node| node.path.as_str())
                    .collect(),
            };
            // An open sibling is a terrain, with nothing to select.
            let siblings: Vec<&str> = siblings
                .into_iter()
                .filter(|path| at(path).is_some())
                .collect();
            let here = siblings.iter().position(|path| *path == from)?;
            let count = siblings.len();
            let there = if motion == Motion::Next {
                (here + 1) % count
            } else {
                (here + count - 1) % count
            };
            (there != here).then(|| Step::Select(siblings[there].into()))
        }
        Motion::In => {
            let first = *node.children.first()?;
            Some(Step::GoTo(graph.nodes[first].path.clone()))
        }
        Motion::Out => Some(Step::Close(graph.nodes[node.parent?].path.clone())),
        _ => None,
    }
}

/// The path in `candidates` nearest `to`, the first of them on a tie.
fn nearest<'a>(to: Vec2, candidates: impl Iterator<Item = (&'a str, Vec2)>) -> Option<&'a str> {
    candidates
        .map(|(path, position)| (path, position.distance_squared(to)))
        .min_by(|(_, a), (_, b)| a.total_cmp(b))
        .map(|(path, _)| path)
}

/// Move the selection by the [`MotionRequest`], or with the keys in the table at
/// the top of this module.
#[allow(clippy::too_many_arguments)]
pub fn move_selection(
    mut commands: Commands,
    mut request: ResMut<MotionRequest>,
    ui_pointer: Res<UiPointerState>,
    keyboard: Res<ButtonInput<KeyCode>>,
    mut presses: MessageReader<KeyboardInput>,
    graph: Res<EstateGraph>,
    mut opened: ResMut<Opened>,
    mut going: ResMut<GoTo>,
    mut flight: ResMut<CameraFlight>,
    view: Query<(&Transform, &Projection), With<WorldView>>,
    selected: Query<Entity, With<Selected>>,
    nodes: Query<(Entity, &EstateNode, &Slot, Option<&Visibility>)>,
) {
    // Read whether or not they are wanted: left unread, a key typed into a field
    // would be a motion once the field has gone.
    let pressed = presses.read().filter_map(Motion::of_key).last();
    let keys_are_taken = ui_pointer.wants_keyboard
        || keyboard.any_pressed([
            KeyCode::ControlLeft,
            KeyCode::ControlRight,
            KeyCode::AltLeft,
            KeyCode::AltRight,
            KeyCode::SuperLeft,
            KeyCode::SuperRight,
            KeyCode::ShiftLeft,
            KeyCode::ShiftRight,
        ]);
    let Some(motion) = request
        .0
        .take()
        .or_else(|| pressed.filter(|_| !keys_are_taken))
    else {
        return;
    };

    let mut on_screen: Vec<(Entity, &str, Vec2)> = nodes
        .iter()
        .filter(|(_, _, _, visibility)| is_visible(*visibility))
        .map(|(entity, node, slot, _)| (entity, node.path.as_str(), slot.0))
        .collect();
    // The order ties are settled in, whatever order the world keeps them in.
    on_screen.sort_by(|a, b| a.1.cmp(b.1));
    // With more than one selected, the first of them is where a motion starts.
    let from = on_screen
        .iter()
        .find(|(entity, _, _)| selected.contains(*entity))
        .map(|(_, path, _)| *path);
    let (center, scale) = match view.single() {
        Ok((transform, Projection::Orthographic(ortho))) => {
            (transform.translation.truncate(), ortho.scale)
        }
        Ok((transform, _)) => (transform.translation.truncate(), 1.0),
        Err(_) => (Vec2::ZERO, 1.0),
    };
    let positions: Vec<(&str, Vec2)> = on_screen
        .iter()
        .map(|(_, path, position)| (*path, *position))
        .collect();

    match step(&graph.0, &opened, &positions, from, center, motion) {
        Some(Step::Select(path)) => {
            let Some(&(entity, _, position)) =
                on_screen.iter().find(|(_, there, _)| *there == path)
            else {
                return;
            };
            select_only(&mut commands, &selected, Some(entity));
            flight.to(position, scale);
        }
        Some(Step::GoTo(path)) => going.path(path),
        Some(Step::Close(path)) => {
            opened.close(&path);
            going.path(path);
        }
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Estate;

    /// Three hosts, and a repository with two components inside it.
    const ESTATE: &str = r#"Estate([
        Host(id: "a"),
        Host(id: "b"),
        Repository(id: "net", components: [Component(id: "x"), Component(id: "y")]),
        Host(id: "c"),
    ])"#;

    fn graph() -> Graph {
        let (graph, problems) = Graph::build(&Estate::from_ron(ESTATE).unwrap());
        assert!(problems.is_empty(), "{problems:?}");
        graph
    }

    /// `a` top left, `b` top right, `net` bottom left, `c` bottom right.
    const SQUARE: [(&str, Vec2); 4] = [
        ("a", Vec2::new(0.0, 100.0)),
        ("b", Vec2::new(100.0, 100.0)),
        ("c", Vec2::new(100.0, 0.0)),
        ("net", Vec2::new(0.0, 0.0)),
    ];

    fn from(from: &str, motion: Motion) -> Option<Step> {
        step(
            &graph(),
            &Opened::default(),
            &SQUARE,
            Some(from),
            Vec2::ZERO,
            motion,
        )
    }

    fn select(path: &str) -> Option<Step> {
        Some(Step::Select(path.into()))
    }

    #[test]
    fn hjkl_go_to_the_nearest_node_that_way() {
        assert_eq!(from("a", Motion::Right), select("b"));
        assert_eq!(from("a", Motion::Down), select("net"));
        assert_eq!(from("c", Motion::Up), select("b"));
        assert_eq!(from("c", Motion::Left), select("net"));
        // Nothing is further that way.
        assert_eq!(from("a", Motion::Up), None);
        assert_eq!(from("b", Motion::Right), None);
    }

    #[test]
    fn a_node_off_to_the_side_is_further_than_one_straight_ahead() {
        let on_screen = [
            ("a", Vec2::ZERO),
            // Nearer, but more across than along.
            ("b", Vec2::new(40.0, 60.0)),
            ("c", Vec2::new(100.0, 10.0)),
        ];
        let step = step(
            &graph(),
            &Opened::default(),
            &on_screen,
            Some("a"),
            Vec2::ZERO,
            Motion::Right,
        );
        assert_eq!(step, select("c"));
    }

    #[test]
    fn w_and_b_step_through_what_shares_a_parent_and_wrap() {
        assert_eq!(from("a", Motion::Next), select("b"));
        assert_eq!(from("b", Motion::Next), select("net"));
        assert_eq!(from("c", Motion::Next), select("a"));
        assert_eq!(from("a", Motion::Previous), select("c"));
    }

    #[test]
    fn w_skips_an_open_sibling() {
        let graph = graph();
        let mut opened = Opened::default();
        assert!(opened.open(&graph, "net"));
        // "net" is a terrain now, with "x" and "y" on screen in its place.
        let on_screen = [
            ("a", Vec2::ZERO),
            ("b", Vec2::X),
            ("c", Vec2::Y),
            ("net/x", Vec2::NEG_X),
            ("net/y", Vec2::NEG_Y),
        ];
        let step = |from, motion| step(&graph, &opened, &on_screen, Some(from), Vec2::ZERO, motion);
        assert_eq!(step("b", Motion::Next), select("c"));
        // Inside, the siblings are the network's.
        assert_eq!(step("net/y", Motion::Next), select("net/x"));
    }

    #[test]
    fn enter_goes_into_a_composite_and_minus_comes_back_out() {
        assert_eq!(from("net", Motion::In), Some(Step::GoTo("net/x".into())));
        // A host has nothing inside, and nothing is outside the top level.
        assert_eq!(from("a", Motion::In), None);
        assert_eq!(from("a", Motion::Out), None);

        let graph = graph();
        let mut opened = Opened::default();
        assert!(opened.open(&graph, "net"));
        let on_screen = [("net/x", Vec2::ZERO)];
        assert_eq!(
            step(
                &graph,
                &opened,
                &on_screen,
                Some("net/x"),
                Vec2::ZERO,
                Motion::Out
            ),
            Some(Step::Close("net".into()))
        );
    }

    #[test]
    fn with_nothing_selected_a_motion_starts_from_the_middle_of_the_view() {
        let graph = graph();
        let step = |opened: &Opened, motion| {
            step(&graph, opened, &SQUARE, None, Vec2::new(90.0, 80.0), motion)
        };
        assert_eq!(step(&Opened::default(), Motion::Left), select("b"));
        assert_eq!(step(&Opened::default(), Motion::In), select("b"));
        // Minus closes the last one opened.
        assert_eq!(step(&Opened::default(), Motion::Out), None);
        let mut opened = Opened::default();
        assert!(opened.open(&graph, "net"));
        assert_eq!(step(&opened, Motion::Out), Some(Step::Close("net".into())));
    }
}
