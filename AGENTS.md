This project aims to visualize virtual systems. It's both a standalone program
that can render .ron files in a 2D bevy graph view and a library that can be
embedded/extended in other applications. This project is just for visualization,
but other projects can extend it to actually perform actions on the virtual
estate and update it in real time.

# Layout

There are three layers, each usable without the one above it.

**The world view** draws whatever is in the Bevy world. It was extracted from
Sandpolis, which is still its main consumer (`../sandpolis`, by path
dependency), and it is a set of plugins grouped as `GessoPlugins`:

| Module | Plugin | What it does |
| --- | --- | --- |
| `world`, `input` | `WorldPlugin` | The `WorldView` camera, pan and zoom, zero-gravity physics, the F3 overlay |
| `ui` | `UiPlugin` | The `bevy_ui` toolkit: theme, input gating, icons, widgets, tables, charts, gauges |
| `node` | `NodePlugin` | Node components, `NodeBundle`/`spawn_node`, SVG scaling |
| `drag` | `SelectionPlugin` | Click to select, drag to move |
| `layout` | `LayoutPlugin` | Force-directed layout |
| `link`, `activity` | `LinkPlugin` | Links between nodes and the markers that travel along them |
| `terrain`, `terrain_layout` | `TerrainPlugin` | Regions drawn behind groups of nodes, kept from overlapping |
| `minimap` | `MinimapPlugin` | The overview in the corner |
| `node_effects` | `NodeEffectsPlugin` | Selection ring, offline scrim, credential warning |
| `node_panel` | `NodePanelPlugin` | The panel under each node |

An application adds `GessoPlugins` after `DefaultPlugins` (it keeps control of
the window, logging and the asset source) and extends the view through data:

- Spawn nodes (`node::spawn_node`), `link::Link`s and `terrain::TerrainMember`s.
  Nodes are keyed by `node::NodeId`, an opaque `u64` the application assigns.
- Insert marker components for gesso to render: `Offline`, `NeedsCredentials`,
  `PanelPinned`, `PanelIcon`, `NodeIdentity`.
- Fill node panels by implementing `ui::node_panel::NodePanel` and keeping
  `node_panel::ActiveNodePanel` pointed at it.
- Order its own systems against gesso's, which are all `pub`.

The world view has no notion of what a node _is_. Anything in it that Sandpolis
relies on has to keep behaving the way it does: new behavior goes behind a
resource whose default is the old behavior (`terrain::TerrainLabelPlacement`,
`terrain::TerrainEasing`, `node_panel::SheetHeldBack`, `input::ZoomAnchor`). The
systems that move nodes by themselves are all in the `layout::AutoLayout` set,
for an application that arranges its nodes itself to switch off.

**The estate view** (`graph`, `estate`, `estate_layout`) decides what is in the
world. `EstatePlugin` is opt-in, and Sandpolis doesn't use it. It draws a
`graph::Graph`: uniform nodes that nest, and links between nodes of the same
depth.

- This is where the conceptual layers live. A node with children starts
  _closed_; opening it swaps the node for a terrain around its children. What
  is open is the `estate::Opened` resource. (Sandpolis's "layers", a GUI mode
  per subsystem, are a different thing and stay there.)
- Anything can be reached without knowing where it is. `Graph::find` ranks the
  nodes matching a query (a name or id starting with it, then containing it,
  then the kind, then the description and detail values), and
  `estate::GoTo` opens what a node is inside, flies to it and selects it.
  `find::FindPlugin` is the box that puts the two together (`/` or Ctrl+F);
  the `gesso` viewer adds it, `render` doesn't.
- The keyboard moves the selection the way vim moves its cursor (`motion`):
  `hjkl` to the nearest node that way, `w`/`b` through the selection's
  siblings, Enter into a composite, `-` back out of it. `motion::step` is a
  pure function of the graph, what is on screen and what is selected;
  `move_selection`, part of `EstatePlugin`, reads the keys and carries it out.
  Anything else asks for a motion through `motion::MotionRequest`. On a narrow
  window the full-screen panel of what it selects has the keyboard until Escape
  puts it away (`estate::put_sheet_away`), which leaves the node selected: with
  nothing selected, the next motion would go straight back to the same node.
