//! The viewer, and `gesso render`, which is the viewer taking one picture.

use super::{Loaded, load};
use crate::OpenArgs;
use anyhow::{Result, anyhow, bail};
use bevy::app::PluginGroupBuilder;
use bevy::asset::AssetApp;
use bevy::asset::io::{AssetSourceBuilder, AssetSourceId};
use bevy::prelude::*;
use bevy::render::RenderPlugin;
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};
use bevy::window::{PresentMode, PrimaryWindow, WindowResolution};
use gesso::GessoPlugins;
use gesso::assets::EmbeddedDirReader;
use gesso::estate::{EstateExtent, EstateGraph, EstateNode, EstatePlugin, Opened};
use gesso::estate_layout::Slot;
use gesso::find::FindPlugin;
use gesso::graph::Graph;
use gesso::menu::MotionMenuPlugin;
use gesso::minimap::{MinimapPlugin, MinimapViewport};
use gesso::node::{NeedsScaling, WorldView};
use gesso::terrain::{TerrainEasing, TerrainRegion};
use gesso::ui::theme::{Role, Theme};
use gesso::ui::widgets::text;
use gesso::ui::z;
use notify::Watcher;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long after the file last changed it is read again. Editors save in
/// several steps, and reading between them finds half a file.
const RELOAD_DELAY_SECS: f32 = 0.15;

/// The size of the picture `render` takes, in pixels.
const RENDER_SIZE: (u32, u32) = (1600, 1000);

/// How many frames in a row the estate has to have been at rest before the
/// view is fitted to it, and how many the fitted view is then left alone
/// before the picture.
///
/// Frames rather than seconds, because nothing in a picture takes time: its
/// terrains aren't eased, and everything else follows a change by a frame or
/// two. A panel is rebuilt for the zoom the view was fitted at, measured, and
/// only then put under its node; a mesh or an image reaches the renderer the
/// frame after it changes. One frame of each was enough when it was measured,
/// and the rest is margin.
const STILL_FRAMES: u32 = 4;
/// How many times the view may be fitted before the picture. Once for the
/// estate, once more for the cards built at that zoom, and one to spare for a
/// card that changed size when the zoom did.
const MAX_FITS: u32 = 3;
/// An estate that never comes to rest is drawn anyway after this long.
const SETTLE_MAX_SECS: f32 = 20.0;
/// How long the picture may take to come back from the renderer.
const CAPTURE_MAX_SECS: f32 = 10.0;
/// The frame `render` paces itself to.
const FRAME: Duration = Duration::from_micros(16_667);
/// How far `render` may pull out to fit everything; further than the viewer's
/// zoom goes, since nobody is there to pan.
const RENDER_SCALES: std::ops::Range<f32> = 0.5..6.0;

/// How many problems the banner lists. A renamed entity can leave a broken link
/// for everything that used it, and a banner listing them all covers the estate.
const BANNER_PROBLEMS: usize = 5;

/// How to get around, a piece at a time.
const HINTS: [&str; 6] = [
    "Double-click a node marked +N to open it",
    "Backspace closes",
    "Home fits the view",
    "/ finds",
    "hjkl move",
    "Right-click or hold a finger for every motion",
];

/// The file being drawn.
#[derive(Resource)]
struct Source {
    path: PathBuf,
}

/// What is wrong with the file as last read, shown over the view.
#[derive(Resource, Default)]
struct Status(Vec<String>);

/// Marks the status banner.
#[derive(Component)]
struct StatusBanner;

/// Marks the line of [`HINTS`].
#[derive(Component)]
struct HintLine;

/// Draw the file at `path` and keep drawing it as it changes.
pub fn view(path: PathBuf, open: OpenArgs) -> Result<ExitCode> {
    require_display()?;

    let loaded = load(&path);
    for problem in &loaded.problems {
        eprintln!("{problem}");
    }
    // A file that doesn't parse still opens the window: the banner says why,
    // and fixing the file draws it.
    let graph = loaded.graph.unwrap_or_default();
    let opened = opened(&graph, &open)?;

    let mut app = app(&path, None);
    app.insert_resource(EstateGraph::new(graph))
        .insert_resource(opened)
        .insert_resource(Status(loaded.problems))
        .insert_resource(watch(&path)?)
        .insert_resource(Source { path })
        .add_plugins((FindPlugin, MotionMenuPlugin))
        .add_systems(Startup, spawn_hint)
        .add_systems(Update, (reload_on_change, show_status, fit_hint));

    Ok(exit_code(app.run()))
}

