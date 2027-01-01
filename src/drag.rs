use crate::node::{NodeHitbox, Selected, WorldView};
use crate::node_panel::{NodePanelUi, PanelState};
use crate::ui::gating::UiPointerState;
use bevy::prelude::*;
use bevy::ui::UiGlobalTransform;
use bevy::window::{PrimaryWindow, WindowEvent};
use bevy_rapier2d::prelude::*;

/// Make `entity` the whole selection, or clear the selection with `None`.
pub fn select_only(
    commands: &mut Commands,
    selected: &Query<Entity, With<Selected>>,
    entity: Option<Entity>,
) {
    for other in selected {
        if Some(other) != entity {
            commands.entity(other).try_remove::<Selected>();
        }
    }
    if let Some(entity) = entity {
        commands.entity(entity).try_insert(Selected);
    }
}

/// On the node being dragged, for as long as the left button is down.
///
/// The drag lives on the node rather than in a resource, so a node despawned
/// mid-drag takes its drag with it.
#[derive(Component, Default)]
pub struct Dragging {
    /// Where the node was grabbed, relative to its centre.
    pub offset: Vec2,
    /// Where the press was on screen, to tell a drag from a click by.
    pub origin: Vec2,
    /// Whether the pointer has gone further than [`CLICK_SLOP`] from
    /// `origin`. Until it has, the press may still be a click, and the node
    /// is left where it is: clicking a node to select it doesn't move it.
    pub moved: bool,
}

/// Whether a node with this visibility should respond to the pointer.
pub fn is_visible(visibility: Option<&Visibility>) -> bool {
    visibility != Some(&Visibility::Hidden)
}

/// Everything in the world a click can land on.
pub(crate) type Clickable<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Transform,
        &'static NodeHitbox,
        Option<&'static Visibility>,
    ),
>;

/// The visible node whose hitbox `world_position` is inside, nearest one first.
///
/// Hidden nodes are skipped: a filter that hides nodes leaves them in the
/// world, and clicking where one used to be shouldn't select or drag it.
fn node_at(world_position: Vec2, nodes: &Clickable) -> Option<Entity> {
    nodes
        .iter()
        .filter(|(.., visibility)| is_visible(*visibility))
        .filter_map(|(entity, transform, hitbox, _)| {
            let distance = world_position.distance(transform.translation.truncate());
            (distance <= hitbox.radius).then_some((entity, distance))
        })
        .min_by(|(_, a), (_, b)| a.total_cmp(b))
        .map(|(entity, _)| entity)
}

/// The node cards on the window, each with the node it is under.
pub(crate) type Cards<'w, 's> = Query<
    'w,
    's,
    (
        &'static NodePanelUi,
        &'static ComputedNode,
        &'static UiGlobalTransform,
        &'static InheritedVisibility,
    ),
>;

/// The node whose collapsed card is under `cursor`, in physical pixels.
///
/// A card is a label rather than a control, and lets the pointer through to
/// the world, but it names its node: a click on it means the node, not the
/// empty space behind it.
fn card_node(cursor: Vec2, cards: &Cards) -> Option<Entity> {
    cards
        .iter()
        .find(|(panel, computed, at, visible)| {
            matches!(panel.state, PanelState::Collapsed(_))
                && visible.get()
                && computed.contains_point(**at, cursor)
        })
        .map(|(panel, ..)| panel.node)
}

/// The node drawn at `at`, in logical pixels of `window`, or whose collapsed
/// card is. A node drawn over a card is the one that is there.
pub(crate) fn node_under(
    at: Vec2,
    window: &Window,
    cameras: &Query<(&Camera, &GlobalTransform), With<WorldView>>,
    nodes: &Clickable,
    cards: &Cards,
) -> Option<Entity> {
    world_position(at, cameras)
        .and_then(|at| node_at(at, nodes))
        .or_else(|| {
            card_node(at * window.scale_factor(), cards).filter(|&node| nodes.contains(node))
        })
}

/// Where `at`, in logical pixels of the window, is in world space.
fn world_position(
    at: Vec2,
    cameras: &Query<(&Camera, &GlobalTransform), With<WorldView>>,
) -> Option<Vec2> {
    let (camera, camera_transform) = cameras.single().ok()?;
    camera.viewport_to_world_2d(camera_transform, at).ok()
}

