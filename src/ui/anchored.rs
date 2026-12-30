//! World-anchored UI: position a UI node so it tracks a world entity on screen.
//!
//! Used for node panels (and, later, anything else that floats next to a graph
//! node).
//! The node's [`UiTransform`] follows the target's projected screen position
//! each frame; the node is hidden when the target is off-screen.

use crate::node::{NodeHitbox, WorldView};
use crate::ui::theme::{Role, Theme, ThemedBg, ThemedBorder};
use crate::ui::z;
use bevy::image::Image;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;

/// Anchor a UI node to a world entity's on-screen position, plus a screen-space
/// offset.
///
/// The node should use `position_type: Absolute` and leave `left` and `top`
/// alone: it is laid out in the window's top left corner and moved from there
/// by its [`UiTransform`], which this takes over.
#[derive(Component)]
pub struct WorldAnchored {
    /// The world entity to follow.
    pub target: Entity,
    /// Screen-space offset applied after centering horizontally on the target.
    pub offset: Vec2,
    /// Keep the node fully on screen, sliding it back inside the viewport when
    /// following the target exactly would push it out.
    ///
    /// Off for small cards, where a few pixels of drift would read as the card
    /// having come loose from its node; on for anything large enough that
    /// running off the edge would hide real content.
    pub clamp: bool,
}

/// How far under its target's lower edge a [`ClearsTarget`] node starts at the
/// least, in logical pixels.
const CLEARANCE: f32 = 4.0;

/// Keeps a [`WorldAnchored`] node from riding up over the node it hangs under.
///
/// [`WorldAnchored::offset`] is in screen pixels and the target is drawn in
/// world units, so an offset that puts a card just under its target from afar
/// puts it on top of the target once the camera pushes in. A node with this
/// marker also starts no higher than [`CLEARANCE`] pixels under the target's
/// lower edge, which is its [`NodeHitbox`] radius below its center, wherever
/// that lands on screen. A target without a hitbox has no edge to keep clear
/// of, and the offset alone decides.
///
/// Near the bottom of the window there may be no room under the target for a
/// node that is kept on screen ([`WorldAnchored::clamp`]). It goes above the
/// target then, or beside it, so the target can still be seen and clicked.
#[derive(Component)]
pub struct ClearsTarget;

/// How far under the middle of its target a [`ClearsTarget`] node starts, in
/// logical pixels: `offset` pixels, or just clear of the target's lower edge
/// where a target of this `radius`, seen at `scale` world units to the pixel,
/// reaches further than that.
///
/// This is where [`update_world_anchored`] puts such a node, for whatever has
/// to know what part of the world a card is drawn over.
pub fn top_under(offset: f32, radius: f32, scale: f32) -> f32 {
    offset.max(radius / scale + CLEARANCE)
}

/// The chrome shared by every card that floats beside a world entity: an
/// absolutely positioned, themed row anchored under `target`.
///
/// Collapsed node panels build on this, so every kind of node gets the same card
/// without each caller rebuilding it. `padding` is a parameter because a card
/// shrinks with the world view's zoom, and the border and fill should not.
pub fn anchored_card(theme: &Theme, target: Entity, offset: Vec2, padding: f32) -> impl Bundle {
    (
        WorldAnchored {
            target,
            offset,
            clamp: false,
        },
        GlobalZIndex(z::ANCHORED),
        Node {
            position_type: PositionType::Absolute,
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            column_gap: Val::Px(padding),
            padding: UiRect::all(Val::Px(padding)),
            border: UiRect::all(Val::Px(1.0)),
            ..default()
        },
        BackgroundColor(theme.color(Role::Panel)),
        ThemedBg(Role::Panel),
        BorderColor::all(theme.color(Role::Border)),
        ThemedBorder(Role::Border),
    )
}

/// A square icon sized for an [`anchored_card`].
pub fn card_icon(image: Handle<Image>, px: f32) -> impl Bundle {
    (
        ImageNode::new(image),
        Node {
            width: Val::Px(px),
            height: Val::Px(px),
            // A long name beside it doesn't squeeze it.
            flex_shrink: 0.0,
            ..default()
        },
    )
}

