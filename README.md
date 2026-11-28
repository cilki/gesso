# gesso

gesso draws virtual systems as a 2D graph: hosts and what they serve,
repositories and what they are made of, the databases, buckets, queues and APIs
they depend on, and the links between all of them.

It is a program that draws a `.ron` file, and a [Bevy](https://bevyengine.org)
library other applications embed. It only draws; an application built on it can
act on what is drawn.

## Drawing a file

```ron
Estate([
    Host(id: "web", os: NixOS, services: [Http(tls: true), Ssh()]),
    Host(id: "db", os: ArchLinux, services: [Ssh()]),
    Repository(id: "shop", components: [Component(id: "api"), Component(id: "worker")]),
    Bucket(id: "assets"),

    Link(from: "web", to: "db", label: "queries"),
    Link(from: "shop", to: "assets", label: "uploads to"),
    Link(from: "shop/api", to: "web/http", label: "served by"),
])
```

```sh
gesso shop.ron
```

The view starts with the top level only. A node marked `+N` has N things inside
it: double-click it, or zoom in on it as far as zoom goes and keep scrolling,
and it opens into a region holding them. Zoom out as far as zoom goes and keep
scrolling, or press Backspace, to close the one opened last. Showing one level
at a time is what keeps a large system readable.

| Do                                    | With                              |
| ------------------------------------- | --------------------------------- |
| Pan                                   | drag the background, arrow keys   |
| Zoom                                  | mouse wheel                       |
| Read about a node                     | click it                          |
| Move a node                           | drag it                           |
| Open a node                           | double-click, or scroll in past the closest zoom |
| Close the last one opened             | Backspace, or scroll out past the furthest zoom  |
| Fit everything in view                | Home                              |
| Show or hide the cards under nodes    | P                                 |

The file is redrawn whenever it is saved. If it stops parsing, the last version
that did stays on screen with the error over it.

There are two examples to try in `examples/estates`.

## The file

An entity has an `id` and is addressed by its path, which is its id after the
ids of everything it is inside: `web`, `web/http`. A link joins two entities at
the same depth (a host to a host, a service to a service, on the same host or
not) and names each by path.

[SKILL.md](SKILL.md) has the whole format: every kind of entity, its fields,
and advice on what to put at each level. It is written for an agent that is
asked to model a codebase, and reads just as well for a person.

## Commands

```sh
gesso FILE                               # draw FILE, and redraw it as it changes
gesso check FILE                         # report what is wrong with FILE; needs no display
gesso render FILE --screenshot OUT.png   # draw FILE into an image and exit
gesso lsp                                # language server for estate files, on stdio
```

`--open PATH` (repeatable) and `--open-all` choose what starts out open, for
the viewer and for `render`.

`check` reports what the format itself can't rule out, such as two entities
with the same id or a link to something that doesn't exist. It exits non-zero
if it finds anything.

## Editing with completions

`gesso lsp` completes entity kinds and fields, shows their documentation on
hover, flags unknown fields and wrong types, and formats the file. Point your
editor's language server for RON at it. In [Helix](https://helix-editor.com),
`languages.toml`:

```toml
[language-server.gesso]
command = "gesso"
args = ["lsp"]

[[language]]
name = "ron"
language-servers = ["gesso"]
```

The server reads every file as an estate, so scope it to the files that are
ones if you edit other RON too. It checks the types only: run `gesso check` for
the rest.

## Building

gesso needs the libraries Bevy does (Wayland or X11, Vulkan, ALSA, udev).

```sh
cargo install --path .
```

## Embedding

`GessoPlugins` is the world view: nodes, links, terrains, pan, zoom, selection
and a panel under each node. An application spawns its own nodes into it, or
adds `EstatePlugin` and hands it a `Graph`. `examples/basic.rs` is the smallest
use, and [AGENTS.md](AGENTS.md) describes how the crate is put together.

```toml
gesso = { path = "../gesso", default-features = false }
```

The default `cli` feature is the program; a library user doesn't need it.
