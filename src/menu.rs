//! A menu of the [motions](crate::motion), for getting around the estate
//! without a keyboard.
//!
//! Holding a finger still on the view opens it, and so does a right-click. A
//! node under the finger is selected, so the motions start from it. The menu
//! stays open while its buttons are used, and closes with its own Close
//! button, Escape, or a press anywhere else.
//!
//! It sits in the bottom-left corner rather than under the finger: every
//! motion flies the view to what it selects, which would otherwise end up
//! underneath the menu.
//!
//! On a narrow window the details of a selected node cover the whole of it, so
//! they are held back ([`SheetHeldBack`]) until the menu closes.
//!
//! While there is a keyboard ([`KeyboardPresent`]) each button also says which
//! key does the same thing.
//!
//! [`MotionMenuPlugin`] needs the [`EstatePlugin`](crate::estate::EstatePlugin)
//! and the world view.

use crate::drag::{Cards, Clickable, node_under, select_only};
use crate::motion::{Motion, MotionRequest};
use crate::node::{Selected, WorldView};
use crate::node_panel::{SheetHeldBack, manage_node_panels};
use crate::ui::Activate;
use crate::ui::gating::{BlocksWorldInput, UiGatingSet, UiPointerState};
use crate::ui::theme::{Role, Theme, ThemedBorder, ThemedButton};
use crate::ui::widgets::{panel, text};
use crate::ui::z;
use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::picking::hover::Hovered;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy_ui_widgets::Button;

/// How long a finger has to be held still to open the menu.
const HOLD_SECS: f32 = 0.5;

/// How far a finger may stray and still be held still, in logical pixels. A
/// finger is less steady than a mouse.
const HOLD_SLOP: f32 = 10.0;

/// The size of a button, in logical pixels: big enough for a finger, and small
/// enough that three of them fit beside the minimap on a phone.
const BUTTON_SIZE: Vec2 = Vec2::new(62.0, 44.0);

/// How far the menu is from the bottom of the window, in logical pixels, which
/// leaves a line of text under it clear.
const BOTTOM: f32 = 32.0;

/// The buttons, row by row, with the directions laid out as they point. The
/// one that isn't a motion closes the menu.
const BUTTONS: [(&str, Option<Motion>); 9] = [
    ("Prev", Some(Motion::Previous)),
    ("Up", Some(Motion::Up)),
    ("Next", Some(Motion::Next)),
    ("Left", Some(Motion::Left)),
    ("In", Some(Motion::In)),
    ("Right", Some(Motion::Right)),
    ("Out", Some(Motion::Out)),
    ("Down", Some(Motion::Down)),
    ("Close", None),
];

/// Installs the menu. Add after the
/// [`EstatePlugin`](crate::estate::EstatePlugin).
pub struct MotionMenuPlugin;

impl Plugin for MotionMenuPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MotionMenu>()
            .init_resource::<KeyboardPresent>()
            .init_resource::<SheetHeldBack>()
            .add_systems(
                Update,
                (notice_keyboard, close_menu, open_menu, show_menu)
                    .chain()
                    .after(UiGatingSet)
                    // So the details of the node a hold selects are held back
                    // from the first frame.
                    .before(manage_node_panels),
            );
    }
}

/// Whether the menu is open.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct MotionMenu {
    pub open: bool,
}

/// Whether there is a keyboard to press the motions' keys on.
///
/// Nothing reports that, so it is a guess: there is one, except on a phone or
/// a tablet, where there is one once a character has been typed on it. An
/// application that knows better can set it.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyboardPresent(pub bool);

impl Default for KeyboardPresent {
    fn default() -> Self {
        Self(!cfg!(any(target_os = "android", target_os = "ios")))
    }
}

/// Marks the root of the open menu.
#[derive(Component)]
struct MenuRoot;

/// Take a typed character as there being a keyboard.
///
/// Not one typed into a text field, which may come from the on-screen
/// keyboard, nor any other key, which may be one of a phone's own buttons.
fn notice_keyboard(
    ui_pointer: Res<UiPointerState>,
    mut keys: MessageReader<KeyboardInput>,
    mut present: ResMut<KeyboardPresent>,
) {
    let typed = keys
        .read()
        .any(|key| matches!(key.logical_key, Key::Character(_)));
    if typed && !present.0 && !ui_pointer.wants_keyboard {
        present.0 = true;
    }
}