/// Where the cursor is in world space, if it's over the window.
pub fn cursor_world_position(
    windows: &Query<&Window, With<PrimaryWindow>>,
    cameras: &Query<(&Camera, &GlobalTransform), With<WorldView>>,
) -> Option<Vec2> {
    world_position(windows.single().ok()?.cursor_position()?, cameras)
}

/// How far the pointer may travel between press and release and still count as a
/// click rather than a drag, in logical pixels.
const CLICK_SLOP: f32 = 4.0;

/// A press that hasn't come up yet, and what was under it.
pub struct PendingPress {
    /// Screen position of the press, to measure travel against.
    origin: Vec2,
    /// The node under the press, if any.
    node: Option<Entity>,
}

/// Whether the pointer travelled far enough between `origin` and `cursor` to
/// count as a drag rather than a click.
pub(crate) fn is_drag(origin: Vec2, cursor: Vec2) -> bool {
    cursor.distance(origin) > CLICK_SLOP
}

/// Where the pointer was when the left button went down, and when it came up,
/// if it did either this frame.
///
/// A window only says where the pointer is by the end of the frame, and a hand
/// clicking its way through the view is often on to the next thing by then. Its
/// events come in the order they happened. `before` is where the pointer was
/// when the frame began.
fn press_and_release<'a>(
    before: Option<Vec2>,
    events: impl Iterator<Item = &'a WindowEvent>,
) -> (Option<Vec2>, Option<Vec2>) {
    let mut at = before;
    let (mut press, mut release) = (None, None);
    for event in events {
        match event {
            WindowEvent::CursorMoved(moved) => at = Some(moved.position),
            WindowEvent::CursorLeft(_) => at = None,
            WindowEvent::MouseButtonInput(input) if input.button == MouseButton::Left => {
                if input.state.is_pressed() {
                    press = at;
                } else {
                    release = at;
                }
            }
            _ => {}
        }
    }
    (press, release)
}

/// Grab a node on press, let go of it on release, and select on click
/// (single-click to select, Ctrl-click to multi-select).
///
/// A press on a node, or on its collapsed card, puts [`Dragging`] on it, for
/// [`update_node_drag`] to move it by; the release takes it off again.
///
/// Selection is decided on *release*, and only when the pointer stayed within
/// [`CLICK_SLOP`] of where it went down. Deciding on press would mean grabbing a
/// node to move it also selected it — which now expands its panel and opens
/// whatever stream that panel shows, so dragging a node would start a shell
/// session. Releasing after a drag leaves the selection exactly as it was, which
/// also stops a camera pan from clearing it.
#[allow(clippy::too_many_arguments)]
pub fn handle_node_press(
    ui_pointer: Res<UiPointerState>,
    mouse_button: Res<ButtonInput<MouseButton>>,
    keyboard: Res<ButtonInput<KeyCode>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    camera_query: Query<(&Camera, &GlobalTransform), With<WorldView>>,
    mut commands: Commands,
    node_query: Clickable,
    cards: Cards,
    selected: Query<Entity, With<Selected>>,
    dragged: Query<Entity, With<Dragging>>,
    mut events: MessageReader<WindowEvent>,
    mut last_cursor: Local<Option<Vec2>>,
    mut pending: Local<Option<PendingPress>>,
) {
    let window = windows.single().ok();
    let cursor = window.and_then(Window::cursor_position);
    let before = std::mem::replace(&mut *last_cursor, cursor);
    let (pressed_at, released_at) = press_and_release(before, events.read());

    if mouse_button.just_pressed(MouseButton::Left) {
        // A press that starts over blocking UI belongs to that UI, so nothing is
        // recorded and the release below finds nothing to do.
        *pending = None;
        if !ui_pointer.over_ui_blocking
            && let Some(origin) = pressed_at.or(cursor)
        {
            // Hit-tested now rather than on release: if this turns out to be a
            // drag, the node will have moved out from under the pointer.
            let node = window
                .and_then(|window| node_under(origin, window, &camera_query, &node_query, &cards));
            // A quick click can be over within the frame it started in. There is
            // no drag then, and the release below couldn't end one: it doesn't
            // see what is inserted here until the next frame.
            if mouse_button.pressed(MouseButton::Left)
                && let (Some(entity), Some(at)) = (node, world_position(origin, &camera_query))
                && let Ok((_, transform, _, _)) = node_query.get(entity)
            {
                commands.entity(entity).insert(Dragging {
                    offset: at - transform.translation.truncate(),
                    origin,
                    moved: false,
                });
            }
            *pending = Some(PendingPress { origin, node });
        }
    }

    if !mouse_button.just_released(MouseButton::Left) {
        return;
    }
    for entity in &dragged {
        commands.entity(entity).remove::<Dragging>();
    }
    let Some(press) = pending.take() else {
        return;
    };
    // No cursor to compare against (it left the window): treat it as a drag and
    // leave the selection alone rather than guessing.
    let Some(release) = released_at.or(cursor) else {
        return;
    };
    if is_drag(press.origin, release) {
        return;
    }
    let clicked_node = press.node;

    // Check if Ctrl/Command is pressed for multi-selection
    let ctrl_pressed = keyboard.pressed(KeyCode::ControlLeft)
        || keyboard.pressed(KeyCode::ControlRight)
        || keyboard.pressed(KeyCode::SuperLeft)  // Command on Mac
        || keyboard.pressed(KeyCode::SuperRight);

    match clicked_node {
        // Multi-select mode: toggle selection
        Some(entity) if ctrl_pressed => {
            if selected.contains(entity) {
                commands.entity(entity).remove::<Selected>();
            } else {
                commands.entity(entity).insert(Selected);
            }
        }
        // Ctrl-click on empty space leaves the selection alone.
        None if ctrl_pressed => {}
        // Replace the selection with the clicked node, or clear it.
        _ => select_only(&mut commands, &selected, clicked_node),
    }
}

