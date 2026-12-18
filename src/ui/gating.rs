//! Input gating for the GUI.
//!
//! World systems must not steal input the UI wants, and `bevy_ui` has no
//! built-in way to ask whether it does, so we derive a [`UiPointerState`] from
//! `bevy_picking` hover data and the input focus.
//!
//! Tag the *root* of any UI element that should block world input with
//! [`BlocksWorldInput`]; world-anchored decorations (collapsed node panels, edge
//! labels)
//! should NOT be tagged (and should be `Pickable::IGNORE`) so the world stays
//! interactive beneath them. Tag focusable text entry with [`WantsKeyboard`].

use bevy::input_focus::InputFocus;
use bevy::picking::hover::HoverMap;
use bevy::prelude::*;

/// Whether the UI is currently capturing pointer / keyboard input. World systems
/// (camera pan, zoom, node selection, hotkeys) should consult this.
#[derive(Resource, Default, Debug)]
pub struct UiPointerState {
    /// The pointer is over a UI element that blocks the world beneath it.
    pub over_ui_blocking: bool,
    /// The UI wants keyboard input: a text entry is focused, or a modal dialog
    /// is open.
    pub wants_keyboard: bool,
}

/// Tag the root of a UI element that should block world pointer input.
#[derive(Component, Default)]
pub struct BlocksWorldInput;

/// Tag a focused entity (e.g. a text field) that wants keyboard input.
#[derive(Component, Clone, Default)]
pub struct WantsKeyboard;

/// Tag the root of a modal dialog. While one exists, the UI owns the keyboard
/// whether or not anything inside it is focused — a stray keystroke in a dialog
/// must never reach a world hotkey. Added by
/// [`modal_scrim`](super::panel::modal_scrim).
#[derive(Component, Default)]
pub struct ModalRoot;

/// System set for [`update_pointer_state`]; world-input systems should run after
/// this set so they see up-to-date gating.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct UiGatingSet;

/// Run condition: the pointer is over blocking UI.
pub fn pointer_over_ui(state: Res<UiPointerState>) -> bool {
    state.over_ui_blocking
}

/// Run condition: the UI wants keyboard input.
pub fn ui_wants_keyboard(state: Res<UiPointerState>) -> bool {
    state.wants_keyboard
}

/// Installs the gating resource and update system.
pub struct GatingPlugin;

impl Plugin for GatingPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<UiPointerState>()
            .add_systems(Update, update_pointer_state.in_set(UiGatingSet));
    }
}

/// Recompute [`UiPointerState`] from picking hover data and input focus.
pub fn update_pointer_state(
    hover_map: Res<HoverMap>,
    blocking: Query<(), With<BlocksWorldInput>>,
    parents: Query<&ChildOf>,
    input_focus: Option<Res<InputFocus>>,
    keyboard_capturers: Query<(), With<WantsKeyboard>>,
    modals: Query<(), With<ModalRoot>>,
    mut state: ResMut<UiPointerState>,
) {
    // A hit on anything inside a blocking root blocks.
    state.over_ui_blocking = hover_map
        .0
        .values()
        .flat_map(|hits| hits.keys())
        .any(|&hovered| {
            std::iter::once(hovered)
                .chain(parents.iter_ancestors(hovered))
                .any(|entity| blocking.contains(entity))
        });

    // An open modal claims the keyboard on its own. Relying on focus alone means
    // a click that lands on the dialog but not on a field leaves every keystroke
    // free to trigger a single-letter world hotkey.
    let focused_capturer = input_focus
        .and_then(|focus| focus.get())
        .map(|entity| keyboard_capturers.contains(entity))
        .unwrap_or(false);
    state.wants_keyboard = focused_capturer || !modals.is_empty();
}

#[cfg(test)]
mod test_gating {
    use super::*;
    use bevy::picking::backend::HitData;
    use bevy::picking::pointer::PointerId;

    /// Whether the world is blocked with the pointer over `hovered`.
    fn blocked(app: &mut App, hovered: Option<Entity>) -> bool {
        let mut map = HoverMap::default();
        if let Some(entity) = hovered {
            let hit = HitData::new(Entity::PLACEHOLDER, 0.0, None, None);
            map.0
                .entry(PointerId::Mouse)
                .or_default()
                .insert(entity, hit);
        }
        app.insert_resource(map);
        app.update();
        app.world().resource::<UiPointerState>().over_ui_blocking
    }

    #[test]
    fn a_hover_anywhere_inside_a_blocking_root_blocks() {
        let mut app = App::new();
        app.add_plugins(GatingPlugin);
        let world = app.world_mut();
        let root = world.spawn(BlocksWorldInput).id();
        let button = world.spawn(ChildOf(root)).id();
        let label = world.spawn(ChildOf(button)).id();
        let decoration = world.spawn_empty().id();

        assert!(blocked(&mut app, Some(label)));
        assert!(blocked(&mut app, Some(root)));
        assert!(!blocked(&mut app, Some(decoration)));
        assert!(!blocked(&mut app, None));
    }
}
