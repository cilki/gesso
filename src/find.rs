//! A box for finding an entity of the estate by name and going to it.
//!
//! `/` or Ctrl+F opens it at the top of the window. Typing lists what matches
//! ([`Graph::find`](crate::graph::Graph::find)), Up and Down move through the
//! list, and Enter or a click goes to one ([`GoTo`]): whatever it is inside is
//! opened, and the view flies to it and selects it. Escape, or clicking
//! elsewhere, closes the box.
//!
//! [`FindPlugin`] needs the [`EstatePlugin`](crate::estate::EstatePlugin) and
//! the world view. An application with its own search UI can leave it out and
//! use [`Graph::find`](crate::graph::Graph::find) and [`GoTo`] directly.

use crate::estate::{EstateGraph, GoTo};
use crate::ui::Activate;
use crate::ui::gating::{BlocksWorldInput, UiPointerState};
use crate::ui::icon::IconCache;
use crate::ui::text_input::text_input;
use crate::ui::theme::{Role, Theme, ThemedBg};
use crate::ui::widgets::{column, panel, row, text};
use crate::ui::z;
use bevy::input_focus::{FocusCause, InputFocus};
use bevy::picking::hover::Hovered;
use bevy::prelude::*;
use bevy::text::EditableText;
use bevy_ui_widgets::Button;

/// How many matches are listed at most.
const MAX_RESULTS: usize = 8;

/// How wide the box is, in logical pixels.
const BOX_WIDTH: f32 = 440.0;

/// How big a result's icon is, in logical pixels.
const ICON_PX: f32 = 24.0;

/// Installs the find box. Add after the
/// [`EstatePlugin`](crate::estate::EstatePlugin).
pub struct FindPlugin;

impl Plugin for FindPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Finding>().add_systems(
            Update,
            (open_find, read_query, steer_find, show_results)
                .chain()
                // Before the estate systems, so a key that opens the box is
                // not also taken by the world in the same frame.
                .before(crate::estate::go_to),
        );
    }
}

/// The parts of the open box.
#[derive(Clone, Copy)]
struct FindBox {
    root: Entity,
    field: Entity,
    list: Entity,
}

/// The find box's state.
#[derive(Resource, Default)]
struct Finding {
    /// The box, while it is open.
    open: Option<FindBox>,
    /// What was last looked for.
    query: String,
    /// What matches it, by graph index, best first.
    results: Vec<usize>,
    /// Which of the results Enter goes to.
    chosen: usize,
    /// The list on screen no longer shows the results.
    stale: bool,
    /// A result that was clicked, by its place in the list.
    clicked: Option<usize>,
}

/// Marks one row of the list, by its place in it.
#[derive(Component)]
struct ResultRow(usize);

/// Open the box with `/` or Ctrl+F.
fn open_find(
    mut commands: Commands,
    theme: Res<Theme>,
    keyboard: Res<ButtonInput<KeyCode>>,
    ui_pointer: Res<UiPointerState>,
    mut focus: ResMut<InputFocus>,
    mut finding: ResMut<Finding>,
) {
    if finding.open.is_some() || ui_pointer.wants_keyboard {
        return;
    }
    let ctrl = keyboard.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);
    let asked =
        keyboard.just_pressed(KeyCode::Slash) || (ctrl && keyboard.just_pressed(KeyCode::KeyF));
    if !asked {
        return;
    }

    let field = commands.spawn(text_input(&theme)).id();
    let list = commands.spawn(column(theme.metrics.space_xs)).id();
    let root = commands
        .spawn((BlocksWorldInput, GlobalZIndex(z::POPUP), panel(&theme)))
        .insert(Node {
            position_type: PositionType::Absolute,
            top: Val::Px(theme.metrics.space_lg),
            left: Val::Percent(50.0),
            margin: UiRect::left(Val::Px(-BOX_WIDTH / 2.0)),
            width: Val::Px(BOX_WIDTH),
            flex_direction: FlexDirection::Column,
            padding: UiRect::all(Val::Px(theme.metrics.space_md)),
            row_gap: Val::Px(theme.metrics.space_sm),
            border: UiRect::all(Val::Px(1.0)),
            ..default()
        })
        .add_children(&[field, list])
        .id();
    focus.set(field, FocusCause::Navigated);
    *finding = Finding {
        open: Some(FindBox { root, field, list }),
        ..default()
    };
}

/// List what matches the text in the field, whenever the text or the graph
/// changes.
fn read_query(graph: Res<EstateGraph>, fields: Query<&EditableText>, mut finding: ResMut<Finding>) {
    let Some(parts) = finding.open else {
        return;
    };
    let Ok(field) = fields.get(parts.field) else {
        return;
    };
    let query = field.value().to_string();
    if query == finding.query && !graph.is_changed() {
        return;
    }
    let mut results = graph.0.find(&query);
    results.truncate(MAX_RESULTS);
    finding.query = query;
    finding.results = results;
    finding.chosen = 0;
    finding.stale = true;
}