/// Whether a press that went down at `origin` has become a drag, now that the
/// pointer is at `cursor`. Once it has, it stays one.
fn drag_started(dragging: &mut Dragging, cursor: Vec2) -> bool {
    dragging.moved |= is_drag(dragging.origin, cursor);
    dragging.moved
}

/// Update the position of the dragged node to follow the mouse, once the
/// press has gone far enough to be a drag rather than a click.
pub fn update_node_drag(
    windows: Query<&Window, With<PrimaryWindow>>,
    camera_query: Query<(&Camera, &GlobalTransform), With<WorldView>>,
    mut nodes: Query<(&mut Dragging, &mut Transform, &mut Velocity)>,
) {
    let Some(cursor) = windows.single().ok().and_then(Window::cursor_position) else {
        return;
    };
    let Some(at) = world_position(cursor, &camera_query) else {
        return;
    };

    for (mut dragging, mut transform, mut velocity) in &mut nodes {
        // Zero out velocity while dragging to prevent physics interference
        velocity.linear = Vec2::ZERO;
        velocity.angular = 0.0;

        if !drag_started(&mut dragging, cursor) {
            continue;
        }
        let target_position = at - dragging.offset;
        transform.translation.x = target_position.x;
        transform.translation.y = target_position.y;
    }
}

/// Disable physics forces on dragged nodes
pub fn disable_forces_while_dragging(mut nodes: Query<&mut ExternalForce, With<Dragging>>) {
    for mut force in nodes.iter_mut() {
        force.force = Vec2::ZERO;
        force.torque = 0.0;
    }
}

#[cfg(test)]
pub(crate) mod test_drag {
    use super::*;
    use bevy::camera::{ComputedCameraValues, RenderTargetInfo};
    use bevy::window::WindowResolution;

    /// Spawn an 800×600 window, and a camera on the origin at a scale of 1.
    /// Returns the window.
    pub(crate) fn spawn_view(world: &mut World) -> Entity {
        let window = world
            .spawn((
                Window {
                    resolution: WindowResolution::new(800, 600),
                    ..default()
                },
                PrimaryWindow,
            ))
            .id();
        world.spawn((
            WorldView,
            Camera {
                computed: ComputedCameraValues {
                    // What an orthographic projection of the window at a
                    // scale of 1 comes to, near enough for x and y.
                    clip_from_view: Mat4::from_scale(Vec3::new(
                        1.0 / 400.0,
                        1.0 / 300.0,
                        1.0 / 1000.0,
                    )),
                    target_info: Some(RenderTargetInfo {
                        physical_size: UVec2::new(800, 600),
                        scale_factor: 1.0,
                    }),
                    ..default()
                },
                ..default()
            },
            GlobalTransform::IDENTITY,
        ));
        window
    }

