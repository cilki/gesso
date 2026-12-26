//! Node panel host.
//!
//! Every visible node in the world view carries one panel, anchored beneath it,
//! while it is on the window or near it. The panel is *collapsed* by default — the node's identity plus whatever
//! summary the active [`NodePanel`] wants, at a depth that follows the camera's
//! zoom — and *expands* in place to the full detail view when its node is the
//! only selected node, or while it is pinned.
//!
//! This module owns the chrome (anchoring, the identity line, the pin and close
//! buttons, the mobile sheet) and defers the body to whichever [`NodePanel`]
//! the application has made active through [`ActiveNodePanel`]. Panels are
//! keyed on [`NodeHitbox`], the same component selection and dragging key on,
//! so every kind of node is covered by one host.

use crate::drag::is_visible;
use crate::input::{hotkey, view_scale};
use crate::node::{
    NodeHitbox, NodeId, NodeIdentity, PanelIcon, PanelPinned, Selected, SubNode, WorldView,
};
use crate::ui::Activate;
use crate::ui::anchored::{ClearsTarget, WorldAnchored, anchored_card, card_icon};
use crate::ui::gating::{BlocksWorldInput, ModalRoot, UiPointerState};
use crate::ui::icon::IconCache;
use crate::ui::node_panel::{NodePanel, PanelCtx, PanelTarget, Verbosity};
use crate::ui::theme::{Role, Theme, ThemedBg, ThemedBorder, ThemedButton};
use crate::ui::widgets::{column, row, text};
use crate::ui::z;
use bevy::image::Image;
use bevy::input::keyboard::KeyboardInput;
use bevy::picking::Pickable;
use bevy::picking::hover::Hovered;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy_ui_widgets::Button;
use std::collections::HashSet;
use std::sync::Arc;

/// Window width below which an expanded panel takes over the screen instead of
/// floating beside its node.
const MOBILE_WIDTH: f32 = 800.0;

/// Width of an expanded panel on a desktop-sized window, in logical pixels.
const EXPANDED_WIDTH: f32 = 420.0;

/// Percentage of the window height an expanded panel may grow to before its body
/// starts scrolling.
const EXPANDED_MAX_HEIGHT: f32 = 70.0;

/// How far below its node a collapsed panel sits, per verbosity level. The
/// offset shrinks with the panel so the gap stays proportionate.
fn collapsed_offset(verbosity: Verbosity) -> Vec2 {
    match verbosity {
        Verbosity::Minimal => Vec2::new(0.0, 40.0),
        _ => Vec2::new(0.0, 55.0),
    }
}

/// Which verbosity band an orthographic camera scale falls in.
///
/// The projection's scale grows as the camera pulls *out*, so the thresholds
/// read backwards from "zoom": a small scale is a close-up, and a close-up is
/// where there's room to say more.
pub fn verbosity_for_zoom(scale: f32) -> Verbosity {
    if scale <= 0.8 {
        Verbosity::Detailed
    } else if scale <= 1.4 {
        Verbosity::Normal
    } else {
        Verbosity::Minimal
    }
}

/// How far outside the window, in logical pixels, a node may be and still be
/// given a card. Enough for a card hung under a node just past an edge to
/// reach in.
const CARD_BUILD_MARGIN: f32 = 400.0;

/// How far outside the window a node's card is kept before it is despawned.
/// Further out than [`CARD_BUILD_MARGIN`], so a node going back and forth
/// across that line doesn't have its card built in every other frame.
const CARD_RETIRE_MARGIN: f32 = 800.0;

/// Whether node panels are shown at all (toggled with `P`). Pinned panels ignore
/// this — the toggle is for clearing ambient clutter, not for closing something
/// the user deliberately kept open.
#[derive(Resource)]
pub struct PanelsVisible(pub bool);

impl Default for PanelsVisible {
    fn default() -> Self {
        Self(true)
    }
}

/// Keeps a selected node's panel from taking over a narrow window, which it
/// does by default: while this is set the node keeps its card there, so the
/// world stays in view. For something that moves the selection around, like
/// [`crate::menu`]. A pinned panel, or one on a window with room for it beside
/// its node, is expanded all the same.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SheetHeldBack(pub bool);

/// On a node whose sheet was put away while the node stayed selected: on a narrow
/// window it keeps its card, as under [`SheetHeldBack`], until it is selected
/// again. Moving the selection to the node it is already on counts, so a click
/// on the node brings the sheet back.
#[derive(Component)]
pub struct SheetPutAway;

/// The verbosity every collapsed panel is currently built at, derived from
/// the world view's zoom. Held as a resource so panels rebuild once per band
/// change rather than once per frame of a scroll.
#[derive(Resource, Default)]
pub struct PanelVerbosity(pub Verbosity);

/// What shape a panel is currently in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PanelState {
    /// A card under the node, built at this verbosity.
    Collapsed(Verbosity),
    /// The full detail view.
    Expanded,
}

/// Marks a node panel root and records what it was built from, so the host can
/// tell when it has gone stale.
#[derive(Component)]
pub struct NodePanelUi {
    /// The node this panel describes.
    pub node: Entity,
    pub target: PanelTarget,
    pub state: PanelState,
    /// The [`ActiveNodePanel::key`] this panel was built under.
    pub key: String,
    /// The [`NodePanel`] that built the body. Recorded so a teardown after the
    /// active panel changes still runs against the panel that built it.
    pub built_by: Option<Arc<dyn NodePanel>>,
}