/// Close the menu with Escape, or by pressing anything but the UI.
fn close_menu(
    ui_pointer: Res<UiPointerState>,
    keyboard: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    touches: Res<Touches>,
    mut menu: ResMut<MotionMenu>,
) {
    let pressed = touches.any_just_pressed() || mouse.just_pressed(MouseButton::Left);
    let escaped = keyboard.just_pressed(KeyCode::Escape) && !ui_pointer.wants_keyboard;
    if menu.open && (escaped || (pressed && !ui_pointer.over_ui_blocking)) {
        menu.open = false;
    }
}

/// Open the menu when a finger has been held still for [`HOLD_SECS`], or on a
/// right-click, and select the node that is there, if there is one.
#[allow(clippy::too_many_arguments)]
fn open_menu(
    mut commands: Commands,
    time: Res<Time>,
    ui_pointer: Res<UiPointerState>,
    mouse: Res<ButtonInput<MouseButton>>,
    touches: Res<Touches>,
    windows: Query<&Window, With<PrimaryWindow>>,
    cameras: Query<(&Camera, &GlobalTransform), With<WorldView>>,
    nodes: Clickable,
    cards: Cards,
    selected: Query<Entity, With<Selected>>,
    mut menu: ResMut<MotionMenu>,
    // The finger that may be opening the menu, and how long it has been down.
    mut held: Local<Option<(u64, f32)>>,
) {
    let Ok(window) = windows.single() else {
        return;
    };

    let mut at = None;
    if let Some(touch) = touches.iter_just_pressed().next() {
        *held = Some((touch.id(), 0.0));
    } else if let Some((id, secs)) = held.take() {
        // A second finger makes it a pinch, and a finger that strays a pan.
        let still = touches.get_pressed(id).filter(|touch| {
            touches.iter().count() == 1
                && touch.distance().length() <= HOLD_SLOP
                && !ui_pointer.over_ui_blocking
        });
        if let Some(touch) = still {
            let secs = secs + time.delta_secs();
            if secs >= HOLD_SECS {
                at = Some(touch.position());
            } else {
                *held = Some((id, secs));
            }
        }
    }
    if mouse.just_pressed(MouseButton::Right) && !ui_pointer.over_ui_blocking {
        at = window.cursor_position();
    }

    let Some(at) = at else {
        return;
    };
    if let Some(node) = node_under(at, window, &cameras, &nodes, &cards) {
        select_only(&mut commands, &selected, Some(node));
    }
    menu.set_if_neq(MotionMenu { open: true });
}