    /// Selection and dragging alone, in the view of [`spawn_view`], and a node
    /// on the origin with a hitbox 50 across.
    fn app() -> (App, Entity, Entity) {
        let mut app = App::new();
        app.init_resource::<UiPointerState>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<ButtonInput<KeyCode>>()
            .add_message::<WindowEvent>()
            .add_systems(Update, (handle_node_press, update_node_drag).chain());
        let world = app.world_mut();
        let window = spawn_view(world);
        let node = world
            .spawn((
                Transform::default(),
                NodeHitbox { radius: 50.0 },
                Velocity::zero(),
            ))
            .id();
        (app, window, node)
    }

    /// Put the pointer `at` a point of the window, in pixels from its middle,
    /// down positive.
    fn point(app: &mut App, window: Entity, at: Vec2) {
        app.world_mut()
            .get_mut::<Window>(window)
            .unwrap()
            .set_cursor_position(Some(Vec2::new(400.0, 300.0) + at));
        app.update();
    }

    fn left_button(app: &mut App, down: bool) {
        let mut buttons = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
        if down {
            buttons.press(MouseButton::Left);
        } else {
            buttons.release(MouseButton::Left);
        }
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .clear();
    }

    /// Press and let go of the left button between two frames.
    fn quick_click(app: &mut App) {
        let mut buttons = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
        buttons.press(MouseButton::Left);
        buttons.release(MouseButton::Left);
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .clear();
    }

    fn state(app: &App, node: Entity) -> (Vec2, bool, bool) {
        let node = app.world().entity(node);
        (
            node.get::<Transform>()
                .unwrap()
                .translation
                .truncate()
                .round(),
            node.contains::<Selected>(),
            node.contains::<Dragging>(),
        )
    }

    #[test]
    fn a_click_selects_without_moving_and_a_drag_moves_without_selecting() {
        let (mut app, window, node) = app();
        // Off-centre on the node, with a shaky hand: a click.
        point(&mut app, window, Vec2::new(10.0, 0.0));
        left_button(&mut app, true);
        assert_eq!(state(&app, node), (Vec2::ZERO, false, true));
        point(&mut app, window, Vec2::new(12.0, 2.0));
        assert_eq!(state(&app, node), (Vec2::ZERO, false, true));
        left_button(&mut app, false);
        assert_eq!(state(&app, node), (Vec2::ZERO, true, false));

        // Clicking away from it lets it go.
        point(&mut app, window, Vec2::new(200.0, 0.0));
        left_button(&mut app, true);
        left_button(&mut app, false);
        assert_eq!(state(&app, node), (Vec2::ZERO, false, false));

        // Grabbed off-centre and taken right and up, it keeps where it was held.
        point(&mut app, window, Vec2::new(10.0, 0.0));
        left_button(&mut app, true);
        point(&mut app, window, Vec2::new(110.0, -50.0));
        assert_eq!(state(&app, node), (Vec2::new(100.0, 50.0), false, true));
        left_button(&mut app, false);
        assert_eq!(state(&app, node), (Vec2::new(100.0, 50.0), false, false));

        // Pressed over blocking UI, it isn't grabbed at all.
        point(&mut app, window, Vec2::new(110.0, -50.0));
        app.world_mut()
            .resource_mut::<UiPointerState>()
            .over_ui_blocking = true;
        left_button(&mut app, true);
        assert_eq!(state(&app, node), (Vec2::new(100.0, 50.0), false, false));
        left_button(&mut app, false);
        assert_eq!(state(&app, node), (Vec2::new(100.0, 50.0), false, false));
    }

    #[test]
    fn a_click_within_one_frame_selects_and_doesnt_hold_on_to_the_node() {
        let (mut app, window, node) = app();
        point(&mut app, window, Vec2::new(10.0, 0.0));
        quick_click(&mut app);
        assert_eq!(state(&app, node), (Vec2::ZERO, true, false));
        // The pointer goes on its way, and the node stays.
        point(&mut app, window, Vec2::new(200.0, 0.0));
        assert_eq!(state(&app, node), (Vec2::ZERO, true, false));
    }