/// Picks the icon a node's panel shows when the node doesn't override it with
/// [`PanelIcon`], as a path under the icon asset root.
pub type FallbackIconFn = Arc<dyn Fn(PanelTarget) -> String + Send + Sync>;

/// What supplies the body of every node panel right now.
///
/// The host owns the chrome and nothing else; an application says what goes
/// inside by keeping this resource current. Panels are rebuilt whenever `key`
/// changes, so it should name whatever `panel` and `fallback_icon` were chosen
/// for (a mode, a view) rather than be regenerated each frame.
#[derive(Resource, Default, Clone)]
pub struct ActiveNodePanel {
    /// Identifies the current choice. Panels built under another key are stale.
    pub key: String,
    /// Builds panel bodies. With `None`, a panel shows the node's identity and
    /// nothing else.
    pub panel: Option<Arc<dyn NodePanel>>,
    /// Picks a panel's icon. With `None`, the icon is a blank placeholder
    /// unless the node carries a [`PanelIcon`].
    pub fallback_icon: Option<FallbackIconFn>,
}

/// Installs the node panel host.
pub struct NodePanelPlugin;

impl Plugin for NodePanelPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PanelsVisible>()
            .init_resource::<PanelVerbosity>()
            .init_resource::<SheetHeldBack>()
            .init_resource::<ActiveNodePanel>()
            .add_observer(bring_back_sheet)
            .add_systems(
                Update,
                (
                    toggle_panels,
                    update_panel_verbosity,
                    manage_node_panels,
                    update_panel_identities,
                    update_panel_icons,
                    update_pin_buttons,
                )
                    .chain(),
            );
    }
}

/// Forget that a node's sheet was put away when the node is selected.
fn bring_back_sheet(selected: On<Insert<Selected>>, mut commands: Commands) {
    commands
        .entity(selected.entity)
        .try_remove::<SheetPutAway>();
}

/// Toggle panel visibility with `P` (unless a text field is focused).
pub fn toggle_panels(
    ui_pointer: Res<UiPointerState>,
    mut presses: MessageReader<KeyboardInput>,
    mut visible: ResMut<PanelsVisible>,
) {
    // Read whether or not it is wanted: left unread, a `p` typed into a field
    // would be the hotkey once the field has gone.
    let pressed = presses.read().filter_map(hotkey).filter(|&key| key == 'p');
    if pressed.count() > 0 && !ui_pointer.wants_keyboard {
        visible.0 = !visible.0;
    }
}

/// Track the camera's zoom band.
pub fn update_panel_verbosity(
    view: Query<&Projection, With<WorldView>>,
    mut verbosity: ResMut<PanelVerbosity>,
) {
    let want = verbosity_for_zoom(view_scale(&view));
    if verbosity.0 != want {
        verbosity.0 = want;
    }
}

/// Everything the host reads off a node to build (or retire) its panel.
///
/// Keyed on [`NodeHitbox`], the component that already marks "this is a node"
/// for selection and dragging, so every kind of node arrives here. Everything
/// else is optional because each kind of node carries a different subset.
type PanelNodes<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        Option<&'static NodeId>,
        Option<&'static SubNode>,
        Option<&'static NodeIdentity>,
        Option<&'static PanelIcon>,
        Option<&'static Visibility>,
        Has<PanelPinned>,
    ),
    With<NodeHitbox>,
>;

/// What a node's panel should look like right now.
///
/// The rules, in the order they win:
///
/// - a hidden node has no panel at all, whatever else is true — including a pin,
///   which would otherwise leave a panel floating where the node it describes
///   used to be;
/// - a pinned node stays expanded, outranking the `P` toggle, because that
///   toggle is for clearing ambient clutter and a pinned panel is the opposite;
/// - the *only* selected node expands. A batch selection collapses everything,
///   because a screenful of expanded panels is unreadable and none of them is
///   "the" one the user is looking at.
fn panel_state(
    selected_alone: bool,
    pinned: bool,
    visible: bool,
    panels_visible: bool,
    verbosity: Verbosity,
) -> Option<PanelState> {
    if !visible {
        return None;
    }
    if pinned {
        return Some(PanelState::Expanded);
    }
    if !panels_visible {
        return None;
    }
    if selected_alone {
        return Some(PanelState::Expanded);
    }
    Some(PanelState::Collapsed(verbosity))
}

