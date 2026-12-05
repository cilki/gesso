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
use gesso::input::ZoomLevel;
use gesso::minimap::MinimapPlugin;
use gesso::node::{NeedsScaling, WorldView};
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

/// `render` waits at least this long before judging whether the layout has
/// settled, so icons have loaded.
const SETTLE_MIN_SECS: f32 = 1.0;
/// The layout counts as settled once every node has been on its slot for this
/// long.
const SETTLE_STILL_SECS: f32 = 0.5;
/// A layout that never settles is drawn anyway after this long.
const SETTLE_MAX_SECS: f32 = 20.0;
/// How long the fitted view is left alone before the picture, so node panels
/// have caught up with it.
const FRAMED_SECS: f32 = 0.5;
/// How long the picture may take to come back from the renderer.
const CAPTURE_MAX_SECS: f32 = 10.0;
/// The frame `render` paces itself to.
const FRAME: Duration = Duration::from_micros(16_667);
/// How far `render` may pull out to fit everything; further than the viewer's
/// zoom goes, since nobody is there to pan.
const RENDER_SCALES: std::ops::Range<f32> = 0.5..6.0;

/// The file being drawn.
#[derive(Resource)]
struct Source {
    path: PathBuf,
}

/// What is wrong with the file as last read, shown over the view.
#[derive(Resource, Default)]
struct Status(Vec<String>);

/// What `--open` and `--open-all` asked for, while the file hasn't parsed yet
/// and there is nothing to open them in.
#[derive(Resource, Default)]
struct PendingOpen(Option<OpenArgs>);

/// Marks the status banner.
#[derive(Component)]
struct StatusBanner;

/// Draw the file at `path` and keep drawing it as it changes.
pub fn view(path: PathBuf, open: OpenArgs) -> Result<ExitCode> {
    require_display()?;

    let loaded = load(&path);
    for problem in &loaded.problems {
        eprintln!("{problem}");
    }
    // A file that doesn't parse still opens the window: the banner says why,
    // and fixing the file draws it. What `--open` names can't be looked for
    // until then, so it waits for the first graph there is.
    let (graph, opened, pending) = match loaded.graph {
        Some(graph) => {
            let opened = opened(&graph, &open)?;
            (graph, opened, PendingOpen(None))
        }
        None => (Graph::default(), Opened::default(), PendingOpen(Some(open))),
    };

    let mut app = app(&path, None);
    app.insert_resource(EstateGraph::new(graph))
        .insert_resource(opened)
        .insert_resource(pending)
        .insert_resource(Status(loaded.problems))
        .insert_resource(watch(&path)?)
        .insert_resource(Source { path })
        .add_plugins(FindPlugin)
        .add_systems(Startup, spawn_hint)
        .add_systems(Update, (reload_on_change, show_status));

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
            stage: Stage::Settling { still_since: None },
            outcome: outcome.clone(),
        })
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
    let (opened, problems) = try_open(graph, open);
    match problems.into_iter().next() {
        Some(problem) => bail!(problem),
        None => Ok(opened),
    }
}

/// Open what `open` asks for in `graph`, and say what of it couldn't be.
fn try_open(graph: &Graph, open: &OpenArgs) -> (Opened, Vec<String>) {
    let mut opened = Opened::default();
    let mut problems = Vec::new();
    if open.open_all {
        opened.open_all(graph);
    }
    for path in &open.open {
        match graph.node(path) {
            None => problems.push(format!("--open {path}: there is nothing at that path")),
            Some(node) if node.children.is_empty() => {
                problems.push(format!("--open {path}: there is nothing inside it to show"))
            }
            Some(_) => {
                opened.open(graph, path);
            }
        }
    }
    (opened, problems)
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
    mut opened: ResMut<Opened>,
    mut pending: ResMut<PendingOpen>,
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

    let Loaded {
        graph: loaded_graph,
        mut problems,
    } = load(&source.path);
    // A file that no longer parses leaves the last good graph on screen.
    if let Some(loaded_graph) = loaded_graph {
        if let Some(open) = take_pending(&mut pending, &loaded_graph, &mut problems) {
            *opened = open;
        }
        *graph = EstateGraph::new(loaded_graph);
    }
    for problem in &problems {
        eprintln!("{problem}");
    }
    status.0 = problems;
}