    /// Press the left button or let go of it, and have the pointer `at` another
    /// point of the window before the frame is over.
    fn left_button_then_on_to(app: &mut App, window: Entity, down: bool, at: Vec2) {
        use bevy::input::ButtonState;
        use bevy::input::mouse::MouseButtonInput;
        use bevy::window::CursorMoved;

        let state = if down {
            ButtonState::Pressed
        } else {
            ButtonState::Released
        };
        let world = app.world_mut();
        world.write_message(WindowEvent::from(MouseButtonInput {
            button: MouseButton::Left,
            state,
            window,
        }));
        let position = Vec2::new(400.0, 300.0) + at;
        world.write_message(WindowEvent::from(CursorMoved {
            window,
            position,
            delta: None,
        }));
        world
            .get_mut::<Window>(window)
            .unwrap()
            .set_cursor_position(Some(position));
        left_button(app, down);
    }

    #[test]
    fn a_press_and_a_release_are_where_the_pointer_was_not_where_it_went_next() {
        let (mut app, window, node) = app();
        // Gone from the node in the frame the button came up in: still a click.
        point(&mut app, window, Vec2::new(10.0, 0.0));
        left_button(&mut app, true);
        left_button_then_on_to(&mut app, window, false, Vec2::new(200.0, 0.0));
        assert_eq!(state(&app, node), (Vec2::ZERO, true, false));

        // Gone from it in the frame the button went down in: it comes along.
        point(&mut app, window, Vec2::new(10.0, 0.0));
        left_button_then_on_to(&mut app, window, true, Vec2::new(110.0, 0.0));
        assert_eq!(state(&app, node), (Vec2::new(100.0, 0.0), true, true));
        // It stays where it was last held, and letting go isn't a click.
        left_button_then_on_to(&mut app, window, false, Vec2::new(300.0, 0.0));
        assert_eq!(state(&app, node), (Vec2::new(100.0, 0.0), true, false));
    }

    /// Hang a card `size` across with its middle `at` a point of the window,
    /// in pixels from its middle, under `node`.
    pub(crate) fn card(
        app: &mut App,
        node: Entity,
        at: Vec2,
        size: Vec2,
        state: PanelState,
    ) -> Entity {
        use crate::ui::node_panel::PanelTarget;
        app.world_mut()
            .spawn((
                NodePanelUi {
                    node,
                    target: PanelTarget {
                        node: None,
                        sub: None,
                    },
                    state,
                    key: String::new(),
                    built_by: None,
                },
                ComputedNode { size, ..default() },
                UiGlobalTransform::from_translation(Vec2::new(400.0, 300.0) + at),
                InheritedVisibility::VISIBLE,
            ))
            .id()
    }

    fn click(app: &mut App, window: Entity, at: Vec2) {
        point(app, window, at);
        left_button(app, true);
        left_button(app, false);
    }

    #[test]
    fn a_click_is_on_the_nearest_node_that_is_shown() {
        let (mut app, window, node) = app();
        let other = app
            .world_mut()
            .spawn((
                Transform::from_xyz(60.0, 0.0, 0.0),
                NodeHitbox { radius: 50.0 },
            ))
            .id();
        // Inside both, and nearer to the second.
        click(&mut app, window, Vec2::new(40.0, 0.0));
        assert!(state(&app, other).1 && !state(&app, node).1);

        app.world_mut().entity_mut(other).insert(Visibility::Hidden);
        click(&mut app, window, Vec2::new(40.0, 0.0));
        assert!(state(&app, node).1 && !state(&app, other).1);
    }