/// Spawn, rebuild and despawn node panels to match the world.
#[allow(clippy::too_many_arguments)]
pub fn manage_node_panels(
    mut commands: Commands,
    theme: Res<Theme>,
    active: Res<ActiveNodePanel>,
    panels_visible: Res<PanelsVisible>,
    verbosity: Res<PanelVerbosity>,
    held_back: Res<SheetHeldBack>,
    put_away: Query<(), With<SheetPutAway>>,
    selected: Query<Entity, With<Selected>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    camera: Query<(&Camera, &GlobalTransform), With<WorldView>>,
    positions: Query<&GlobalTransform>,
    mut images: ResMut<Assets<Image>>,
    mut icon_cache: ResMut<IconCache>,
    nodes: PanelNodes,
    panels: Query<(Entity, &NodePanelUi, Has<ModalRoot>)>,
) {
    let narrow = windows.single().is_ok_and(|w| w.width() < MOBILE_WIDTH);
    let solo_selected = selected
        .single()
        .ok()
        .filter(|&node| !(narrow && (held_back.0 || put_away.contains(node))));
    let camera = camera.single().ok();

    // bevy_ui lays out every UI node in every frame, hidden or not, so a card
    // for each node of a large estate costs a frame whether it is on the
    // window or miles off it. A node far enough outside the window has no
    // card; an expanded panel is kept on the window, so it is always built.
    let near_window = |node: Entity, margin: f32| {
        let Some((camera, camera_transform)) = camera else {
            return true;
        };
        let (Some(view), Ok(position)) = (camera.logical_viewport_size(), positions.get(node))
        else {
            return true;
        };
        camera
            .world_to_viewport(camera_transform, position.translation())
            .is_ok_and(|screen| {
                screen.cmpge(Vec2::splat(-margin)).all() && screen.cmple(view + margin).all()
            })
    };

    // A panel tracks its node's projected screen position without ever
    // consulting the node's visibility, so a hidden node has to be told apart
    // here or its panel floats over whatever replaced it.
    let desired = |node: Entity, visibility: Option<&Visibility>, pinned: bool, margin: f32| {
        panel_state(
            solo_selected == Some(node),
            pinned,
            is_visible(visibility),
            panels_visible.0,
            verbosity.0,
        )
        .filter(|state| *state == PanelState::Expanded || near_window(node, margin))
    };

    // Retire every panel that isn't the one its node should have now: the node
    // is gone or hidden, the shape is another, or the active panel changed. An
    // expanded panel's shape says nothing of verbosity, so scrolling the wheel
    // can't restart a terminal.
    let mut kept = HashSet::new();
    for (panel_entity, panel, is_sheet) in &panels {
        let want = nodes
            .get(panel.node)
            .ok()
            .and_then(|(node, .., visibility, pinned)| {
                desired(node, visibility, pinned, CARD_RETIRE_MARGIN)
            });
        if want == Some(panel.state) && panel.key == active.key {
            kept.insert(panel.node);
            // The window was resized past the width that decides between the
            // two. What is in the panel stays as it is, a terminal included.
            if panel.state == PanelState::Expanded && is_sheet != narrow {
                frame_expanded(&mut commands.entity(panel_entity), panel.node, narrow);
            }
            continue;
        }
        if panel.state == PanelState::Expanded
            && let Some(built_by) = &panel.built_by
        {
            built_by.on_collapse(&mut commands, panel.target);
        }
        commands.entity(panel_entity).despawn();
    }

    // And build one for every node left without, in the frame that retired the
    // old one.
    for (node, id, sub, identity, icon, visibility, pinned) in &nodes {
        if kept.contains(&node) {
            continue;
        }
        let Some(state) = desired(node, visibility, pinned, CARD_BUILD_MARGIN) else {
            continue;
        };

        let target = PanelTarget {
            node: id.copied(),
            sub: sub.map(|s| s.0),
        };

        // What a panel leads with, whatever its shape: the icon and the
        // identity line, at a size that follows the shape.
        let (icon_px, font) = match state {
            PanelState::Collapsed(Verbosity::Minimal) => (14, theme.metrics.font_sm),
            PanelState::Collapsed(Verbosity::Normal) => (20, theme.metrics.font_md),
            PanelState::Collapsed(Verbosity::Detailed) => (24, theme.metrics.font_md),
            PanelState::Expanded => (24, theme.metrics.font_lg),
        };
        // Both of these are only the starting values. The icon and the
        // identity are then driven off the node by `update_panel_icons` /
        // `update_panel_identities`, because a node's name and its icon can
        // both arrive after the node does — a value baked in here would be
        // whatever was known on the frame the panel happened to be spawned.
        let fallback = match active.fallback_icon.as_ref() {
            Some(pick) => icon_cache.get_or_rasterize(&mut images, &pick(target), icon_px),
            None => Handle::default(),
        };
        let image = icon.map_or_else(|| fallback.clone(), |icon| icon.0.clone());
        let name = identity.map(|identity| identity.0.clone());
        let lead = [
            commands
                .spawn((
                    PanelIconImage { node, fallback },
                    card_icon(image, icon_px as f32),
                ))
                .id(),
            commands
                .spawn((
                    PanelIdentityLabel { node },
                    text(&theme, name.unwrap_or_default(), font, Role::Text),
                ))
                .id(),
        ];
        let SpawnedPanel { root, body } = match state {
            PanelState::Collapsed(verbosity) => {
                spawn_collapsed(&mut commands, &theme, node, lead, verbosity)
            }
            PanelState::Expanded => spawn_expanded(&mut commands, &theme, node, lead, narrow),
        };
        commands.entity(root).insert(NodePanelUi {
            node,
            target,
            state,
            key: active.key.clone(),
            built_by: active.panel.clone(),
        });

        let Some(panel) = &active.panel else {
            continue;
        };
        let mut ctx = PanelCtx {
            commands: &mut commands,
            body,
            node,
            target,
            theme: &theme,
            verbosity: match state {
                PanelState::Collapsed(verbosity) => verbosity,
                PanelState::Expanded => Verbosity::Detailed,
            },
        };
        match state {
            PanelState::Collapsed(_) => panel.build_summary(&mut ctx),
            PanelState::Expanded => panel.build_detail(&mut ctx),
        }
    }
}