/// Plugin that runs [`update_world_anchored`] before UI layout.
pub struct AnchoredPlugin;

impl Plugin for AnchoredPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            PostUpdate,
            update_world_anchored.before(bevy::ui::UiSystems::Layout),
        );
    }
}

/// How far a node kept on screen stays from the window's edges, in logical
/// pixels.
const MARGIN: f32 = 8.0;

/// Where a node of `size` goes in `viewport`, given that it wants to be at
/// `wanted`: there, or as near to it as keeps it on screen.
///
/// If that puts it over `target`, the center and radius of what it has to
/// clear, it goes above the target instead, or to the right or the left of it,
/// whichever is the first with room. Where none has, it covers the target.
fn keep_on_screen(wanted: Vec2, size: Vec2, viewport: Vec2, target: Option<(Vec2, f32)>) -> Vec2 {
    let margin = Vec2::splat(MARGIN);
    // `max` keeps a node larger than the viewport pinned to the top left
    // rather than flipped past it.
    let limit = (viewport - size - margin).max(margin);
    let clamped = wanted.clamp(margin, limit);

    let Some((center, radius)) = target else {
        return clamped;
    };
    let reach = Vec2::splat(radius + CLEARANCE);
    // Where it would touch the target from above and the left, and from the
    // right.
    let before = center - reach - size;
    let after = center + reach;
    let covers = clamped.cmpgt(before).all() && clamped.cmplt(after).all();
    if !covers {
        clamped
    } else if before.y >= margin.y {
        Vec2::new(clamped.x, before.y)
    } else if after.x <= limit.x {
        Vec2::new(after.x, clamped.y)
    } else if before.x >= margin.x {
        Vec2::new(before.x, clamped.y)
    } else {
        clamped
    }
}

/// Project each anchored node's target to screen space and reposition it.
pub fn update_world_anchored(
    camera: Query<(&Camera, &GlobalTransform), With<WorldView>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    targets: Query<(&GlobalTransform, Option<&NodeHitbox>)>,
    mut anchored: Query<(
        &WorldAnchored,
        Has<ClearsTarget>,
        &mut UiTransform,
        &mut Visibility,
        &ComputedNode,
    )>,
) {
    let Ok((camera, camera_transform)) = camera.single() else {
        return;
    };
    let viewport = windows
        .single()
        .ok()
        .map(|window| Vec2::new(window.width(), window.height()));

    // A node is moved by its transform rather than by its `left` and `top`:
    // `bevy_ui` lays a tree out again whenever its `Node` changes, and where a
    // card is makes no difference to what is in it. Every card moves in every
    // frame of a pan or a zoom.
    for (anchor, clears_target, mut transform, mut visibility, computed) in &mut anchored {
        let Ok((target, hitbox)) = targets.get(anchor.target) else {
            visibility.set_if_neq(Visibility::Hidden);
            continue;
        };
        match camera.world_to_viewport(camera_transform, target.translation()) {
            Ok(screen) => {
                let size = computed.size() * computed.inverse_scale_factor();
                let mut position = Vec2::new(
                    screen.x - size.x / 2.0 + anchor.offset.x,
                    screen.y + anchor.offset.y,
                );
                // The offset is the same number of pixels at every zoom, and
                // the target isn't: pushed in, its lower edge passes the offset.
                let mut to_clear = None;
                if clears_target
                    && let Some(hitbox) = hitbox
                    && let Ok(edge) = camera.world_to_viewport(
                        camera_transform,
                        target.translation() - Vec3::Y * hitbox.radius,
                    )
                {
                    position.y = position.y.max(edge.y + CLEARANCE);
                    to_clear = Some((screen, edge.y - screen.y));
                }
                // After offsetting, so a panel whose node sits at the edge
                // slides inward instead of hanging half off the window.
                if anchor.clamp
                    && let Some(viewport) = viewport
                {
                    position = keep_on_screen(position, size, viewport, to_clear);
                }
                // bevy_ui draws every visible node, on the window or not, and
                // a zoomed-in estate keeps most of its cards off it. One that
                // is wholly outside is hidden, and left where it was: it is
                // moved again when it comes back.
                if let Some(view) = camera.logical_viewport_size()
                    && (position.x >= view.x
                        || position.y >= view.y
                        || position.x + size.x <= 0.0
                        || position.y + size.y <= 0.0)
                {
                    visibility.set_if_neq(Visibility::Hidden);
                    continue;
                }
                // On a whole pixel, the one the layout would have rounded
                // `left` and `top` to: text set between two is blurred.
                let pixel = computed.inverse_scale_factor();
                let position = (position / pixel + 0.5).floor() * pixel;
                let translation = Val2::px(position.x, position.y);
                if transform.translation != translation {
                    transform.translation = translation;
                }
                visibility.set_if_neq(Visibility::Inherited);
            }
            Err(_) => {
                visibility.set_if_neq(Visibility::Hidden);
            }
        }
    }
}

