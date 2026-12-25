//! Themed wrapper around Bevy's native [`EditableText`] widget.
//!
//! This is intentionally thin: it only applies the app [`Theme`] (border,
//! background, font, cursor colors) to a native [`EditableText`] node. Cursor
//! movement, text selection, IME, and clipboard paste are all handled upstream by
//! `bevy_ui_widgets::TextInputPlugin` (installed via `UiWidgetsPlugins`), whose
//! observers only act on entities carrying the [`TextInput`] marker — so the
//! bundle below always pairs it with the [`EditableText`] state.
//!
//! Features the native widget doesn't yet provide (placeholder text, password
//! masking, submit events) are deliberately omitted — we'll adopt them from
//! upstream when they land rather than maintaining our own versions.
//!
//! Read the current contents by querying [`EditableText`] and calling
//! [`EditableText::value`]; the currently focused entity is in
//! [`InputFocus`](bevy::input_focus::InputFocus).
//! Because focus targets the editor entity directly (and `FocusedInput` bubbles
//! *up*), attach the caller's marker component to the same entity as the editor,
//! e.g. `parent.spawn((MyInput, text_input(theme)))`.

use super::gating::WantsKeyboard;
use super::theme::{Role, Theme, ThemedBg, ThemedBorder, ThemedText};
use bevy::input_focus::tab_navigation::TabIndex;
use bevy::prelude::*;
use bevy::text::{EditableText, TextCursorStyle};
use bevy_ui_widgets::TextInput;

/// A themed single-line [`EditableText`] bundle.
pub fn text_input(theme: &Theme) -> impl Bundle {
    let font_size = theme.metrics.font_md;
    (
        // Lets the input gating ([`UiPointerState::wants_keyboard`]) suppress world
        // hotkeys while this field is focused.
        WantsKeyboard,
        TextInput,
        EditableText {
            allow_newlines: false,
            ..default()
        },
        TextLayout::no_wrap(),
        TextCursorStyle {
            color: theme.color(Role::Text),
            selection_color: theme.color(Role::Accent),
            ..default()
        },
        theme.text_font(font_size),
        TextColor(theme.color(Role::Text)),
        ThemedText(Role::Text),
        // Also what lets a press focus the field: `PointerFocusPlugin` (in
        // `UiWidgetsPlugins`) focuses the pressed entity if it has a
        // `TabIndex`. Without focus, `wants_keyboard` stays false and typing
        // fires the world's hotkeys instead.
        TabIndex(0),
        Node {
            min_width: Val::Px(220.0),
            padding: UiRect::axes(Val::Px(8.0), Val::Px(5.0)),
            border: UiRect::all(Val::Px(1.0)),
            align_items: AlignItems::Center,
            overflow: Overflow::clip(),
            // Don't let a constrained/scrolling parent squash the field.
            flex_shrink: 0.0,
            ..default()
        },
        BackgroundColor(theme.color(Role::Surface)),
        ThemedBg(Role::Surface),
        BorderColor::all(theme.color(Role::Border)),
        ThemedBorder(Role::Border),
    )
}

#[cfg(test)]
mod tests {
    use super::super::panel::modal_scrim;
    use super::super::scene::modal_scrim_scene;
    use super::*;
    use bevy::camera::NormalizedRenderTarget;
    use bevy::ecs::system::SystemState;
    use bevy::input_focus::pointer_focus::PointerFocusPlugin;
    use bevy::input_focus::tab_navigation::{NavAction, TabGroup, TabNavigation};
    use bevy::input_focus::{InputFocus, InputFocusPlugin};
    use bevy::picking::backend::HitData;
    use bevy::picking::pointer::{Location, PointerButton, PointerId};
    use bevy::scene::ScenePlugin;
    use bevy::window::PrimaryWindow;

    /// Pressing a field focuses it, and pressing another moves focus there,
    /// by bevy's pointer focus alone: the bundle only has to be focusable.
    #[test]
    fn pressing_a_field_focuses_it() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, InputFocusPlugin, PointerFocusPlugin));
        let window = app
            .world_mut()
            .spawn((Window::default(), PrimaryWindow))
            .id();
        let theme = Theme::default();
        let field = app.world_mut().spawn(text_input(&theme)).id();
        let other = app.world_mut().spawn(text_input(&theme)).id();
        app.update();
        for target in [field, other] {
            let pointer = Pointer::new(
                PointerId::Mouse,
                Location {
                    target: NormalizedRenderTarget::None {
                        width: 1,
                        height: 1,
                    },
                    position: Vec2::ZERO,
                },
            );
            app.world_mut().trigger(PointerPress {
                entity: target,
                pointer,
                button: PointerButton::Primary,
                hit: HitData::new(window, 0.0, None, None),
                count: 1,
            });
            app.world_mut().flush();
            app.update();
            assert_eq!(app.world().resource::<InputFocus>().get(), Some(target));
        }
    }

    /// Tab moves between the fields of a dialog, wrapping around at the last,
    /// and never out of it. Bevy only does that inside a `TabGroup`, so this is
    /// about both ways of building the scrim declaring one.
    #[test]
    fn tab_cycles_through_a_dialogs_fields() {
        for scene in [false, true] {
            let mut app = App::new();
            app.add_plugins((
                MinimalPlugins,
                AssetPlugin::default(),
                ScenePlugin::default(),
            ));
            let theme = Theme::default();
            let world = app.world_mut();
            let scrim = if scene {
                world.spawn_scene(modal_scrim_scene()).unwrap().id()
            } else {
                world.spawn(modal_scrim()).id()
            };
            let behind = world.spawn(TabGroup::new(0)).id();
            // Navigation skips what isn't visible, and nothing here works that out
            let mut field = |parent| {
                world
                    .spawn((text_input(&theme), ChildOf(parent)))
                    .insert(InheritedVisibility::VISIBLE)
                    .id()
            };
            field(behind);
            let (username, password) = (field(scrim), field(scrim));

            let mut state = SystemState::<TabNavigation>::new(world);
            let nav = state.get(world).unwrap();
            for (from, to) in [(username, password), (password, username)] {
                assert_eq!(
                    nav.navigate(&InputFocus::from_entity(from), NavAction::Next),
                    Ok(to),
                    "scene: {scene}"
                );
            }
        }
    }
}