/// A spawned panel's root and the entity its body content hangs off.
struct SpawnedPanel {
    root: Entity,
    body: Entity,
}

/// Spawn the collapsed card around `lead`, the icon and the identity line,
/// with room under the line for a summary.
fn spawn_collapsed(
    commands: &mut Commands,
    theme: &Theme,
    node: Entity,
    [icon, identity]: [Entity; 2],
    verbosity: Verbosity,
) -> SpawnedPanel {
    let padding = match verbosity {
        Verbosity::Minimal => theme.metrics.space_xs,
        _ => theme.metrics.space_sm + 2.0,
    };
    let gap = theme.metrics.space_xs;

    // The summary hangs off `body` rather than off the column, so a panel
    // that writes nothing still leaves the identity line intact.
    let body = commands.spawn(column(gap)).id();
    let lines = commands
        .spawn(column(gap))
        .add_children(&[identity, body])
        .id();
    let root = commands
        .spawn((
            anchored_card(theme, node, collapsed_offset(verbosity), padding),
            // The offset clears the node from a scale of 1 outwards. Closer
            // in than that, the node grows past it.
            ClearsTarget,
            // A collapsed panel is a label, not a control: it blocks nothing,
            // and a press on it is a press on its node (`drag::card_node`),
            // unless a node is drawn under it.
            Pickable::IGNORE,
        ))
        .add_children(&[icon, lines])
        .id();

    SpawnedPanel { root, body }
}

/// Spawn the expanded panel: a header with `lead`, the icon and the identity
/// line, and the pin / close buttons, over a scrolling body.
fn spawn_expanded(
    commands: &mut Commands,
    theme: &Theme,
    node: Entity,
    lead: [Entity; 2],
    narrow: bool,
) -> SpawnedPanel {
    let mut root = commands.spawn((
        GlobalZIndex(z::PANEL),
        BackgroundColor(theme.color(Role::Panel)),
        ThemedBg(Role::Panel),
        BorderColor::all(theme.color(Role::Border)),
        ThemedBorder(Role::Border),
        BlocksWorldInput,
    ));
    frame_expanded(&mut root, node, narrow);
    let root = root.id();

    let pin = commands
        .spawn((PanelPinButton { node }, header_button(theme, "Pin")))
        .observe(
            move |_: On<Activate>, mut commands: Commands, pinned: Query<(), With<PanelPinned>>| {
                let Ok(mut entity) = commands.get_entity(node) else {
                    return;
                };
                if pinned.contains(node) {
                    entity.remove::<PanelPinned>();
                } else {
                    entity.insert(PanelPinned);
                }
            },
        )
        .id();
    let close = commands
        .spawn(header_button(theme, "x"))
        .observe(move |_: On<Activate>, mut commands: Commands| {
            if let Ok(mut entity) = commands.get_entity(node) {
                entity.remove::<(PanelPinned, Selected)>();
            }
        })
        .id();

    let gap = theme.metrics.space_sm;
    // However long the name is, it wraps in the room the icon and the buttons
    // leave it, in the middle of a word if it has to: a name that pushed the
    // close button out of a sheet would leave no way to close it. It is given
    // that room rather than asked for its width, which for text that may break
    // anywhere comes to a single character.
    let the_rest = Node {
        flex_grow: 1.0,
        flex_basis: Val::Px(0.0),
        min_width: Val::Px(0.0),
        ..row(gap)
    };
    commands.entity(lead[1]).insert((
        TextLayout::linebreak(LineBreak::WordOrCharacter),
        the_rest.clone(),
    ));
    let left = commands.spawn(the_rest).add_children(&lead).id();
    let right = commands
        .spawn(Node {
            flex_shrink: 0.0,
            ..row(gap)
        })
        .add_children(&[pin, close])
        .id();
    let header = commands
        .spawn((
            Node {
                justify_content: JustifyContent::SpaceBetween,
                width: Val::Percent(100.0),
                padding: UiRect::axes(Val::Px(theme.metrics.space_md), Val::Px(gap)),
                ..row(gap)
            },
            BackgroundColor(theme.color(Role::Surface)),
            ThemedBg(Role::Surface),
        ))
        .add_children(&[left, right])
        .id();

    let body = commands
        .spawn(Node {
            flex_grow: 1.0,
            min_height: Val::Px(0.0),
            padding: UiRect::all(Val::Px(theme.metrics.space_md)),
            overflow: Overflow::scroll_y(),
            ..column(gap)
        })
        .id();

    commands.entity(root).add_children(&[header, body]);

    SpawnedPanel { root, body }
}

/// Give the root of an expanded panel its place on the window, whichever place
/// it had before.
///
/// On a `narrow` window the panel stops following its node and takes over the
/// screen, tagged [`ModalRoot`] so world gestures are locked out until it is
/// closed — there is no room to work in a floating panel on a phone.
fn frame_expanded(root: &mut EntityCommands, node: Entity, narrow: bool) {
    let frame = Node {
        position_type: PositionType::Absolute,
        flex_direction: FlexDirection::Column,
        border: UiRect::all(Val::Px(1.0)),
        ..default()
    };
    if narrow {
        root.remove::<(WorldAnchored, ClearsTarget)>().insert((
            ModalRoot,
            // Where following the node had put it, or hidden it.
            UiTransform::default(),
            Visibility::Inherited,
            Node {
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..frame
            },
        ));
    } else {
        root.remove::<ModalRoot>().insert((
            WorldAnchored {
                target: node,
                offset: Vec2::new(0.0, 55.0),
                clamp: true,
            },
            ClearsTarget,
            Node {
                width: Val::Px(EXPANDED_WIDTH),
                max_height: Val::Vh(EXPANDED_MAX_HEIGHT),
                ..frame
            },
        ));
    }
}