/// Draw the file at `path` once, write the picture to `screenshot`, and exit.
///
/// A file with anything wrong with it is not drawn: the picture would be of
/// something other than what the file says.
pub fn render(path: PathBuf, screenshot: PathBuf, open: OpenArgs) -> Result<ExitCode> {
    check_screenshot(&screenshot)?;
    let Loaded { graph, problems } = load(&path);
    for problem in &problems {
        eprintln!("{problem}");
    }
    let Some(graph) = graph.filter(|_| problems.is_empty()) else {
        bail!("{} has problems, so it was not drawn", path.display());
    };
    if graph.nodes.is_empty() {
        bail!("{} has nothing in it to draw", path.display());
    }
    let opened = opened(&graph, &open)?;
    require_display()?;

    let outcome = Outcome::default();
    let mut app = app(&path, Some(RENDER_SIZE));
    app.insert_resource(EstateGraph::new(graph))
        .insert_resource(opened)
        .insert_resource(Capture {
            path: screenshot.clone(),
            stage: Stage::Settling { still: 0 },
            outcome: outcome.clone(),
        })
        // Nobody watches a picture being made, and the view can't be fitted to
        // a terrain that is still growing.
        .insert_resource(TerrainEasing::AT_ONCE)
        .add_systems(Update, capture)
        .add_systems(Last, pace);
    app.run();

    let outcome = outcome.0.lock().unwrap().take();
    match outcome {
        Some(Ok(())) => {
            println!("{}", screenshot.display());
            Ok(ExitCode::SUCCESS)
        }
        Some(Err(error)) => bail!("couldn't write {}: {error}", screenshot.display()),
        None => bail!("the window closed before the picture was taken"),
    }
}

/// Fail now on a picture that couldn't be written, rather than after opening
/// a window and waiting for the layout to settle.
fn check_screenshot(screenshot: &Path) -> Result<()> {
    let named = screenshot.display();
    // Some formats are known but can't hold the RGB picture `render` takes
    // (EXR and HDR want floats), so try one.
    let writable = image::ImageFormat::from_path(screenshot).is_ok_and(|format| {
        image::RgbImage::new(1, 1)
            .write_to(&mut std::io::Cursor::new(Vec::new()), format)
            .is_ok()
    });
    if !writable {
        bail!(
            "--screenshot {named}: the extension picks the kind of picture, and gesso can't \
             write one from that name; end it in .png"
        );
    }
    if let Some(directory) = screenshot.parent()
        && !directory.as_os_str().is_empty()
        && !directory.is_dir()
    {
        bail!(
            "--screenshot {named}: there is no directory {}",
            directory.display()
        );
    }
    Ok(())
}

/// The app both commands run: the world view, drawing an estate, served
/// gesso's built-in icons.
fn app(path: &Path, fixed_size: Option<(u32, u32)>) -> App {
    let title = path
        .file_name()
        .map(|name| format!("{} - gesso", name.to_string_lossy()))
        .unwrap_or_else(|| "gesso".to_string());
    let mut window = Window { title, ..default() };
    if let Some((width, height)) = fixed_size {
        window.resolution = WindowResolution::new(width, height);
        window.resizable = false;
        // A compositor that isn't showing the window never asks for a frame,
        // and waiting on the display would then wait forever. `pace` keeps
        // time instead.
        window.present_mode = PresentMode::AutoNoVsync;
    }

    // The renderer skips whatever needs a pipeline that is still compiling,
    // and until the last one is ready the window stays black. On a slow GPU
    // that outlasts `render`'s wait for the layout, and a small estate, which
    // settles at once, was captured as a black picture. Compiling each
    // pipeline on the frame that first needs it makes every frame complete.
    let render = RenderPlugin {
        synchronous_pipeline_compilation: fixed_size.is_some(),
        ..default()
    };

    let mut app = App::new();
    // Must be registered before `AssetPlugin` (part of `DefaultPlugins`).
    app.register_asset_source(
        AssetSourceId::Default,
        AssetSourceBuilder::new(|| Box::new(EmbeddedDirReader::new(vec![gesso::assets::dir()]))),
    );
    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: Some(window),
                ..default()
            })
            .set(render),
    )
    .add_plugins(world_view(fixed_size.is_some()))
    .add_plugins(EstatePlugin);
    app
}