/// Open what `--open` asked for in the first graph the file gives, if it was
/// waiting for one. A path that isn't there is one more problem with the file
/// rather than a reason to close the window.
fn take_pending(
    pending: &mut PendingOpen,
    graph: &Graph,
    problems: &mut Vec<String>,
) -> Option<Opened> {
    let open = pending.0.take()?;
    let (opened, mut refused) = try_open(graph, &open);
    problems.append(&mut refused);
    Some(opened)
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

    let lines: Vec<_> = status
        .0
        .iter()
        .map(|problem| text(&theme, problem.clone(), theme.metrics.font_md, Role::Error))
        .collect();
    commands
        .spawn((
            StatusBanner,
            GlobalZIndex(z::CHROME),
            // What it covers is still the world's to click.
            Pickable::IGNORE,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(theme.metrics.space_md),
                top: Val::Px(theme.metrics.space_md),
                max_width: Val::Percent(70.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(theme.metrics.space_xs),
                padding: UiRect::all(Val::Px(theme.metrics.space_md)),
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(theme.color(Role::Panel)),
            BorderColor::all(theme.color(Role::Error)),
        ))
        .with_children(|banner| {
            for line in lines {
                banner.spawn((line, Pickable::IGNORE));
            }
        });
}

/// Say how to get around, in the bottom-left corner.
fn spawn_hint(mut commands: Commands, theme: Res<Theme>) {
    commands.spawn((
        GlobalZIndex(z::CHROME),
        Pickable::IGNORE,
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(theme.metrics.space_md),
            bottom: Val::Px(theme.metrics.space_md),
            ..default()
        },
        children![(
            text(
                &theme,
                "Double-click a node marked +N to open it   |   Backspace closes   |   Home fits the view   |   / finds",
                theme.metrics.font_sm,
                Role::TextMuted,
            ),
            Pickable::IGNORE,
        )],
    ));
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
    /// Waiting for the layout to stop moving.
    Settling { still_since: Option<f32> },
    /// The view has been fitted; waiting for the panels to follow.
    Framed { at: f32 },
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
    mut zoom: ResMut<ZoomLevel>,
    mut exit: MessageWriter<AppExit>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut cameras: Query<(&mut Transform, &mut Projection), With<WorldView>>,
    nodes: Query<(&Transform, &Slot), (With<EstateNode>, Without<WorldView>)>,
    extent: EstateExtent,
    unscaled: Query<(), With<NeedsScaling>>,
) {
    let now = time.elapsed_secs();

    match capture.stage {
        Stage::Settling { still_since } => {
            // A node that has glided to its slot lands on it exactly.
            let arrived = nodes
                .iter()
                .all(|(transform, slot)| transform.translation.truncate() == slot.0);
            let ready = !nodes.is_empty() && unscaled.is_empty() && arrived;
            let still_since = match (ready, still_since) {
                (false, _) => None,
                (true, None) => Some(now),
                (true, since) => since,
            };
            capture.stage = Stage::Settling { still_since };

            let settled = now >= SETTLE_MIN_SECS
                && still_since.is_some_and(|since| now - since >= SETTLE_STILL_SECS);
            if !settled && now < SETTLE_MAX_SECS {
                return;
            }

            let window = windows
                .single()
                .map(|window| Vec2::new(window.width(), window.height()))
                .unwrap_or(Vec2::new(RENDER_SIZE.0 as f32, RENDER_SIZE.1 as f32));
            let fitted = extent.fit(window, RENDER_SCALES);
            if let (Some((center, scale)), Ok((mut transform, mut projection))) =
                (fitted, cameras.single_mut())
            {
                transform.translation.x = center.x;
                transform.translation.y = center.y;
                if let Projection::Orthographic(ortho) = projection.as_mut() {
                    ortho.scale = scale;
                }
                zoom.0 = scale;
            }
            capture.stage = Stage::Framed { at: now };
        }
        Stage::Framed { at } => {
            if now - at < FRAMED_SECS {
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

#[cfg(test)]
mod test_view {
    use super::*;

    fn shop() -> Graph {
        let loaded = super::super::check(
            "shop.ron",
            r#"Estate([Repository(id: "shop", components: [Component(id: "api")]), Generic(id: "db")])"#,
        );
        assert_eq!(loaded.problems, Vec::<String>::new());
        loaded.graph.unwrap()
    }

    fn pending(open: &[&str], open_all: bool) -> PendingOpen {
        PendingOpen(Some(OpenArgs {
            open: open.iter().map(|path| path.to_string()).collect(),
            open_all,
        }))
    }

    #[test]
    fn what_open_names_is_opened_once_the_file_first_parses() {
        let graph = shop();
        let mut pending = pending(&["shop"], false);
        let mut problems = Vec::new();

        let opened = take_pending(&mut pending, &graph, &mut problems).unwrap();
        assert_eq!(opened.paths(), ["shop"]);
        assert_eq!(problems, Vec::<String>::new());

        // Only the first graph: after that what is open is the user's.
        assert!(pending.0.is_none());
        assert!(take_pending(&mut pending, &graph, &mut problems).is_none());
    }

    #[test]
    fn open_all_waits_for_the_file_too() {
        let graph = shop();
        let opened = take_pending(&mut pending(&[], true), &graph, &mut Vec::new()).unwrap();
        assert_eq!(opened.paths(), ["shop"]);
    }

    #[test]
    fn a_path_that_isnt_there_is_a_problem_not_an_exit() {
        let graph = shop();
        let mut problems = vec!["shop.ron: something else".to_string()];

        let opened = take_pending(
            &mut pending(&["nope", "db", "shop"], false),
            &graph,
            &mut problems,
        )
        .unwrap();
        assert_eq!(opened.paths(), ["shop"]);
        assert_eq!(
            problems,
            [
                "shop.ron: something else",
                "--open nope: there is nothing at that path",
                "--open db: there is nothing inside it to show",
            ]
        );
    }

    #[test]
    fn a_good_file_still_refuses_a_bad_open_up_front() {
        let error = opened(
            &shop(),
            &OpenArgs {
                open: vec!["nope".to_string()],
                open_all: false,
            },
        )
        .unwrap_err();
        assert_eq!(
            error.to_string(),
            "--open nope: there is nothing at that path"
        );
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