/// Marks a panel's identity line and points back at the node it names.
#[derive(Component)]
pub struct PanelIdentityLabel {
    pub node: Entity,
}

/// Marks a panel's icon and points back at the node it stands for, along with
/// the icon to fall back on.
#[derive(Component)]
pub struct PanelIconImage {
    pub node: Entity,
    pub fallback: Handle<Image>,
}

/// Keep every panel's identity line in step with its node's [`NodeIdentity`].
///
/// A node is named by whoever owns it, which can mean a lookup that lands a
/// frame after the node itself — so a name baked into the panel at spawn time
/// would be blank, permanently, for every node.
pub fn update_panel_identities(
    nodes: Query<&NodeIdentity>,
    mut labels: Query<(&PanelIdentityLabel, &mut Text)>,
) {
    for (label, mut text) in &mut labels {
        let Ok(identity) = nodes.get(label.node) else {
            continue;
        };
        if text.0 != identity.0 {
            text.0 = identity.0.clone();
        }
    }
}

/// Keep every panel's icon in step with its node's [`PanelIcon`], falling back
/// to the fallback icon when the node doesn't override it.
///
/// Same reason as the identity above: an icon fetched over the network arrives
/// long after the node it belongs to.
pub fn update_panel_icons(
    overrides: Query<&PanelIcon>,
    mut icons: Query<(&PanelIconImage, &mut ImageNode)>,
) {
    for (icon, mut image) in &mut icons {
        let want = match overrides.get(icon.node) {
            Ok(PanelIcon(handle)) => handle,
            Err(_) => &icon.fallback,
        };
        if image.image != *want {
            image.image = want.clone();
        }
    }
}

/// Marks an expanded panel's pin button and points back at the node it pins.
#[derive(Component)]
pub struct PanelPinButton {
    pub node: Entity,
}

/// Label the pin button for what pressing it will do.
///
/// Pinning doesn't change the panel's shape, so nothing rebuilds it — without
/// this the button would keep reading "Pin" on an already-pinned panel and the
/// pin would have no visible effect at all.
pub fn update_pin_buttons(
    buttons: Query<(&PanelPinButton, &Children)>,
    pinned: Query<(), With<PanelPinned>>,
    mut labels: Query<&mut Text>,
) {
    for (button, children) in &buttons {
        let want = if pinned.contains(button.node) {
            "Unpin"
        } else {
            "Pin"
        };
        for child in children.iter() {
            if let Ok(mut label) = labels.get_mut(child)
                && label.0 != want
            {
                label.0 = want.to_string();
            }
        }
    }
}

/// A compact text button for the expanded panel's header.
fn header_button(theme: &Theme, label: &str) -> impl Bundle {
    (
        Button,
        ThemedButton,
        Hovered::default(),
        Node {
            padding: UiRect::axes(
                Val::Px(theme.metrics.space_sm),
                Val::Px(theme.metrics.space_xs),
            ),
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            border: UiRect::all(Val::Px(1.0)),
            ..default()
        },
        BackgroundColor(theme.color(Role::Surface)),
        BorderColor::all(theme.color(Role::Border)),
        ThemedBorder(Role::Border),
        children![text(
            theme,
            label.to_string(),
            theme.metrics.font_sm,
            Role::Text
        )],
    )
}

#[cfg(test)]
mod test_node_panel {
    use super::*;

    #[test]
    fn verbosity_follows_zoom() {
        // The projection scale grows as the camera pulls out, so a close-up is
        // the *most* verbose. Getting this backwards would be easy and would
        // only show up as panels that shrink when you zoom in.
        assert_eq!(verbosity_for_zoom(0.5), Verbosity::Detailed);
        assert_eq!(verbosity_for_zoom(1.0), Verbosity::Normal);
        assert_eq!(verbosity_for_zoom(2.0), Verbosity::Minimal);
    }

    /// `panel_state` with everything ordinary: visible, panels on, normal zoom.
    fn state(selected_alone: bool, pinned: bool) -> Option<PanelState> {
        panel_state(selected_alone, pinned, true, true, Verbosity::Normal)
    }

    #[test]
    fn selecting_one_node_expands_only_that_node() {
        assert_eq!(state(true, false), Some(PanelState::Expanded));
        assert_eq!(
            state(false, false),
            Some(PanelState::Collapsed(Verbosity::Normal))
        );
    }

    #[test]
    fn pin_survives_deselection_and_the_visibility_toggle() {
        assert_eq!(state(false, true), Some(PanelState::Expanded));
        assert_eq!(
            panel_state(false, true, true, false, Verbosity::Normal),
            Some(PanelState::Expanded)
        );
    }