- A hotkey named by a character (`/`, `-`, `h`, `p`) is matched with
  `input::hotkey`, by what the key types. `KeyCode::Slash` is where a US keyboard
  has `/`, which is `-` on a German one. Read the presses even in a frame that
  won't use them, or a key typed into a field acts once the field is gone.
- `menu::MotionMenuPlugin` is the same motions as buttons, for a touch screen: a
  finger held still opens it (or a right-click), selecting the node under it.
  The buttons name their keys while `menu::KeyboardPresent`, which is a guess:
  bevy can't say whether there is a keyboard. While it is open on a narrow
  window, a selected node's full-screen panel is held back. Like the find box, the `gesso`
  viewer adds it and `render` doesn't.
- A link is drawn whenever both ends are on screen. An open composite has no
  entity of the estate's own: a link to it ends at its `TerrainRegion`, found by
  the last key of the region's path, which is the composite's.
- The plugin draws its own links (`place_links`, `draw_links`) rather than
  spawning `link::Link`s for `link::render_links`. An `EstateLink` is one
  entity, which is also the link's label. Links are drawn as arrows
  from edge to edge, stopping at a terrain's rim, with a gap for the label on
  the longest stretch. A label that would cover another or an arrowhead, or be
  over a node or under its card (which is drawn over the world, and covers more
  of it the further out the view is), moves along its link, beside it, or to
  another stretch (`place_labels`). `estate_route` routes them: across and up and down
  only, around every node (icon and card) and every terrain that isn't one of
  the ends or around one, into a node's side or top but never from underneath,
  where the card would cover the arrowhead. Links sharing a line get a lane
  each. Routing is a pure function of where things are, done again only when
  something moved; a link with no way round is drawn straight.
- `sync_estate` reconciles the world with the graph, keyed by path, so a reload
  keeps the entity of whatever is unchanged, and the estate is arranged again
  around where it was. It never runs while the left button
  is down: the selection and drag systems hold on to the entity under a press.
- Estates are arranged by `estate_layout`, and the plugin switches the force
  layout and the terrain layout off. Nothing is simulated: `arrange` is a pure
  function of the graph and what is open, so the same estate is the same
  picture every time. Siblings are rectangles (a cell for a closed node, the
  room its terrain takes for an open composite) packed on a lattice with
  linked ones side by side. Each node glides to its `Slot` and is then left
  alone. A dragged node takes its slot with it, and how far it was moved from
  where the layout put it is kept, by path, in `estate_layout::Moved`. Every
  arrangement after that is offset by the moves of a node and of everything it
  is inside, so a move survives opening, closing and reloading (as long as the
  path is still in the file), and what was moved inside a composite goes
  wherever the composite does. The layout doesn't make room for a moved node;
  the links route around it. Estate nodes are kinematic bodies, so the physics
  never moves one.

**The model** (`model`) is the typed description of a virtual estate that a
`.ron` file is written in: `Estate([ ... ])` around a flat list of `Element`s.
`Graph::build` flattens it and reports what the types can't rule out (clashing
ids, links to nothing, links across depths).

- Every model type is a plain serde struct or enum in `src/model`, because
  `build.rs` indexes that directory for the LSP. Keep to what
  [roniker](../roniker/AGENTS.md) understands: no `flatten` in enum variants, no
  `untagged`/`tag`/`transparent`, snake_case field names. Doc comments there
  are what a user reads on hover.
- Elements are newtype variants of real structs (`Element::Host(Host)`). The
  loader always enables RON's `unwrap_variant_newtypes`, so a file writes
  `Host(id: "web")` and needs no header. roniker can't be told an extension is
  on by default, so `build.rs` rewrites the index instead: each such variant is
  given its struct's fields, which is how a file sees it.
- Fields default to empty rather than being `Option`s, so a file never writes
  `Some(...)`.
- Every struct is `deny_unknown_fields`. Without it a misspelt field is
  silently dropped, and the file "works" with part of it ignored.
- Kinds are named for what a thing is, not for whose product it is: an RDS
  instance is a `Database` whose `engine` says so.