#[cfg(test)]
mod test_anchored {
    use super::*;
    use bevy::camera::{CameraProjection, ComputedCameraValues, RenderTargetInfo};

    /// How many anchored nodes the last `update_world_anchored` wrote to.
    #[derive(Resource, Default)]
    struct Moved(usize);

    /// How many anchored nodes the last frame left for `bevy_ui` to lay out
    /// again, which is every one whose `Node` changed.
    #[derive(Resource, Default)]
    struct LaidOut(usize);

    type Written = Or<(Changed<UiTransform>, Changed<Visibility>)>;

    fn count_moved(
        mut moved: ResMut<Moved>,
        mut laid_out: ResMut<LaidOut>,
        written: Query<(), (With<WorldAnchored>, Written)>,
        styled: Query<(), (With<WorldAnchored>, Changed<Node>)>,
    ) {
        moved.0 = written.iter().count();
        laid_out.0 = styled.iter().count();
    }

    /// A world view camera looking at the origin through a 1280x720 window,
    /// computed the way the camera systems would have left it.
    fn app() -> App {
        app_at(1.0)
    }

    /// The same, with the camera pushed in (`scale` under 1) or pulled out.
    fn app_at(scale: f32) -> App {
        let mut app = App::new();
        app.init_resource::<Moved>()
            .init_resource::<LaidOut>()
            .add_systems(Update, (update_world_anchored, count_moved).chain());

        let mut projection = OrthographicProjection::default_2d();
        projection.scale = scale;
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
        app
    }

    /// A target at `(x, y)` and a card anchored 55 pixels under it.
    fn spawn_card(app: &mut App, x: f32, y: f32) -> (Entity, Entity) {
        let target = app
            .world_mut()
            .spawn(GlobalTransform::from_xyz(x, y, 0.0))
            .id();
        let card = app
            .world_mut()
            .spawn((
                WorldAnchored {
                    target,
                    offset: Vec2::new(0.0, 55.0),
                    clamp: false,
                },
                Node::default(),
                Visibility::Inherited,
            ))
            .id();
        (target, card)
    }

    fn place(app: &App, card: Entity) -> (Val, Val, Visibility) {
        let at = app.world().get::<UiTransform>(card).unwrap().translation;
        let visibility = app.world().get::<Visibility>(card).unwrap();
        (at.x, at.y, *visibility)
    }

    #[test]
    fn a_card_follows_its_target_and_is_otherwise_left_alone() {
        let mut app = app();
        // Right of and above the middle of the world, so right of and above the
        // middle of the window.
        let (target, card) = spawn_card(&mut app, 100.0, 50.0);
        app.update();
        assert_eq!(
            place(&app, card),
            (Val::Px(740.0), Val::Px(365.0), Visibility::Inherited)
        );

        // Nothing moved, so nothing is written: a `Node` that changes has its
        // tree laid out again.
        app.update();
        assert_eq!(app.world().resource::<Moved>().0, 0);

        *app.world_mut().get_mut::<GlobalTransform>(target).unwrap() =
            GlobalTransform::from_xyz(-200.0, 50.0, 0.0);
        app.update();
        assert_eq!(app.world().resource::<Moved>().0, 1);
        assert_eq!(
            place(&app, card),
            (Val::Px(440.0), Val::Px(365.0), Visibility::Inherited)
        );
        // Moving it is no reason to lay it out again: every card moves in
        // every frame of a pan.
        assert_eq!(app.world().resource::<LaidOut>().0, 0);
    }