    #[test]
    fn hiding_the_node_beats_everything() {
        // Including a pin: a pinned panel over a hidden node would be
        // describing something that isn't on screen.
        assert_eq!(
            panel_state(true, true, false, true, Verbosity::Normal),
            None
        );
    }

    #[test]
    fn the_toggle_clears_unpinned_panels() {
        assert_eq!(
            panel_state(false, false, true, false, Verbosity::Normal),
            None
        );
        assert_eq!(
            panel_state(true, false, true, false, Verbosity::Normal),
            None
        );
    }

    #[test]
    fn collapsed_panels_carry_the_current_verbosity() {
        assert_eq!(
            panel_state(false, false, true, true, Verbosity::Minimal),
            Some(PanelState::Collapsed(Verbosity::Minimal))
        );
        assert_eq!(
            panel_state(false, false, true, true, Verbosity::Detailed),
            Some(PanelState::Collapsed(Verbosity::Detailed))
        );
    }

    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A panel that counts what the host asks of it.
    #[derive(Default)]
    struct Counting {
        summaries: AtomicUsize,
        details: AtomicUsize,
        collapses: AtomicUsize,
    }

    impl Counting {
        /// How many summaries were built, how many details, and how many
        /// details were torn down.
        fn counts(&self) -> [usize; 3] {
            [&self.summaries, &self.details, &self.collapses]
                .map(|count| count.load(Ordering::Relaxed))
        }
    }

    impl NodePanel for Counting {
        fn build_summary(&self, _: &mut PanelCtx) {
            self.summaries.fetch_add(1, Ordering::Relaxed);
        }

        fn build_detail(&self, _: &mut PanelCtx) {
            self.details.fetch_add(1, Ordering::Relaxed);
        }