/// Move through the results with Up and Down, go to one with Enter or a click,
/// and close with Escape or by clicking somewhere else.
#[allow(clippy::too_many_arguments)]
fn steer_find(
    mut commands: Commands,
    keyboard: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    ui_pointer: Res<UiPointerState>,
    graph: Res<EstateGraph>,
    mut focus: ResMut<InputFocus>,
    mut going: ResMut<GoTo>,
    mut finding: ResMut<Finding>,
    hovered: Query<(&ResultRow, &Hovered), Changed<Hovered>>,
) {
    let Some(parts) = finding.open else {
        return;
    };
    let count = finding.results.len();

    for (row, hovered) in &hovered {
        if hovered.get() && finding.chosen != row.0 {
            finding.chosen = row.0;
            finding.stale = true;
        }
    }
    if count > 0 {
        if keyboard.just_pressed(KeyCode::ArrowDown) {
            finding.chosen = (finding.chosen + 1) % count;
            finding.stale = true;
        }
        if keyboard.just_pressed(KeyCode::ArrowUp) {
            finding.chosen = (finding.chosen + count - 1) % count;
            finding.stale = true;
        }
    }

    let picked = finding
        .clicked
        .take()
        .or_else(|| {
            keyboard
                .just_pressed(KeyCode::Enter)
                .then_some(finding.chosen)
        })
        .and_then(|place| finding.results.get(place).copied());
    // Clicking a field or a row takes the focus off the field; clicking
    // anything else does too, and that is leaving the box.
    let left = focus.get() != Some(parts.field)
        && !ui_pointer.over_ui_blocking
        && !mouse.pressed(MouseButton::Left);
    if picked.is_none() && !keyboard.just_pressed(KeyCode::Escape) && !left {
        return;
    }

    if let Some(index) = picked {
        going.path(graph.0.nodes[index].path.clone());
    }
    commands.entity(parts.root).despawn();
    if focus.get() == Some(parts.field) {
        focus.clear();
    }
    *finding = Finding::default();
}

/// Rebuild the list under the field when the results, or which of them is
/// chosen, have changed.
fn show_results(
    mut commands: Commands,
    theme: Res<Theme>,
    graph: Res<EstateGraph>,
    mut icons: ResMut<IconCache>,
    mut images: ResMut<Assets<Image>>,
    mut finding: ResMut<Finding>,
) {
    let Some(parts) = finding.open else {
        return;
    };
    if !finding.stale {
        return;
    }
    finding.stale = false;

    let mut list = commands.entity(parts.list);
    list.despawn_related::<Children>();
    if finding.results.is_empty() {
        if !finding.query.trim().is_empty() {
            list.with_child(text(
                &theme,
                "Nothing matches",
                theme.metrics.font_sm,
                Role::TextMuted,
            ));
        }
        return;
    }

    let rows: Vec<Entity> = finding
        .results
        .iter()
        .enumerate()
        .map(|(place, &index)| {
            let node = &graph.0.nodes[index];
            let icon = icons.get_or_rasterize(&mut images, &node.icon, ICON_PX as u32 * 2);
            let role = if place == finding.chosen {
                Role::SurfaceActive
            } else {
                Role::Panel
            };
            let mut line = row(theme.metrics.space_md);
            line.padding = UiRect::axes(
                Val::Px(theme.metrics.space_sm),
                Val::Px(theme.metrics.space_xs),
            );
            commands
                .spawn((
                    ResultRow(place),
                    Button,
                    Hovered::default(),
                    line,
                    BackgroundColor(theme.color(role)),
                    ThemedBg(role),
                    children![
                        (
                            ImageNode::new(icon),
                            Node {
                                width: Val::Px(ICON_PX),
                                height: Val::Px(ICON_PX),
                                flex_shrink: 0.0,
                                ..default()
                            },
                            Pickable::IGNORE,
                        ),
                        (
                            column(0.0),
                            Pickable::IGNORE,
                            children![
                                (
                                    text(
                                        &theme,
                                        node.name.clone(),
                                        theme.metrics.font_md,
                                        Role::Text
                                    ),
                                    Pickable::IGNORE,
                                ),
                                (
                                    text(
                                        &theme,
                                        format!("{}  {}", node.kind, node.path),
                                        theme.metrics.font_sm,
                                        Role::TextMuted,
                                    ),
                                    Pickable::IGNORE,
                                ),
                            ],
                        ),
                    ],
                ))
                .observe(move |_: On<Activate>, mut finding: ResMut<Finding>| {
                    finding.clicked = Some(place);
                })
                .id()
        })
        .collect();
    commands.entity(parts.list).add_children(&rows);
}