    #[test]
    fn a_card_starts_on_a_whole_pixel() {
        // The target is 740.3 pixels across the window and the card 364.8
        // down it, at one pixel to the logical pixel and then at two.
        let at = |inverse_scale_factor: f32| {
            let mut app = app();
            let (_, card) = spawn_card(&mut app, 100.3, 50.2);
            app.world_mut().entity_mut(card).insert(ComputedNode {
                inverse_scale_factor,
                ..default()
            });
            app.update();
            place(&app, card)
        };
        assert_eq!(
            at(1.0),
            (Val::Px(740.0), Val::Px(365.0), Visibility::Inherited)
        );
        assert_eq!(
            at(0.5),
            (Val::Px(740.5), Val::Px(365.0), Visibility::Inherited)
        );
    }

    /// How far down the window `card` starts, in pixels.
    fn top(app: &App, card: Entity) -> f32 {
        match place(app, card).1 {
            Val::Px(top) => top,
            other => panic!("the card isn't placed in pixels: {other:?}"),
        }
    }

    #[test]
    fn a_card_that_clears_its_target_stays_under_it_in_a_close_up() {
        // A node 100 world units across at `(100, 50)`, a card that keeps
        // clear of it and one that doesn't, both 55 pixels under its center.
        let tops = |scale: f32| {
            let mut app = app_at(scale);
            let (target, clearing) = spawn_card(&mut app, 100.0, 50.0);
            app.world_mut()
                .entity_mut(target)
                .insert(NodeHitbox::from_diameter(100.0));
            app.world_mut().entity_mut(clearing).insert(ClearsTarget);
            let plain = app
                .world_mut()
                .spawn((
                    WorldAnchored {
                        target,
                        offset: Vec2::new(0.0, 55.0),
                        clamp: false,
                    },
                    Node::default(),
                    Visibility::Inherited,
                ))
                .id();
            app.update();
            // The node's center is 50 world units above the middle of the
            // window, and `top_under` says how far under that the clearing
            // card starts.
            let clearing = top(&app, clearing);
            let told = 360.0 - 50.0 / scale + top_under(55.0, 50.0, scale);
            assert!((clearing - told).abs() < 1e-2, "{clearing} is not {told}");
            [clearing, top(&app, plain)]
        };
        let close = |tops: [f32; 2], wanted: [f32; 2]| {
            assert!(
                tops.iter()
                    .zip(wanted)
                    .all(|(top, wanted)| (top - wanted).abs() < 1e-2),
                "{tops:?} is not {wanted:?}"
            );
        };

        // At a scale of 1 the node's lower edge is 50 pixels under its center,
        // which the offset already clears; pulled out, by more.
        close(tops(1.0), [365.0, 365.0]);
        close(tops(2.0), [390.0, 390.0]);

        // Pushed in to 0.5 the node is 200 pixels across and centered at 260:
        // its lower edge is at 360, 45 pixels past where the offset puts a
        // card. Only the card that asked to is moved under it.
        close(tops(0.5), [360.0 + CLEARANCE, 315.0]);
    }

    #[test]
    fn a_card_only_clears_a_target_that_has_an_edge() {
        let mut app = app_at(0.5);
        let (_, card) = spawn_card(&mut app, 100.0, 50.0);
        app.world_mut().entity_mut(card).insert(ClearsTarget);
        app.update();
        assert!((top(&app, card) - 315.0).abs() < 1e-2);
    }

    /// Where a panel of `size` that is kept on screen goes in a 1280x720 window,
    /// for a node 100 pixels across at `(x, y)` from the window's top left.
    fn panel_at(x: f32, y: f32, size: Vec2, clears: bool) -> (Val, Val) {
        let mut app = app();
        app.world_mut().spawn((
            Window {
                resolution: bevy::window::WindowResolution::new(1280, 720),
                ..default()
            },
            PrimaryWindow,
        ));
        let (target, panel) = spawn_card(&mut app, x - 640.0, 360.0 - y);
        app.world_mut()
            .entity_mut(target)
            .insert(NodeHitbox::from_diameter(100.0));
        let mut panel_mut = app.world_mut().entity_mut(panel);
        panel_mut.get_mut::<WorldAnchored>().unwrap().clamp = true;
        panel_mut.get_mut::<ComputedNode>().unwrap().size = size;
        if clears {
            panel_mut.insert(ClearsTarget);
        }
        app.update();
        let (left, top, visibility) = place(&app, panel);
        assert_eq!(visibility, Visibility::Inherited);
        (left, top)
    }