/// Put the menu on screen or take it off, and redo it when a keyboard turns
/// up.
fn show_menu(
    mut commands: Commands,
    theme: Res<Theme>,
    menu: Res<MotionMenu>,
    keyboard: Res<KeyboardPresent>,
    shown: Query<Entity, With<MenuRoot>>,
    mut held_back: ResMut<SheetHeldBack>,
) {
    if !menu.is_changed() && !keyboard.is_changed() {
        return;
    }
    held_back.0 = menu.open;
    for root in &shown {
        commands.entity(root).despawn();
    }
    if !menu.open {
        return;
    }

    let gap = Val::Px(theme.metrics.space_sm);
    let root = commands
        .spawn((
            MenuRoot,
            BlocksWorldInput,
            GlobalZIndex(z::POPUP),
            panel(&theme),
        ))
        .insert(Node {
            position_type: PositionType::Absolute,
            left: Val::Px(theme.metrics.space_md),
            bottom: Val::Px(BOTTOM),
            display: Display::Grid,
            grid_template_columns: RepeatedGridTrack::px(3, BUTTON_SIZE.x),
            grid_auto_rows: vec![GridTrack::px(BUTTON_SIZE.y)],
            column_gap: gap,
            row_gap: gap,
            padding: UiRect::all(Val::Px(theme.metrics.space_md)),
            border: UiRect::all(Val::Px(1.0)),
            ..default()
        })
        .id();

    for (label, motion) in BUTTONS {
        let mut button = commands.spawn((
            Button,
            ThemedButton,
            Hovered::default(),
            Node {
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(theme.color(Role::Surface)),
            BorderColor::all(theme.color(Role::Border)),
            ThemedBorder(Role::Border),
            ChildOf(root),
        ));
        button.with_child(text(&theme, label, theme.metrics.font_md, Role::Text));
        if keyboard.0 {
            let key = motion.map_or("Esc", Motion::key_name);
            button.with_child(text(&theme, key, theme.metrics.font_sm, Role::TextMuted));
        }
        button.observe(
            move |_: On<Activate>,
                  mut request: ResMut<MotionRequest>,
                  mut menu: ResMut<MotionMenu>| {
                match motion {
                    Some(motion) => request.0 = Some(motion),
                    None => menu.open = false,
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drag::test_drag::spawn_view;
    use crate::node::NodeHitbox;
    use bevy::input::ButtonState;
    use bevy::input::InputPlugin;
    use bevy::input::touch::TouchPhase;
    use bevy::time::TimeUpdateStrategy;
    use std::time::Duration;

    /// The middle of the window, where the node is.
    const MIDDLE: Vec2 = Vec2::new(400.0, 300.0);
    /// Nothing is here.
    const ASIDE: Vec2 = Vec2::new(700.0, 100.0);

    /// The menu alone at ten frames a second, over a view with one node in
    /// the middle of it.
    fn app() -> (App, Entity, Entity) {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, InputPlugin))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                100,
            )))
            .init_resource::<UiPointerState>()
            .init_resource::<MotionRequest>()
            .init_resource::<Theme>()
            .add_plugins(MotionMenuPlugin)
            .insert_resource(KeyboardPresent(false));
        let window = spawn_view(app.world_mut());
        let node = app
            .world_mut()
            .spawn((Transform::default(), NodeHitbox { radius: 50.0 }))
            .id();
        app.update();
        (app, window, node)
    }

    fn touch(app: &mut App, window: Entity, id: u64, phase: TouchPhase, position: Vec2) {
        app.world_mut().write_message(TouchInput {
            phase,
            position,
            window,
            force: None,
            id,
        });
        app.update();
    }

    fn wait(app: &mut App) {
        for _ in 0..8 {
            app.update();
        }
    }

    /// Hold a finger still at `position` for long enough, and lift it.
    fn hold(app: &mut App, window: Entity, position: Vec2) {
        touch(app, window, 0, TouchPhase::Started, position);
        wait(app);
        touch(app, window, 0, TouchPhase::Ended, position);
    }

    /// Press and let go of a key.
    fn key(app: &mut App, window: Entity, key_code: KeyCode, logical_key: Key) {
        for state in [ButtonState::Pressed, ButtonState::Released] {
            app.world_mut().write_message(KeyboardInput {
                key_code,
                logical_key: logical_key.clone(),
                state,
                text: None,
                repeat: false,
                window,
            });
            app.update();
        }
    }

    /// What the menu on screen says, button by button.
    fn labels(app: &mut App) -> Vec<Vec<String>> {
        let world = app.world_mut();
        let Ok(buttons) = world
            .query_filtered::<&Children, With<MenuRoot>>()
            .single(world)
        else {
            return Vec::new();
        };
        buttons
            .iter()
            .map(|button| {
                let lines = world.get::<Children>(button).unwrap();
                lines
                    .iter()
                    .map(|line| world.get::<Text>(line).unwrap().0.clone())
                    .collect()
            })
            .collect()
    }

    fn is_open(app: &mut App) -> bool {
        !labels(app).is_empty()
    }

    #[test]
    fn a_finger_held_on_a_node_selects_it_and_opens_the_menu() {
        let (mut app, window, node) = app();
        touch(&mut app, window, 0, TouchPhase::Started, MIDDLE);
        app.update();
        assert!(!is_open(&mut app), "opened by a tap");
        // Not quite still.
        touch(&mut app, window, 0, TouchPhase::Moved, MIDDLE + 5.0);
        wait(&mut app);
        assert!(is_open(&mut app));
        assert!(app.world().entity(node).contains::<Selected>());
        assert!(app.world().resource::<SheetHeldBack>().0);

        // Lifting the finger that opened it leaves it open.
        touch(&mut app, window, 0, TouchPhase::Ended, MIDDLE);
        assert!(is_open(&mut app));

        // Held where there is no node, the selection is left alone.
        hold(&mut app, window, ASIDE);
        assert!(is_open(&mut app));
        assert!(app.world().entity(node).contains::<Selected>());
    }

    #[test]
    fn a_tap_a_pan_a_pinch_and_the_ui_dont_open_the_menu() {
        let (mut app, window, _) = app();
        touch(&mut app, window, 0, TouchPhase::Started, MIDDLE);
        touch(&mut app, window, 0, TouchPhase::Ended, MIDDLE);
        wait(&mut app);
        assert!(!is_open(&mut app), "a tap");

        touch(&mut app, window, 0, TouchPhase::Started, MIDDLE);
        touch(&mut app, window, 0, TouchPhase::Moved, MIDDLE + 40.0);
        // Coming back to where it started is still a pan.
        touch(&mut app, window, 0, TouchPhase::Moved, MIDDLE);
        wait(&mut app);
        assert!(!is_open(&mut app), "a pan");
        touch(&mut app, window, 0, TouchPhase::Ended, MIDDLE);

        touch(&mut app, window, 0, TouchPhase::Started, MIDDLE);
        touch(&mut app, window, 1, TouchPhase::Started, ASIDE);
        wait(&mut app);
        touch(&mut app, window, 1, TouchPhase::Ended, ASIDE);
        wait(&mut app);
        assert!(!is_open(&mut app), "a pinch");
        touch(&mut app, window, 0, TouchPhase::Ended, MIDDLE);

        app.world_mut()
            .resource_mut::<UiPointerState>()
            .over_ui_blocking = true;
        hold(&mut app, window, MIDDLE);
        assert!(!is_open(&mut app), "the UI");
    }

    #[test]
    fn a_right_click_opens_the_menu_too() {
        let (mut app, window, node) = app();
        app.world_mut()
            .get_mut::<Window>(window)
            .unwrap()
            .set_cursor_position(Some(MIDDLE));
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Right);
        // The input plugin would clear the press before `Update` saw it.
        app.world_mut().run_schedule(Update);
        assert!(is_open(&mut app));
        assert!(app.world().entity(node).contains::<Selected>());
    }

    #[test]
    fn a_press_elsewhere_or_escape_closes_the_menu() {
        let (mut app, window, _) = app();
        hold(&mut app, window, MIDDLE);

        // On the menu itself, it stays.
        app.world_mut()
            .resource_mut::<UiPointerState>()
            .over_ui_blocking = true;
        touch(&mut app, window, 0, TouchPhase::Started, ASIDE);
        touch(&mut app, window, 0, TouchPhase::Ended, ASIDE);
        assert!(is_open(&mut app));

        app.world_mut()
            .resource_mut::<UiPointerState>()
            .over_ui_blocking = false;
        touch(&mut app, window, 0, TouchPhase::Started, ASIDE);
        touch(&mut app, window, 0, TouchPhase::Ended, ASIDE);
        assert!(!is_open(&mut app));
        assert!(!app.world().resource::<SheetHeldBack>().0);

        hold(&mut app, window, MIDDLE);
        assert!(is_open(&mut app));
        key(&mut app, window, KeyCode::Escape, Key::Escape);
        assert!(!is_open(&mut app));
    }

    #[test]
    fn the_keys_are_shown_once_there_is_a_keyboard() {
        let (mut app, window, _) = app();
        hold(&mut app, window, MIDDLE);
        let without = labels(&mut app);
        assert!(without.iter().all(|lines| lines.len() == 1), "{without:?}");

        // A phone's volume button isn't a keyboard, and neither is whatever
        // types into a text field.
        key(&mut app, window, KeyCode::AudioVolumeUp, Key::AudioVolumeUp);
        let character = || Key::Character("x".into());
        app.world_mut()
            .resource_mut::<UiPointerState>()
            .wants_keyboard = true;
        key(&mut app, window, KeyCode::KeyX, character());
        assert_eq!(labels(&mut app), without);

        app.world_mut()
            .resource_mut::<UiPointerState>()
            .wants_keyboard = false;
        key(&mut app, window, KeyCode::KeyX, character());
        let with = labels(&mut app);
        assert_eq!(with[1], ["Up", "k"]);
        assert_eq!(with[4], ["In", "Enter"]);
        assert_eq!(with[8], ["Close", "Esc"]);
    }

    #[test]
    fn each_button_asks_for_its_motion_and_the_last_one_closes() {
        let (mut app, window, _) = app();
        hold(&mut app, window, MIDDLE);
        let world = app.world_mut();
        let buttons: Vec<Entity> = world
            .query_filtered::<&Children, With<MenuRoot>>()
            .single(world)
            .unwrap()
            .to_vec();
        for (button, (label, motion)) in buttons.into_iter().zip(BUTTONS) {
            app.world_mut().trigger(Activate { entity: button });
            app.update();
            let asked = app.world_mut().resource_mut::<MotionRequest>().0.take();
            assert_eq!(asked, motion, "{label}");
            assert_eq!(is_open(&mut app), motion.is_some(), "{label}");
        }
    }
}
