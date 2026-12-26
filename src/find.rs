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
use crate::input::hotkey;
use crate::ui::Activate;
use crate::ui::gating::{BlocksWorldInput, UiPointerState};
use crate::ui::icon::IconCache;
use crate::ui::text_input::text_input;
use crate::ui::theme::{Role, Theme, ThemedBg};
use crate::ui::widgets::{column, panel, row, text};
use crate::ui::z;
use bevy::input::keyboard::KeyboardInput;
use bevy::input_focus::{FocusCause, InputFocus};
use bevy::picking::hover::Hovered;
use bevy::prelude::*;
use bevy::text::EditableText;
use bevy_ui_widgets::Button;

/// How many matches are listed at most.
const MAX_RESULTS: usize = 8;

/// How wide the box is, in logical pixels, in a window with room for it.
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
    mut presses: MessageReader<KeyboardInput>,
    ui_pointer: Res<UiPointerState>,
    mut focus: ResMut<InputFocus>,
    mut finding: ResMut<Finding>,
) {
    let ctrl = keyboard.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);
    // Read whether or not the box can open: left unread, a `/` typed into a field
    // would open it once the field has gone.
    let asked = presses
        .read()
        .filter_map(hotkey)
        .filter(|&key| key == '/' || (ctrl && key == 'f'))
        .count()
        > 0;
    if !asked || finding.open.is_some() || ui_pointer.wants_keyboard {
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
            width: Val::Px(BOX_WIDTH),
            max_width: Val::Percent(96.0),
            flex_direction: FlexDirection::Column,
            padding: UiRect::all(Val::Px(theme.metrics.space_md)),
            row_gap: Val::Px(theme.metrics.space_sm),
            border: UiRect::all(Val::Px(1.0)),
            ..default()
        })
        // Back by half of however wide it came out.
        .insert(UiTransform::from_translation(Val2::percent(-50.0, 0.0)))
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
    mut moved: MessageReader<CursorMoved>,
    rows: Query<(&ResultRow, &Hovered)>,
) {
    let Some(parts) = finding.open else {
        return;
    };
    let count = finding.results.len();

    // The pointer chooses only when it moves. The list is rebuilt whenever
    // the choice or the results change, and a row spawned under a resting
    // pointer becomes hovered a frame later, which would otherwise take the
    // choice back from Up, Down and the best match of a new query.
    if moved.read().count() > 0 {
        for (row, hovered) in &rows {
            if hovered.get() && finding.chosen != row.0 {
                finding.chosen = row.0;
                finding.stale = true;
            }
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
                .any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter])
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::Graph;
    use crate::input::test_hotkey::press as key_press;
    use crate::model::Estate;
    use bevy::camera::{ComputedCameraValues, RenderTargetInfo};
    use bevy::input::InputPlugin;
    use bevy::picking::DefaultPickingPlugins;
    use bevy::text::TextPlugin;
    use bevy::ui::{UiGlobalTransform, UiPlugin};

    /// `steer_find` alone, with the box open on three results, the second row
    /// under a pointer that has stopped moving.
    fn app() -> App {
        let (graph, problems) = Graph::build(
            &Estate::from_ron(r#"Estate([Bucket(id: "a"), Bucket(id: "ab"), Bucket(id: "abc")])"#)
                .unwrap(),
        );
        assert!(problems.is_empty(), "{problems:?}");
        let results = graph.find("a");
        assert_eq!(results.len(), 3);

        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<UiPointerState>()
            .init_resource::<InputFocus>()
            .init_resource::<GoTo>()
            .insert_resource(EstateGraph::new(graph))
            .add_message::<CursorMoved>()
            .add_systems(Update, steer_find);
        let world = app.world_mut();
        let [root, field, list] = [(); 3].map(|_| world.spawn_empty().id());
        world.insert_resource(InputFocus::from_entity(field));
        world.insert_resource(Finding {
            open: Some(FindBox { root, field, list }),
            query: "a".into(),
            results,
            ..default()
        });
        world.spawn((ResultRow(0), Hovered(false)));
        world.spawn((ResultRow(1), Hovered(true)));
        world.spawn((ResultRow(2), Hovered(false)));
        app
    }

    /// `open_find` alone, with the box closed.
    fn closed() -> App {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<UiPointerState>()
            .init_resource::<InputFocus>()
            .init_resource::<Theme>()
            .init_resource::<Finding>()
            .add_message::<KeyboardInput>()
            .add_systems(Update, open_find);
        app
    }

    fn opens(app: &mut App, key_code: KeyCode, typed: &str) -> bool {
        app.world_mut().write_message(key_press(key_code, typed));
        app.update();
        app.world().resource::<Finding>().open.is_some()
    }

    #[test]
    fn the_key_that_types_a_slash_opens_the_box() {
        assert!(opens(&mut closed(), KeyCode::Slash, "/"));
        // On a German keyboard that is Shift+7, and `-` is where a US one has
        // the slash.
        assert!(opens(&mut closed(), KeyCode::Digit7, "/"));
        assert!(!opens(&mut closed(), KeyCode::Slash, "-"));

        let mut app = closed();
        assert!(!opens(&mut app, KeyCode::KeyF, "f"));
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::ControlLeft);
        assert!(opens(&mut app, KeyCode::KeyF, "f"));
    }

    #[test]
    fn a_slash_typed_into_a_field_doesnt_open_the_box_afterwards() {
        let mut app = closed();
        app.world_mut()
            .resource_mut::<UiPointerState>()
            .wants_keyboard = true;
        assert!(!opens(&mut app, KeyCode::Slash, "/"));
        app.world_mut()
            .resource_mut::<UiPointerState>()
            .wants_keyboard = false;
        app.update();
        assert!(app.world().resource::<Finding>().open.is_none());
    }

    fn chosen(app: &App) -> usize {
        app.world().resource::<Finding>().chosen
    }

    fn press(app: &mut App, key: KeyCode) {
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.reset_all();
        keys.press(key);
    }

    /// Where the box's left and right edges are once it has been opened, and laid
    /// out by bevy, in a window `width` wide.
    fn edges(width: u32) -> (f32, f32) {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            TransformPlugin,
            AssetPlugin::default(),
            InputPlugin,
            WindowPlugin {
                primary_window: None,
                ..default()
            },
            DefaultPickingPlugins,
        ))
        .init_asset::<Image>()
        .init_asset::<TextureAtlasLayout>()
        .add_plugins((TextPlugin, UiPlugin))
        .init_resource::<Theme>()
        .init_resource::<UiPointerState>()
        .init_resource::<InputFocus>()
        .init_resource::<Finding>()
        .add_systems(Update, open_find);
        app.world_mut().spawn((
            Camera2d,
            Camera {
                computed: ComputedCameraValues {
                    target_info: Some(RenderTargetInfo {
                        physical_size: UVec2::new(width, 800),
                        scale_factor: 1.0,
                    }),
                    ..default()
                },
                ..default()
            },
        ));
        assert!(opens(&mut app, KeyCode::Slash, "/"));
        app.update();

        let root = app.world().resource::<Finding>().open.unwrap().root;
        let root = app.world().entity(root);
        let middle = root.get::<UiGlobalTransform>().unwrap().translation.x;
        let half = root.get::<ComputedNode>().unwrap().size.x / 2.0;
        (middle - half, middle + half)
    }

    #[test]
    fn the_box_is_in_the_middle_of_the_window_and_never_wider_than_it() {
        assert_eq!(edges(1280), (420.0, 860.0));
        // A phone's width, with a margin on either side.
        assert_eq!(edges(400), (8.0, 392.0));
    }

    #[test]
    fn a_resting_pointer_leaves_the_choice_to_the_keys() {
        let mut app = app();
        app.update();
        assert_eq!(
            chosen(&app),
            0,
            "the best match is chosen until something moves"
        );

        press(&mut app, KeyCode::ArrowDown);
        app.update();
        press(&mut app, KeyCode::ArrowDown);
        app.update();
        assert_eq!(chosen(&app), 2);

        // The list is rebuilt after every move of the choice, and the row
        // spawned under the pointer says it is hovered again.
        let world = app.world_mut();
        let rows: Vec<Entity> = world
            .query_filtered::<Entity, With<ResultRow>>()
            .iter(world)
            .collect();
        for row in rows {
            let place = world.get::<ResultRow>(row).unwrap().0;
            world.entity_mut(row).insert(Hovered(place == 1));
        }
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .reset_all();
        app.update();
        assert_eq!(chosen(&app), 2);
    }

    #[test]
    fn a_moving_pointer_chooses_the_row_under_it() {
        let mut app = app();
        app.update();
        let window = app.world_mut().spawn_empty().id();
        app.world_mut().write_message(CursorMoved {
            window,
            position: Vec2::new(10.0, 40.0),
            delta: Some(Vec2::Y),
        });
        app.update();
        assert_eq!(chosen(&app), 1);

        press(&mut app, KeyCode::Enter);
        app.update();
        assert_eq!(app.world().resource::<GoTo>().pending(), Some("ab"));
        assert!(app.world().resource::<Finding>().open.is_none());
    }

    #[test]
    fn enter_on_the_keypad_goes_to_the_choice_too() {
        let mut app = app();
        press(&mut app, KeyCode::NumpadEnter);
        app.update();
        assert_eq!(app.world().resource::<GoTo>().pending(), Some("a"));
        assert!(app.world().resource::<Finding>().open.is_none());
    }
}