- Adding a kind: the struct (with `impl Entity`), its `Element` or `Service`
  variant (and its `cloud::Resource` variant, if a cloud provider runs such
  things), an icon in `assets/`, and a row in `SKILL.md`. Tests fail until the
  skill mentions every field and variant.

Icons live in `assets/` and are embedded in the binary (`assets::dir()`):
operating systems, protocols, device classes, accounts, software, and the
generic hexagon. An icon's `<text>` is set in the font bevy embeds (Fira Mono),
whichever generic family it asks for, so it looks the same on every machine.
`bevy_svg` can't be handed a font, so `EmbeddedDirReader` serves an SVG with
its text already turned into paths (`assets::text_as_paths`).

# The program

`src/main.rs` and `src/cli/` are the `gesso` binary, behind the default `cli`
feature (an embedder can turn it off to shed clap, notify and roniker).

```sh
gesso estate.ron                                  # the viewer; redraws when the file changes
gesso check estate.ron                            # what is wrong with it, without a window
gesso render estate.ron --screenshot estate.png   # one picture, then exit
gesso lsp                                         # language server on stdio
```

`--open PATH` and `--open-all` choose what starts out open, for the viewer and
for `render`. `render` holds itself to 60 frames a second (it doesn't wait on
the display, which may not be showing the window), waits for the estate to come
to rest, fits the view, and writes the window's contents. It waits on what it
is waiting for (the icons, the nodes, the terrains) and then counts frames,
never seconds: its terrains aren't eased (`TerrainEasing::AT_ONCE`), so nothing
in a picture takes time. It needs a display.

`SKILL.md` is the skill for having an agent model a codebase as an estate. It
has to be enough on its own: an agent following it has not read this file.

# Working on it

gesso builds on its own, with the native libraries from its nix shell:

```sh
nix-shell shell.nix --run 'cargo test'
nix-shell shell.nix --run 'cargo run -- examples/estates/homelab.ron'
nix-shell shell.nix --run 'cargo run --example basic'
```

`gesso check` runs without the shell; anything that opens a window needs it.

- `examples/basic.rs` is the smallest use of the world view alone.
  `examples/estates/*.ron` are estates, and a test loads each one.
- `estate`'s tests run the plugin in a windowless `App` (opening, closing,
  reloading, scrolling past the zoom limits), and `estate_layout`'s run the
  layout as a pure function. Neither sees a pixel. After changing how anything
  looks, render an example and look at it:

  ```sh
  nix-shell shell.nix --run \
    'cargo run -- render examples/estates/gesso.ron --open-all --screenshot /tmp/gesso.png'
  ```

- Sandpolis has to keep compiling against this crate:
  `cd ../sandpolis && nix-shell shell.nix --run 'cargo check -p sandpolis --features server,agent,client'`.

# Known gaps

- **The LSP accepts `Ssh(Ssh())`**, which gesso rejects. roniker reads a
  variant's fields written either by name or by position, and can't be told
  that only one of those is RON here. Nothing completes to that spelling.
- **The LSP only knows the types.** Clashing ids and bad links are reported by
  `gesso check` and the viewer's banner, not in the editor; roniker has no hook
  for an application's own diagnostics.
- **A link can't cross depths**, so "this component uses that bucket" has to be
  written as a link from the component's repository. That is by design, but it
  is the first thing a codebase model runs into.
- **`render` needs a display.** It captures a real window.
- **Touch.** A tap doesn't select a node, and a finger can't drag one. Holding a
  finger on a node selects it, and the menu that opens is the only way to open
  and close composites by touch.
- **World-space text doesn't scale.** Terrain names and the `+N` badges are
  sized in world units, so they are small when the view is pulled far out. Link
  labels are scaled against the camera and stay readable.

# TODO

- Extend the model further: a `Cloud` holds its resources in one flat list, with
  no level for a region, a VPC or a resource group
- Opening by zoom is a step at the zoom limit. A continuous version, where
  children are small inside their parent and grow into view, needs per-node
  scale in the layout, the terrain padding, the colliders, the panels and the
  minimap
- Let a link cross depths by drawing it to the nearest ancestor that is on
  screen, if the same-depth rule turns out to be too strict in practice
- Report `Graph::build`'s problems in the editor
- Publish gesso and switch Sandpolis to a git dependency