    #[test]
    fn a_panel_with_no_room_under_its_node_doesnt_cover_it() {
        let size = Vec2::new(420.0, 150.0);
        let px = |left: f32, top: f32| (Val::Px(left), Val::Px(top));

        // With room, under the node, slid in from the side of the window.
        assert_eq!(panel_at(640.0, 360.0, size, true), px(430.0, 415.0));
        assert_eq!(panel_at(80.0, 80.0, size, true), px(8.0, 135.0));

        // Without, above it: it ends 4 pixels over the node's upper edge.
        assert_eq!(panel_at(640.0, 640.0, size, true), px(430.0, 436.0));
        // One that doesn't ask to keep clear slides up over the node.
        assert_eq!(panel_at(640.0, 640.0, size, false), px(430.0, 562.0));

        // Too tall for either, it goes beside the node: on the right, or on
        // the left where the right has no room.
        let tall = Vec2::new(420.0, 500.0);
        assert_eq!(panel_at(640.0, 360.0, tall, true), px(694.0, 212.0));
        assert_eq!(panel_at(1000.0, 360.0, tall, true), px(526.0, 212.0));

        // A node off the bottom of the window isn't covered by a panel that
        // stays at the edge.
        assert_eq!(panel_at(640.0, 900.0, size, true), px(430.0, 562.0));

        // There is nowhere for this one to go.
        let huge = Vec2::new(1200.0, 700.0);
        assert_eq!(panel_at(640.0, 360.0, huge, true), px(40.0, 12.0));
    }

    #[test]
    fn a_card_off_the_window_is_hidden_until_it_comes_back() {
        let mut app = app();
        let (target, card) = spawn_card(&mut app, 100.0, 50.0);
        app.update();
        let move_to = |app: &mut App, x: f32, y: f32| {
            *app.world_mut().get_mut::<GlobalTransform>(target).unwrap() =
                GlobalTransform::from_xyz(x, y, 0.0);
            app.update();
        };

        // Past the right edge: hidden, and left where it was.
        move_to(&mut app, 700.0, 50.0);
        assert_eq!(
            place(&app, card),
            (Val::Px(740.0), Val::Px(365.0), Visibility::Hidden)
        );
        // Further out, nothing is written at all.
        move_to(&mut app, 900.0, 50.0);
        assert_eq!(app.world().resource::<Moved>().0, 0);

        // A card with any of it on the window is drawn: one 100 pixels wide
        // whose node is just past the left edge reaches 40 pixels in.
        app.world_mut().get_mut::<ComputedNode>(card).unwrap().size = Vec2::new(100.0, 20.0);
        move_to(&mut app, -650.0, 50.0);
        assert_eq!(
            place(&app, card),
            (Val::Px(-60.0), Val::Px(365.0), Visibility::Inherited)
        );
        // Below the bottom edge, by the 55 pixels it hangs under its node.
        move_to(&mut app, 0.0, -310.0);
        assert_eq!(place(&app, card).2, Visibility::Hidden);
        move_to(&mut app, 0.0, -300.0);
        assert_eq!(
            place(&app, card),
            (Val::Px(590.0), Val::Px(715.0), Visibility::Inherited)
        );
    }

    #[test]
    fn a_card_whose_target_is_gone_is_hidden() {
        let mut app = app();
        let (target, card) = spawn_card(&mut app, 100.0, 50.0);
        app.update();

        app.world_mut().entity_mut(target).despawn();
        app.update();
        assert_eq!(place(&app, card).2, Visibility::Hidden);

        // And stays that way without being told so every frame.
        app.update();
        assert_eq!(app.world().resource::<Moved>().0, 0);
        assert_eq!(place(&app, card).2, Visibility::Hidden);
    }
}
