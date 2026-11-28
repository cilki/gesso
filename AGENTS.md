This project aims to visualize virtual systems. It's both a standalone program
that can render .ron files in a 2D bevy graph view and a library that can be
embedded/extended in other applications. This project is just for visualization,
but other projects can extend it to actually perform actions on the virtual
estate and update it in real time.

# Layout

The library is the world view extracted from Sandpolis, which is still its main
consumer (`../sandpolis`, by path dependency). It is a set of Bevy plugins,
grouped as `GessoPlugins`:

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

gesso has no notion of what a node _is_, and no layer concept yet. Sandpolis's
"layers" are a different thing from the conceptual layers below and stay there.

Icons generic enough to share live in `assets/` and are embedded in the binary
(`assets::dir()`): operating systems, protocols, device classes, accounts.

`examples/basic.rs` is the smallest standalone use. There is no workspace here,
so build and test through Sandpolis's, which already has Bevy compiled:

```sh
cd ../sandpolis
nix-shell shell.nix --run 'cargo test -p gesso'
nix-shell shell.nix --run 'cargo run -p gesso --example basic'
```

# TODO

- Initial implementation
  - create models (rust structs) for everything in virtual estate
    - start with hosts running protocols like http, ssh, rdp, etc
    - eventually extend out to any virtual asset: online accounts, git repos,
      AWS/GCP/Azure resources, etc.
  - entities have an svg icon and links between them
    - links are only valid between entities in the same conceptual layer
  - based on `roniker` crate
    - `gesso lsp` serves the LSP so people can edit their `.ron` files
      conveniently
  - conceptual "layers"
    - support for nested "terrains"
    - when you zoom into any composite entity, it exposes composed entities and
      the original entity turns into a "terrain"
  - SKILL that someone can point at any codebase and then have an agent generate
    a .ron file that gesso can render
    - The skill tries to model the codebase and it's interaction with virtual
      estate. For example, if a codebase uses an S3 bucket for some feature,
      then that bucket is also part of the diagram.
    - This should help someone gain a high-level understanding of a codebase
      - Our conceptual layers feature avoids showing people too much information
        at once.