/// The world view's plugins, for the viewer or for a `picture`.
///
/// A picture is fitted to everything there is, so the minimap has nothing to
/// add to it, and it would sit on top of whatever the layout put in that
/// corner: a node there is dimmed by the minimap's fill and has its dots
/// drawn across it.
fn world_view(picture: bool) -> PluginGroupBuilder {
    let plugins = GessoPlugins.build();
    if picture {
        plugins.disable::<MinimapPlugin>()
    } else {
        plugins
    }
}

/// What starts out open.
fn opened(graph: &Graph, open: &OpenArgs) -> Result<Opened> {
    let mut opened = Opened::default();
    if open.open_all {
        opened.open_all(graph);
    }
    for path in &open.open {
        match graph.node(path) {
            None => bail!("--open {path}: there is nothing at that path"),
            Some(node) if node.children.is_empty() => {
                bail!("--open {path}: there is nothing inside it to show")
            }
            Some(_) => {
                opened.open(graph, path);
            }
        }
    }
    Ok(opened)
}

/// Fail with something readable where opening a window would panic.
fn require_display() -> Result<()> {
    if cfg!(all(
        unix,
        not(target_os = "macos"),
        not(target_os = "android")
    )) && ["WAYLAND_DISPLAY", "DISPLAY"]
        .iter()
        // winit counts a variable set to nothing as not set.
        .all(|name| std::env::var_os(name).is_none_or(|value| value.is_empty()))
    {
        bail!(
            "there is no display to open a window on (neither WAYLAND_DISPLAY nor DISPLAY is set)"
        );
    }
    Ok(())
}

fn exit_code(exit: AppExit) -> ExitCode {
    match exit {
        AppExit::Success => ExitCode::SUCCESS,
        AppExit::Error(code) => ExitCode::from(code.get()),
    }
}

/// Changes to the directory the file is in, as they happen.
#[derive(Resource)]
struct FileWatch {
    events: Mutex<Receiver<notify::Result<notify::Event>>>,
    /// Kept only so the watch lasts as long as the app.
    _watcher: notify::RecommendedWatcher,
}

/// Watch the file at `path` for changes.
fn watch(path: &Path) -> Result<FileWatch> {
    let (sender, events) = channel();
    let mut watcher = notify::recommended_watcher(move |event| {
        // The app has gone if this fails, and so will this watcher shortly.
        let _ = sender.send(event);
    })
    .map_err(|error| anyhow!("couldn't start watching for changes: {error}"))?;

    // The directory rather than the file: an editor that saves by writing a
    // new file over the old one would leave a watch on the old one behind.
    let directory = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    watcher
        .watch(directory, notify::RecursiveMode::NonRecursive)
        .map_err(|error| anyhow!("couldn't watch {}: {error}", directory.display()))?;

    Ok(FileWatch {
        events: Mutex::new(events),
        _watcher: watcher,
    })
}

/// Read the file again shortly after it changes.
fn reload_on_change(
    time: Res<Time<Real>>,
    source: Res<Source>,
    watch: Res<FileWatch>,
    mut graph: ResMut<EstateGraph>,
    mut status: ResMut<Status>,
    mut changed_at: Local<Option<f32>>,
) {
    let name = source.path.file_name();
    let touched = watch
        .events
        .lock()
        .unwrap()
        .try_iter()
        .filter_map(|event| event.ok())
        .filter(|event| !event.kind.is_access())
        .any(|event| event.paths.iter().any(|path| path.file_name() == name));
    if touched {
        *changed_at = Some(time.elapsed_secs());
    }

    let Some(at) = *changed_at else {
        return;
    };
    if time.elapsed_secs() - at < RELOAD_DELAY_SECS {
        return;
    }
    *changed_at = None;

    let loaded = load(&source.path);
    for problem in &loaded.problems {
        eprintln!("{problem}");
    }
    // A file that no longer parses leaves the last good graph on screen.
    if let Some(loaded_graph) = loaded.graph {
        *graph = EstateGraph::new(loaded_graph);
    }
    status.0 = loaded.problems;
}