    #[test]
    fn a_click_on_a_nodes_card_is_a_click_on_the_node() {
        use crate::ui::node_panel::Verbosity;

        let (mut app, window, node) = app();
        let collapsed = PanelState::Collapsed(Verbosity::Normal);
        card(
            &mut app,
            node,
            Vec2::new(0.0, 80.0),
            Vec2::new(90.0, 40.0),
            collapsed,
        );
        // A second node, with its card hung over the first one.
        let other = app
            .world_mut()
            .spawn((
                Transform::from_xyz(300.0, 0.0, 0.0),
                NodeHitbox { radius: 50.0 },
                Velocity::zero(),
            ))
            .id();
        card(
            &mut app,
            other,
            Vec2::new(0.0, 10.0),
            Vec2::new(90.0, 40.0),
            collapsed,
        );

        // On the card, well clear of the node's hitbox: the node is selected.
        click(&mut app, window, Vec2::new(30.0, 90.0));
        assert_eq!(state(&app, node), (Vec2::ZERO, true, false));
        // Just past its edge is empty space, which clears it.
        click(&mut app, window, Vec2::new(50.0, 90.0));
        assert_eq!(state(&app, node), (Vec2::ZERO, false, false));

        // A node drawn under the pointer comes before a card over it.
        click(&mut app, window, Vec2::new(0.0, 10.0));
        assert_eq!(state(&app, node), (Vec2::ZERO, true, false));
        assert_eq!(state(&app, other), (Vec2::new(300.0, 0.0), false, false));

        // Grabbed by its card, the node is dragged.
        point(&mut app, window, Vec2::new(0.0, 90.0));
        left_button(&mut app, true);
        point(&mut app, window, Vec2::new(100.0, 90.0));
        assert_eq!(state(&app, node), (Vec2::new(100.0, 0.0), true, true));
        left_button(&mut app, false);

        // A card that isn't drawn, or a panel that is open, isn't a card.
        let hidden = card(
            &mut app,
            node,
            Vec2::new(-200.0, 200.0),
            Vec2::splat(40.0),
            collapsed,
        );
        app.world_mut()
            .entity_mut(hidden)
            .insert(InheritedVisibility::HIDDEN);
        click(&mut app, window, Vec2::new(-200.0, 200.0));
        assert!(!state(&app, node).1);
        card(
            &mut app,
            node,
            Vec2::new(200.0, 200.0),
            Vec2::splat(40.0),
            PanelState::Expanded,
        );
        click(&mut app, window, Vec2::new(200.0, 200.0));
        assert!(!state(&app, node).1);
    }

    #[test]
    fn a_press_moves_its_node_only_once_it_is_a_drag() {
        let mut dragging = Dragging {
            origin: Vec2::new(100.0, 100.0),
            ..default()
        };
        // A click, shaky or not, leaves the node alone.
        assert!(!drag_started(&mut dragging, Vec2::new(100.0, 100.0)));
        assert!(!drag_started(&mut dragging, Vec2::new(102.0, 102.0)));
        assert!(drag_started(&mut dragging, Vec2::new(110.0, 100.0)));
        // Coming back near where it started is still dragging.
        assert!(drag_started(&mut dragging, Vec2::new(100.0, 100.0)));
    }
}

/// Marker for the selection-count badge (top-right corner).
#[derive(Component)]
pub struct SelectionBadge;

/// Show/update a badge with the selected node count when more than one node
/// is selected; hide it otherwise.
pub fn update_selection_ui(
    mut commands: Commands,
    theme: Res<crate::ui::theme::Theme>,
    selected: Query<(), With<Selected>>,
    badge: Query<Entity, With<SelectionBadge>>,
    mut labels: Query<&mut Text, With<SelectionBadge>>,
) {
    use crate::ui::theme::{Role, ThemedBg, ThemedBorder};

    let count = selected.iter().count();
    if count <= 1 {
        for entity in &badge {
            commands.entity(entity).despawn();
        }
        return;
    }

    let label = format!("{} nodes selected", count);
    if let Ok(mut text) = labels.single_mut() {
        if text.0 != label {
            text.0 = label;
        }
        return;
    }

    commands.spawn((
        SelectionBadge,
        Text::new(label),
        theme.text_font(theme.metrics.font_md),
        TextColor(theme.color(Role::Text)),
        Node {
            position_type: PositionType::Absolute,
            top: Val::Px(10.0),
            right: Val::Px(10.0),
            padding: UiRect::axes(
                Val::Px(theme.metrics.space_md),
                Val::Px(theme.metrics.space_sm),
            ),
            border: UiRect::all(Val::Px(1.0)),
            ..default()
        },
        BackgroundColor(theme.color(Role::Panel)),
        ThemedBg(Role::Panel),
        BorderColor::all(theme.color(Role::Border)),
        ThemedBorder(Role::Border),
        GlobalZIndex(crate::ui::z::CHROME),
    ));
}

/// Installs node selection and dragging.
pub struct SelectionPlugin;

impl Plugin for SelectionPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (
                // So the camera sees the drag that a press starts in the same
                // frame, rather than panning under it, and a node that was let
                // go of doesn't follow the pointer to wherever it went next.
                handle_node_press
                    .before(crate::input::handle_camera)
                    .before(update_node_drag),
                update_node_drag,
                disable_forces_while_dragging,
                update_selection_ui,
            ),
        );
    }
}