        fn on_collapse(&self, _: &mut Commands, _: PanelTarget) {
            self.collapses.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// The host in a world without a window, and the panel it calls into.
    fn app() -> (App, Arc<Counting>) {
        let panel = Arc::new(Counting::default());
        let mut app = App::new();
        app.init_resource::<Theme>()
            .init_resource::<PanelsVisible>()
            .init_resource::<PanelVerbosity>()
            .init_resource::<SheetHeldBack>()
            .init_resource::<Assets<Image>>()
            .init_resource::<IconCache>()
            .insert_resource(ActiveNodePanel {
                key: "first".to_string(),
                panel: Some(panel.clone()),
                fallback_icon: None,
            })
            .add_systems(Update, manage_node_panels);
        (app, panel)
    }

    fn spawn_node(app: &mut App) -> Entity {
        app.world_mut()
            .spawn((NodeHitbox::from_diameter(100.0), Visibility::Inherited))
            .id()
    }

    /// Every panel there is: its root, its node and its shape.
    fn panels(app: &mut App) -> Vec<(Entity, Entity, PanelState)> {
        let world = app.world_mut();
        world
            .query::<(Entity, &NodePanelUi)>()
            .iter(world)
            .map(|(root, panel)| (root, panel.node, panel.state))
            .collect()
    }

    #[test]
    fn a_panel_is_built_once_and_then_left_alone() {
        let (mut app, panel) = app();
        let node = spawn_node(&mut app);
        let hidden = spawn_node(&mut app);
        app.world_mut()
            .entity_mut(hidden)
            .insert(Visibility::Hidden);
        app.update();

        let built = panels(&mut app);
        assert_eq!(built.len(), 1, "{built:?}");
        assert_eq!(
            (built[0].1, built[0].2),
            (node, PanelState::Collapsed(Verbosity::Normal))
        );

        app.update();
        assert_eq!(panels(&mut app), built);
        assert_eq!(panel.counts(), [1, 0, 0]);
    }

    #[test]
    fn a_panel_of_either_shape_keeps_clear_of_its_node() {
        let (mut app, _) = app();
        spawn_node(&mut app);
        let pinned = spawn_node(&mut app);
        app.world_mut().entity_mut(pinned).insert(PanelPinned);
        app.update();

        // A card and a detail, and neither may ride up over its node when the
        // camera pushes in.
        let built = panels(&mut app);
        assert_eq!(built.len(), 2, "{built:?}");
        for (root, _, state) in built {
            assert!(app.world().get::<ClearsTarget>(root).is_some(), "{state:?}");
        }
    }

    #[test]
    fn a_panel_that_changes_shape_is_replaced_in_the_same_frame() {
        let (mut app, panel) = app();
        let node = spawn_node(&mut app);
        app.update();
        let card = panels(&mut app);

        // One frame takes the card away and puts the detail in its place: the
        // node is never without a panel, and never has two.
        app.world_mut().entity_mut(node).insert(Selected);
        app.update();
        let expanded = panels(&mut app);
        assert_eq!(expanded.len(), 1, "{expanded:?}");
        assert_ne!(expanded[0].0, card[0].0);
        assert_eq!(expanded[0].2, PanelState::Expanded);
        assert_eq!(panel.counts(), [1, 1, 0]);

        // The zoom band is nothing to an expanded panel. Rebuilding it would
        // restart whatever it is showing.
        app.world_mut().resource_mut::<PanelVerbosity>().0 = Verbosity::Minimal;
        app.update();
        assert_eq!(panels(&mut app), expanded);
        assert_eq!(panel.counts(), [1, 1, 0]);

        // Deselected, the detail is torn down and the card comes back at the
        // band the camera is in now.
        app.world_mut().entity_mut(node).remove::<Selected>();
        app.update();
        let collapsed = panels(&mut app);
        assert_eq!(collapsed.len(), 1, "{collapsed:?}");
        assert_eq!(collapsed[0].2, PanelState::Collapsed(Verbosity::Minimal));
        assert_eq!(panel.counts(), [2, 1, 1]);

        // And a card is rebuilt for a new band.
        app.world_mut().resource_mut::<PanelVerbosity>().0 = Verbosity::Detailed;
        app.update();
        let detailed = panels(&mut app);
        assert_eq!(detailed.len(), 1, "{detailed:?}");
        assert_eq!(detailed[0].2, PanelState::Collapsed(Verbosity::Detailed));
        assert_eq!(panel.counts(), [3, 1, 1]);
    }

    #[test]
    fn a_sheet_held_back_leaves_the_card_until_it_is_let_go() {
        use bevy::window::WindowResolution;

        for (width, held) in [
            (400, PanelState::Collapsed(Verbosity::Normal)),
            // With room beside the node there is no sheet to hold back.
            (1280, PanelState::Expanded),
        ] {
            let (mut app, _) = app();
            app.world_mut().spawn((
                Window {
                    resolution: WindowResolution::new(width, 800),
                    ..default()
                },
                PrimaryWindow,
            ));
            app.insert_resource(SheetHeldBack(true));
            let node = spawn_node(&mut app);
            app.world_mut().entity_mut(node).insert(Selected);
            app.update();
            assert_eq!(panels(&mut app)[0].2, held, "{width}");

            app.insert_resource(SheetHeldBack(false));
            app.update();
            assert_eq!(panels(&mut app)[0].2, PanelState::Expanded, "{width}");
        }
    }

    #[test]
    fn an_open_panel_is_a_sheet_only_while_the_window_is_narrow() {
        let (mut app, panel) = app();
        let window = app
            .world_mut()
            .spawn((Window::default(), PrimaryWindow))
            .id();
        let node = spawn_node(&mut app);
        app.world_mut().entity_mut(node).insert(Selected);

        let mut root = None;
        for width in [1280.0, 400.0, 1280.0] {
            app.world_mut()
                .get_mut::<Window>(window)
                .unwrap()
                .resolution
                .set(width, 800.0);
            app.update();

            // The same panel throughout: building it again would restart
            // whatever it is showing.
            let (built, ..) = panels(&mut app)[0];
            assert_eq!(*root.get_or_insert(built), built, "{width}");
            assert_eq!(panel.counts(), [0, 1, 0], "{width}");

            let sheet = width < MOBILE_WIDTH;
            let built = app.world().entity(built);
            assert_eq!(built.contains::<ModalRoot>(), sheet, "{width}");
            assert_eq!(built.contains::<WorldAnchored>(), !sheet, "{width}");
            assert_eq!(built.contains::<ClearsTarget>(), !sheet, "{width}");
            let across = if sheet {
                Val::Percent(100.0)
            } else {
                Val::Px(EXPANDED_WIDTH)
            };
            assert_eq!(built.get::<Node>().unwrap().width, across, "{width}");

            // Following its node leaves a floating panel moved, or hidden, and
            // a sheet can be neither.
            if sheet {
                assert_eq!(built.get::<UiTransform>().unwrap().translation, Val2::ZERO);
                assert_eq!(built.get::<Visibility>().unwrap(), Visibility::Inherited);
            }
            let mut built = app.world_mut().entity_mut(root.unwrap());
            built.insert((
                UiTransform::from_translation(Val2::px(300.0, 200.0)),
                Visibility::Hidden,
            ));
        }
    }

    #[test]
    fn a_long_name_leaves_the_buttons_inside_the_panel() {
        use bevy::camera::{ComputedCameraValues, RenderTargetInfo};
        use bevy::input::InputPlugin;
        use bevy::picking::DefaultPickingPlugins;
        use bevy::text::TextPlugin;
        use bevy::ui::{UiGlobalTransform, UiPlugin};
        use bevy::window::WindowResolution;

        for (width, name, wraps) in [
            (1280, "x".repeat(90), true),
            (400, "x".repeat(90), true),
            (1280, "web server".to_string(), false),
            (400, "web server".to_string(), false),
        ] {
            let (mut app, _) = app();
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
            .add_plugins((TextPlugin, UiPlugin));
            app.world_mut().spawn((
                Window {
                    resolution: WindowResolution::new(width, 800),
                    ..default()
                },
                PrimaryWindow,
            ));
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
            let node = spawn_node(&mut app);
            app.world_mut()
                .entity_mut(node)
                .insert((Selected, NodeIdentity(name)));
            app.update();
            app.update();

            let (root, ..) = panels(&mut app)[0];
            let world = app.world_mut();
            let across = |entity: EntityRef| {
                let middle = entity.get::<UiGlobalTransform>().unwrap().translation.x;
                let half = entity.get::<ComputedNode>().unwrap().size.x / 2.0;
                (middle - half, middle + half)
            };
            let (left, right) = across(world.entity(root));
            assert!(right - left > 300.0, "{width}: {left} to {right}");
            let buttons: Vec<(f32, f32)> = world
                .query_filtered::<EntityRef, With<Button>>()
                .iter(world)
                .map(across)
                .collect();
            assert_eq!(buttons.len(), 2);
            let name = world
                .query_filtered::<EntityRef, With<PanelIdentityLabel>>()
                .single(world)
                .unwrap();
            let lines =
                name.get::<ComputedNode>().unwrap().size.y / Theme::default().metrics.font_lg;
            // A line is a little taller than its font. Ninety characters are
            // two or three of them, not ninety.
            assert_eq!(lines > 2.0, wraps, "{width}: {lines} lines");
            assert!(lines < 6.0, "{width}: {lines} lines");
            let name = across(name);
            for button in buttons {
                assert!(
                    name.1 <= button.0 && button.0 < button.1 && button.1 <= right,
                    "{width}: {button:?} beside {name:?} in {left} to {right}"
                );
            }
        }
    }

    #[test]
    fn a_node_far_off_the_window_has_no_card() {
        use bevy::camera::{CameraProjection, ComputedCameraValues, RenderTargetInfo};

        let (mut app, panel) = app();
        // A world view through a 1280x720 window, looking at the origin: the
        // right edge is 640 world units out.
        let mut projection = OrthographicProjection::default_2d();
        projection.update(1280.0, 720.0);
        app.world_mut().spawn((
            Camera {
                computed: ComputedCameraValues {
                    clip_from_view: projection.get_clip_from_view(),
                    target_info: Some(RenderTargetInfo {
                        physical_size: UVec2::new(1280, 720),
                        scale_factor: 1.0,
                    }),
                    ..default()
                },
                ..default()
            },
            GlobalTransform::IDENTITY,
            WorldView,
        ));
        let node_at = |app: &mut App, x: f32| {
            let node = spawn_node(app);
            app.world_mut()
                .entity_mut(node)
                .insert(GlobalTransform::from_xyz(x, 0.0, 0.0));
            node
        };
        let move_to = |app: &mut App, node: Entity, x: f32| {
            *app.world_mut().get_mut::<GlobalTransform>(node).unwrap() =
                GlobalTransform::from_xyz(x, 0.0, 0.0);
            app.update();
        };
        let on = node_at(&mut app, 0.0);
        let near = node_at(&mut app, 640.0 + CARD_BUILD_MARGIN - 10.0);
        let far = node_at(&mut app, 640.0 + CARD_BUILD_MARGIN + 10.0);
        let pinned = node_at(&mut app, 5000.0);
        app.world_mut().entity_mut(pinned).insert(PanelPinned);
        app.update();

        // Cards for what is on the window or close to it, and the pinned
        // panel wherever its node is: it is kept on the window.
        let mut built: Vec<_> = panels(&mut app).iter().map(|p| (p.1, p.2)).collect();
        built.sort_by_key(|p| p.0);
        let mut want = vec![
            (on, PanelState::Collapsed(Verbosity::Normal)),
            (near, PanelState::Collapsed(Verbosity::Normal)),
            (pinned, PanelState::Expanded),
        ];
        want.sort_by_key(|p| p.0);
        assert_eq!(built, want);
        assert_eq!(panel.counts(), [2, 1, 0]);

        // Coming close, the far node is given its card.
        move_to(&mut app, far, 640.0 + CARD_BUILD_MARGIN - 10.0);
        assert!(panels(&mut app).iter().any(|p| p.1 == far));
        assert_eq!(panel.counts(), [3, 1, 0]);

        // Going back out past where it was built, it keeps it, so a node on
        // the line isn't given a new card every other frame...
        move_to(&mut app, far, 640.0 + CARD_RETIRE_MARGIN - 10.0);
        assert!(panels(&mut app).iter().any(|p| p.1 == far));
        // ...until it is further out still.
        move_to(&mut app, far, 640.0 + CARD_RETIRE_MARGIN + 10.0);
        assert!(panels(&mut app).iter().all(|p| p.1 != far));
        assert_eq!(panel.counts(), [3, 1, 0]);
    }

    #[test]
    fn a_new_key_rebuilds_every_panel_and_a_lost_node_retires_its_own() {
        let (mut app, first) = app();
        let card = spawn_node(&mut app);
        let pinned = spawn_node(&mut app);
        app.world_mut().entity_mut(pinned).insert(PanelPinned);
        app.update();
        let before = panels(&mut app);
        assert_eq!(before.len(), 2, "{before:?}");
        assert_eq!(first.counts(), [1, 1, 0]);

        let second = Arc::new(Counting::default());
        *app.world_mut().resource_mut::<ActiveNodePanel>() = ActiveNodePanel {
            key: "second".to_string(),
            panel: Some(second.clone()),
            fallback_icon: None,
        };
        app.update();
        let after = panels(&mut app);
        assert_eq!(after.len(), 2, "{after:?}");
        assert!(
            after
                .iter()
                .all(|panel| before.iter().all(|old| old.0 != panel.0)),
            "{before:?} {after:?}"
        );
        // The detail is torn down by the panel that built it, not by the one
        // that is active now.
        assert_eq!(first.counts(), [1, 1, 1]);
        assert_eq!(second.counts(), [1, 1, 0]);

        app.world_mut().entity_mut(card).despawn();
        app.world_mut().entity_mut(pinned).despawn();
        app.update();
        assert!(panels(&mut app).is_empty());
        assert_eq!(second.counts(), [1, 1, 1]);
    }
}