/// What the banner says about `problems`: the first few, and how many more there
/// are.
fn banner_lines(problems: &[String]) -> Vec<String> {
    let mut lines: Vec<String> = problems.iter().take(BANNER_PROBLEMS).cloned().collect();
    let more = problems.len() - lines.len();
    if more > 0 {
        lines.push(format!("and {more} more, which `gesso check` lists"));
    }
    lines
}

/// Show what is wrong with the file in the top-left corner, or nothing.
fn show_status(
    mut commands: Commands,
    theme: Res<Theme>,
    status: Res<Status>,
    banner: Query<Entity, With<StatusBanner>>,
) {
    if !status.is_changed() {
        return;
    }
    for entity in &banner {
        commands.entity(entity).despawn();
    }
    if status.0.is_empty() {
        return;
    }

    let lines: Vec<_> = banner_lines(&status.0)
        .into_iter()
        .map(|line| text(&theme, line, theme.metrics.font_md, Role::Error))
        .collect();
    let banner = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(theme.metrics.space_xs),
                padding: UiRect::all(Val::Px(theme.metrics.space_md)),
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(theme.color(Role::Panel)),
            BorderColor::all(theme.color(Role::Error)),
            // What it covers is still the world's to click.
            Pickable::IGNORE,
        ))
        .with_children(|banner| {
            for line in lines {
                banner.spawn((line, Pickable::IGNORE));
            }
        })
        .id();
    // The room there is for it. A `max_width` on the banner itself would have
    // its height worked out before its lines wrap, and they would run out of it.
    commands
        .spawn((
            StatusBanner,
            GlobalZIndex(z::CHROME),
            Pickable::IGNORE,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(theme.metrics.space_md),
                top: Val::Px(theme.metrics.space_md),
                right: Val::Percent(30.0),
                ..default()
            },
        ))
        .add_child(banner);
}

/// Say how to get around, along the bottom of the window.
fn spawn_hint(mut commands: Commands, theme: Res<Theme>) {
    commands
        .spawn((
            HintLine,
            GlobalZIndex(z::CHROME),
            Pickable::IGNORE,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(theme.metrics.space_md),
                bottom: Val::Px(theme.metrics.space_sm),
                ..default()
            },
        ))
        // As wide as the hints need, up to all of the line. Filled in, so that
        // they can be read over whatever card is behind them.
        .with_child((
            Node {
                flex_wrap: FlexWrap::Wrap,
                column_gap: Val::Px(theme.metrics.space_lg),
                padding: UiRect::axes(
                    Val::Px(theme.metrics.space_md),
                    Val::Px(theme.metrics.space_sm),
                ),
                ..default()
            },
            BackgroundColor(theme.color(Role::Panel)),
            Pickable::IGNORE,
            Children::spawn(SpawnIter(
                HINTS
                    .map(|hint| {
                        (
                            text(&theme, hint, theme.metrics.font_sm, Role::TextMuted),
                            Pickable::IGNORE,
                        )
                    })
                    .into_iter(),
            )),
        ));
}

/// End the hint where the minimap begins: what doesn't fit on one line goes on
/// the next, rather than under the minimap or out of the window.
fn fit_hint(
    theme: Res<Theme>,
    minimap: Res<MinimapViewport>,
    mut hints: Query<&mut Node, With<HintLine>>,
) {
    if !minimap.is_changed() {
        return;
    }
    for mut node in &mut hints {
        node.right =
            Val::Px(minimap.bottom_right_offset.x + minimap.width + theme.metrics.space_md);
    }
}

/// Hold `render` to the frame rate a display would, since it isn't waiting on
/// one: left to itself it would draw the same picture as fast as the machine
/// can, for as long as it waits.
fn pace(mut last_frame: Local<Option<Instant>>) {
    if let Some(last) = *last_frame {
        std::thread::sleep(FRAME.saturating_sub(last.elapsed()));
    }
    *last_frame = Some(Instant::now());
}

/// How taking the picture went, shared with the code waiting on the app.
#[derive(Clone, Default)]
struct Outcome(Arc<Mutex<Option<Result<(), String>>>>);

/// The picture `render` is on its way to taking.
#[derive(Resource)]
struct Capture {
    path: PathBuf,
    stage: Stage,
    outcome: Outcome,
}

enum Stage {
    /// Waiting for the estate to come to rest, which it has been for `still`
    /// frames.
    Settling { still: u32 },
    /// The view was fitted `frames` ago, for the `fitted`th time; waiting for
    /// the panels to follow.
    Framed { frames: u32, fitted: u32 },
    /// The picture has been asked for.
    Requested { at: f32 },
}

/// Take `render`'s picture: wait for the layout to settle, fit the view to
/// it, capture the window, and exit.
#[allow(clippy::too_many_arguments)]
fn capture(
    mut commands: Commands,
    time: Res<Time<Real>>,
    mut capture: ResMut<Capture>,
    mut exit: MessageWriter<AppExit>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut cameras: Query<(&mut Transform, &mut Projection), With<WorldView>>,
    nodes: Query<(&Transform, &Slot), (With<EstateNode>, Without<WorldView>)>,
    extent: EstateExtent,
    unscaled: Query<(), With<NeedsScaling>>,
    reshaped: Query<(), Changed<TerrainRegion>>,
) {
    let now = time.elapsed_secs();

    match capture.stage {
        Stage::Settling { still } => {
            // A node that has glided to its slot lands on it exactly, and a
            // terrain that is where its members put it isn't written to.
            let arrived = nodes
                .iter()
                .all(|(transform, slot)| transform.translation.truncate() == slot.0);
            let at_rest =
                !nodes.is_empty() && unscaled.is_empty() && arrived && reshaped.is_empty();
            let still = if at_rest { still + 1 } else { 0 };
            if still < STILL_FRAMES && now < SETTLE_MAX_SECS {
                capture.stage = Stage::Settling { still };
                return;
            }

            fit(&windows, &mut cameras, &extent);
            capture.stage = Stage::Framed {
                frames: 0,
                fitted: 1,
            };
        }
        Stage::Framed { frames, fitted } => {
            if frames < STILL_FRAMES {
                capture.stage = Stage::Framed {
                    frames: frames + 1,
                    fitted,
                };
                return;
            }
            // The cards are built for this zoom now, and the view is fitted
            // again to take them in. Until it was fitted, most nodes were off
            // the window and had none, and the rest had one for another zoom.
            if fitted < MAX_FITS && fit(&windows, &mut cameras, &extent) {
                capture.stage = Stage::Framed {
                    frames: 0,
                    fitted: fitted + 1,
                };
                return;
            }
            let path = capture.path.clone();
            let outcome = capture.outcome.clone();
            commands.spawn(Screenshot::primary_window()).observe(
                move |captured: On<ScreenshotCaptured>, mut exit: MessageWriter<AppExit>| {
                    let saved = captured
                        .image
                        .clone()
                        .try_into_dynamic()
                        .map_err(|error| error.to_string())
                        .and_then(|image| {
                            image
                                .to_rgb8()
                                .save(&path)
                                .map_err(|error| error.to_string())
                        });
                    *outcome.0.lock().unwrap() = Some(saved);
                    exit.write(AppExit::Success);
                },
            );
            capture.stage = Stage::Requested { at: now };
        }
        Stage::Requested { at } => {
            if now - at > CAPTURE_MAX_SECS {
                *capture.outcome.0.lock().unwrap() =
                    Some(Err("the renderer never returned the picture".to_string()));
                exit.write(AppExit::error());
            }
        }
    }
}

/// Fit the view to the estate. Whether that moved it by as much as a pixel.
fn fit(
    windows: &Query<&Window, With<PrimaryWindow>>,
    cameras: &mut Query<(&mut Transform, &mut Projection), With<WorldView>>,
    extent: &EstateExtent,
) -> bool {
    let window = windows
        .single()
        .map(|window| Vec2::new(window.width(), window.height()))
        .unwrap_or(Vec2::new(RENDER_SIZE.0 as f32, RENDER_SIZE.1 as f32));
    let (Some((center, scale)), Ok((mut transform, mut projection))) =
        (extent.fit(window, RENDER_SCALES), cameras.single_mut())
    else {
        return false;
    };
    let Projection::Orthographic(ortho) = projection.as_mut() else {
        return false;
    };
    let moved = transform.translation.truncate().distance(center) >= ortho.scale
        || (scale - ortho.scale).abs() * window.max_element() >= ortho.scale;
    transform.translation.x = center.x;
    transform.translation.y = center.y;
    ortho.scale = scale;
    moved
}

#[cfg(test)]
mod test_view {
    use super::*;
    use bevy::input::mouse::MouseWheel;
    use bevy::time::TimeUpdateStrategy;
    use bevy_svg::prelude::Svg;
    use gesso::input::PanningState;
    use gesso::model::Estate;
    use gesso::node_panel::ActiveNodePanel;
    use gesso::terrain::{RIM, TerrainPlugin};
    use gesso::ui::gating::UiPointerState;

    /// `render` with everything open, and neither a window nor a renderer:
    /// the estate, its terrains and `capture`, at sixty frames a second.
    fn picture(easing: TerrainEasing) -> App {
        let estate = Estate::from_ron(
            r#"Estate([
                Repository(id: "shop", components: [
                    Component(id: "api"),
                    Component(id: "worker"),
                    Component(id: "web"),
                ]),
                Bucket(id: "assets"),
            ])"#,
        )
        .unwrap();
        let (graph, problems) = Graph::build(&estate);
        assert!(problems.is_empty(), "{problems:?}");
        let mut opened = Opened::default();
        opened.open_all(&graph);

        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .insert_resource(TimeUpdateStrategy::ManualDuration(FRAME))
            .init_asset::<Svg>()
            .init_asset::<Mesh>()
            .init_asset::<ColorMaterial>()
            // The sprite plugin's doing in the program.
            .register_required_components::<Mesh2d, Visibility>()
            .add_message::<MouseWheel>()
            .init_resource::<UiPointerState>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<PanningState>()
            .init_resource::<ActiveNodePanel>()
            .add_plugins((TerrainPlugin, EstatePlugin))
            .insert_resource(easing)
            .insert_resource(EstateGraph::new(graph))
            .insert_resource(opened)
            .insert_resource(Capture {
                path: PathBuf::from("estate.png"),
                stage: Stage::Settling { still: 0 },
                outcome: Outcome::default(),
            })
            .add_systems(Update, capture);
        app
    }

    /// How far every terrain reaches, in the order of their paths.
    fn rims(app: &mut App) -> Vec<[f32; RIM]> {
        let world = app.world_mut();
        let mut regions: Vec<&TerrainRegion> =
            world.query::<&TerrainRegion>().iter(world).collect();
        regions.sort_by(|a, b| a.path.cmp(&b.path));
        regions.iter().map(|region| region.radii).collect()
    }

    #[test]
    fn the_view_is_fitted_once_the_terrains_have_stopped_growing() {
        // However they get to where they belong: `render` has them there at
        // once, and waits for them all the same.
        let mut waited = Vec::new();
        for easing in [TerrainEasing::AT_ONCE, TerrainEasing::default()] {
            let mut app = picture(easing);
            app.update();
            // The icons load, which nothing here does for them.
            let world = app.world_mut();
            let unscaled: Vec<Entity> = world
                .query_filtered::<Entity, With<NeedsScaling>>()
                .iter(world)
                .collect();
            assert!(!unscaled.is_empty());
            for icon in unscaled {
                world.entity_mut(icon).remove::<NeedsScaling>();
            }

            let mut frames = 0;
            while matches!(
                app.world().resource::<Capture>().stage,
                Stage::Settling { .. }
            ) {
                app.update();
                frames += 1;
                assert!(frames < 600, "{easing:?}: the estate never came to rest");
            }
            waited.push(frames);

            let fitted_to = rims(&mut app);
            assert!(
                fitted_to.iter().flatten().any(|radius| *radius > 150.0),
                "{easing:?}: no terrain had any growing to do: {fitted_to:?}"
            );
            for _ in 0..120 {
                app.update();
            }
            assert_eq!(rims(&mut app), fitted_to, "{easing:?}");
        }

        // At once is a few frames, and eased is a second or two.
        let [at_once, eased] = waited[..] else {
            unreachable!()
        };
        assert!(at_once <= STILL_FRAMES + 4, "{at_once}");
        assert!(eased > 30, "{eased}");
    }

    #[test]
    fn the_banner_counts_the_problems_it_has_no_room_for() {
        let problems: Vec<String> = (0..60).map(|n| format!("problem {n}")).collect();
        assert_eq!(banner_lines(&problems[..0]), Vec::<String>::new());
        assert_eq!(
            banner_lines(&problems[..BANNER_PROBLEMS]),
            problems[..BANNER_PROBLEMS]
        );
        let lines = banner_lines(&problems);
        assert_eq!(lines[..BANNER_PROBLEMS], problems[..BANNER_PROBLEMS]);
        assert_eq!(
            lines[BANNER_PROBLEMS..],
            ["and 55 more, which `gesso check` lists"]
        );
    }

    #[test]
    fn the_banner_is_as_tall_as_its_lines_come_out() {
        use bevy::camera::{ComputedCameraValues, RenderTargetInfo};
        use bevy::input::InputPlugin;
        use bevy::picking::DefaultPickingPlugins;
        use bevy::text::TextPlugin;

        for width in [1280, 400] {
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
            .add_plugins((TextPlugin, bevy::ui::UiPlugin))
            .init_resource::<Theme>()
            .insert_resource(Status(vec!["a problem that goes on ".repeat(10); 3]))
            .add_systems(Update, show_status);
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
            app.update();
            app.update();

            let world = app.world_mut();
            let heights: Vec<f32> = world
                .query_filtered::<&ComputedNode, With<Text>>()
                .iter(world)
                .map(|line| line.size.y)
                .collect();
            assert_eq!(heights.len(), 3);
            assert!(heights[0] > 30.0, "nothing wrapped: {heights:?}");
            let banner = world
                .query_filtered::<&ComputedNode, With<StatusBanner>>()
                .single(world)
                .unwrap()
                .size;
            assert!(banner.x < width as f32, "{banner} in {width}");
            assert!(
                banner.y > heights.iter().sum::<f32>(),
                "{banner} around {heights:?}"
            );
        }
    }

    #[test]
    fn the_hint_stops_short_of_the_minimap() {
        let mut app = App::new();
        app.init_resource::<Theme>()
            .init_resource::<MinimapViewport>()
            .add_systems(Startup, spawn_hint)
            .add_systems(Update, fit_hint);
        for (width, height) in [(1280.0, 720.0), (400.0, 800.0)] {
            let minimap = MinimapViewport::from_window_size(width, height);
            app.insert_resource(minimap);
            app.update();
            let world = app.world_mut();
            let node = world
                .query_filtered::<&Node, With<HintLine>>()
                .single(world)
                .unwrap();
            let Val::Px(right) = node.right else {
                panic!("the hint isn't placed in pixels: {:?}", node.right);
            };
            assert!(right > minimap.bottom_right_offset.x + minimap.width);
            assert!(right < width / 2.0, "{right} in a window {width} wide");
        }
    }

    #[test]
    fn only_the_viewer_gets_a_minimap() {
        assert!(world_view(false).enabled::<MinimapPlugin>());
        assert!(!world_view(true).enabled::<MinimapPlugin>());
    }

    #[test]
    fn a_picture_that_could_be_written_is_let_through() {
        let directory = std::env::temp_dir();
        for name in ["estate.png", "estate.PNG", "estate.jpg", "estate.webp"] {
            check_screenshot(&directory.join(name)).unwrap();
        }
        // In the directory gesso runs in.
        check_screenshot(Path::new("estate.png")).unwrap();
    }

    #[test]
    fn a_picture_that_couldnt_be_written_is_refused_before_drawing() {
        let directory = std::env::temp_dir();
        for name in [
            "estate",
            "estate.txt",
            "estate.ron",
            "estate.exr",
            "estate.hdr",
        ] {
            let error = check_screenshot(&directory.join(name)).unwrap_err();
            assert!(
                error.to_string().contains("end it in .png"),
                "{name}: {error}"
            );
        }

        let nowhere = directory.join(format!("gesso-nowhere-{}", std::process::id()));
        let error = check_screenshot(&nowhere.join("estate.png")).unwrap_err();
        assert!(
            error
                .to_string()
                .ends_with(&format!("there is no directory {}", nowhere.display())),
            "{error}"
        );
    }
}
