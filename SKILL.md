---
name: gesso
description:
  Model a codebase and the systems it touches as a gesso estate file (.ron), so
  someone can get a high-level picture of it by opening the file in gesso.
---

# Drawing a codebase with gesso

gesso draws a _virtual estate_: a graph of entities (hosts, repositories,
databases, buckets, ...) and the links between them, read from one `.ron` file.
Your job is to read a codebase and write that file, so that someone who has
never seen the code can open it and understand what the system is made of and
what it depends on.

The picture is layered. An entity can contain others (a repository contains
components, a host contains services), and gesso shows one level at a time: the
viewer starts with only the top level and the reader opens what they want to
look inside. That is what keeps a large system readable, and it is the main
thing to get right: **each level should make sense on its own and be small
enough to take in at a glance.**

## How to work

1. **Survey.** Read the README and any architecture notes, the manifests
   (`Cargo.toml`, `package.json`, `go.mod`, `pyproject.toml`), the entry points,
   and the top-level directory layout. Then look for what the code talks to:
   configuration and environment variables (`DATABASE_URL`, `S3_BUCKET`,
   `*_API_KEY`), client libraries in the dependencies (a Postgres driver, an
   AWS SDK, a Stripe client), `docker-compose.yml`, Kubernetes manifests,
   Terraform, CI workflows, and deployment scripts.
2. **Write the top level.** One `Repository` for the codebase, and one entity
   for each thing outside it that it depends on or runs on: every database,
   bucket, queue, external API, host and account. If the code uses an S3 bucket
   for one feature, that bucket is in the picture. Link the repository to each.
3. **Open up the repository.** List its main parts as `components`: the crates,
   packages, services or top-level modules. Aim for five to nine. If there are
   more, group them, and give the big ones `components` of their own.
4. **Link within each level.** For every pair of siblings where one calls,
   imports, reads or writes the other, add a link with a label saying which.
5. **Describe.** Give every entity a one- or two-sentence `description` of what
   it is _for_. This is what the reader sees when they click a node.
6. **Check.** Run `gesso check estate.ron` and fix everything it reports. Repeat
   until it prints `ok`.
7. **Look.** Run `gesso render estate.ron --screenshot estate.png` and look at
   the image; then once more with `--open <repository id>`. If a level is a
   hairball, it has too many entities or too many links: group or prune.
8. **Hand over.** Tell the user the file's path and that `gesso estate.ron`
   opens it.

Only draw what you found evidence for. If you couldn't tell whether the code
uses something, leave it out and say so, rather than drawing a guess.

## The file

A file is `Estate([ ... ])` around a flat list of elements. An element is an
entity or a `Link`.

```ron
Estate([
    Repository(
        id: "shop",
        description: "The storefront: a web API and the worker that fulfils orders.",
        url: "https://github.com/example/shop",
        components: [
            Component(
                id: "api",
                description: "The HTTP API the storefront and the mobile app call.",
                path: "crates/api",
                components: [
                    Component(id: "auth", description: "Sessions and API keys.", path: "crates/api/src/auth"),
                    Component(id: "orders", description: "Placing and tracking orders.", path: "crates/api/src/orders"),
                ],
            ),
            Component(
                id: "worker",
                description: "Takes paid orders off the queue and hands them to the warehouse.",
                path: "crates/worker",
            ),
            Component(
                id: "store",
                name: "storage layer",
                description: "The only code that talks to the database.",
                path: "crates/store",
            ),
        ],
    ),
    Database(id: "orders-db", name: "Orders database", engine: "PostgreSQL"),
    Bucket(id: "receipts", description: "Generated PDF receipts.", provider: "AWS S3"),
    Queue(id: "paid-orders", engine: "AWS SQS"),
    Api(id: "stripe", name: "Stripe", description: "Takes payments.", url: "https://api.stripe.com"),
    Host(
        id: "web",
        description: "Where the API is deployed.",
        os: Linux,
        address: "shop.example.com",
        services: [Http(tls: true), Ssh()],
    ),

    // The top level: the repository and everything it depends on.
    Link(from: "shop", to: "orders-db", label: "reads and writes"),
    Link(from: "shop", to: "receipts", label: "worker uploads to"),
    Link(from: "shop", to: "paid-orders", label: "api enqueues, worker consumes"),
    Link(from: "shop", to: "stripe", label: "api charges through"),
    Link(from: "shop", to: "web", label: "deployed to"),

    // Inside the repository.
    Link(from: "shop/api", to: "shop/store", label: "queries through"),
    Link(from: "shop/worker", to: "shop/store", label: "queries through"),
    Link(from: "shop/api", to: "web/http", label: "served by"),

    // Inside the API.
    Link(from: "shop/api/orders", to: "shop/api/auth", label: "checks sessions with"),
])
```

### Ids and paths

Every entity has an `id`, unique among its siblings and without a `/`. An
entity's _path_ is its id prefixed by the ids of everything it is inside:
`shop`, `shop/api`, `shop/api/auth`. Links name their ends by path. A service
doesn't need an `id`; it defaults to the protocol's name (`web/http`), and only
needs one when a host has two of the same protocol.

`name` is what the reader sees and defaults to the id, so only set it when the
id isn't already a good name.

### Links stay at one depth

An entity's _depth_ is how many things it is inside: `shop` is at depth 0,
`shop/api` at depth 1. **A link may only join two entities at the same depth.**
They don't have to be inside the same thing: `shop/api` to `web/http` is fine.

So a component can't link to a top-level bucket. Put that link at the top level,
from the repository, and let the label say which component is responsible:
`Link(from: "shop", to: "receipts", label: "worker uploads to")`. `gesso check`
rejects a link that crosses depths and tells you which two ancestors to link
instead.

This is deliberate. The top level is the whole system in one view, and it has to
be complete on its own: a reader who never opens the repository should still
learn everything it depends on.

Point a link from the thing that depends to the thing depended on (`api` to
`store`), or along the way data flows. Label it with a short verb phrase read
from `from` to `to`: `reads`, `publishes to`, `deployed to`.

### Entities

All of them take `id`, and optionally `name` and `description`.

| Element      | For                                                         | Its own fields                             | Contains     |
| ------------ | ----------------------------------------------------------- | ------------------------------------------ | ------------ |
| `Repository` | A source code repository                                    | `url`                                      | `components` |
| `Component`  | A part of a codebase: crate, package, service, module       | `path` (relative to the repository root)   | `components` |
| `Database`   | A database                                                  | `engine` (`"PostgreSQL"`)                  |              |
| `Bucket`     | An object storage bucket                                    | `provider` (`"AWS S3"`)                    |              |
| `Queue`      | A message queue or topic                                    | `engine` (`"Kafka"`)                       |              |
| `Api`        | A service someone else runs that the code calls             | `url`                                      |              |
| `Host`       | A machine the code runs on or talks to                      | `os`, `class`, `address`                   | `services`   |
| `Account`    | An account on some service                                  | `service` (its domain), `username`         |              |
| `Generic`    | Anything else                                               | `kind` (a word or two), `icon`             | `children`   |
| `Link`       | A relationship (not an entity: it has no `id`)              | `from`, `to`, `label`                      |              |

`Repository`, `Database`, `Bucket`, `Queue`, `Api`, `Host` and `Account` can
only be written at the top level. A `Component` only goes inside a `Repository`
or another `Component`, and a service only inside a `Host`. `Generic` goes at
the top level or inside another `Generic`.

A host's `os` is one of `Unknown`, `Linux`, `Android`, `ArchLinux`, `NixOS`,
`Suse`, `Windows`, `MacOS`, and its `class` is `Server` (the default),
`Desktop` or `Mobile`. They pick its icon.

A host's `services` are the protocols it speaks. Each takes an optional `port`
(leave it out for the protocol's usual one), and a few have a field of their
own:

| Service   | Protocol                    | Usual port | Its own fields |
| --------- | --------------------------- | ---------- | -------------- |
| `Http`    | A web server or HTTP API    | 80, or 443 | `tls`          |
| `Ssh`     | Remote shell                | 22         |                |
| `Rdp`     | Windows remote desktop      | 3389       |                |
| `Vnc`     | VNC remote desktop          | 5900       |                |
| `Smb`     | Windows file sharing        | 445        | `shares`       |
| `Nfs`     | NFS file sharing            | 2049       | `exports`      |
| `Docker`  | A Docker daemon             | 2376       |                |
| `Libvirt` | A libvirt daemon            | 16509      |                |
| `Snmp`    | SNMP monitoring             | 161        |                |
| `Ipmi`    | A management controller     | 623        |                |
| `Rtsp`    | A video stream              | 554        |                |
| `Onvif`   | A camera's control API      | 80         |                |
| `Ups`     | A UPS (Network UPS Tools)   | 3493       |                |
| `Wol`     | Wake-on-LAN                 | 9          | `mac`          |

Use `Generic` when nothing else fits (a load balancer, a cron job, a person),
and say what it is in `kind`:

```ron
Estate([
    Generic(id: "cdn", name: "CDN", kind: "CDN", description: "Caches the static assets."),
    Generic(
        id: "cluster",
        kind: "Kubernetes cluster",
        children: [
            Generic(id: "ingress", kind: "Ingress", icon: "protocol/http.svg"),
            Generic(id: "jobs", kind: "CronJob"),
        ],
    ),
    Link(from: "cdn", to: "cluster", label: "fetches from"),
    Link(from: "cluster/ingress", to: "cluster/jobs"),
])
```

`icon` is a path to one of gesso's built-in icons: `protocol/<service>.svg` for
each service above in lower case, `software/repository.svg`, `component.svg`,
`database.svg`, `bucket.svg`, `queue.svg` and `api.svg`, `device/server.svg`,
`desktop.svg` and `mobile.svg`, and `account/account.svg`. Leave it out for a
plain hexagon.

### Syntax

The file is [RON](https://github.com/ron-rs/ron). What you need to know:

- Strings are double-quoted. `os` and `class` take bare names (`NixOS`).
- Lists are `[a, b]`. A trailing comma is fine.
- An entity with nothing set is written with empty parentheses: `Ssh()`.
- Comments are `// ...`.
- Leave a field out to get its default. Only `id`, and a link's `from` and
  `to`, are required.

## Choosing what to draw

- **The top level is the system in its surroundings.** The repository is one
  node there. Around it: what it stores data in, what it sends messages
  through, what it calls, where it runs. Five to ten nodes is typical.
- **Components follow the code's own boundaries.** Use the units the build
  system already has (workspace members, packages, deployable services). Don't
  invent a layering the code doesn't have.
- **Keep a level to nine entities or fewer.** More than that, and the reader is
  looking at a list. Group related ones under a parent `Component`.
- **Go a third level only where it earns it.** The biggest or most important
  component is worth opening up; a 200-line utility crate is not.
- **Leave out the noise.** Test helpers, generated code, vendored dependencies
  and ordinary libraries (a JSON parser, a logging crate) aren't part of the
  picture. A dependency belongs in it when it is a _system_ the code talks to.
- **Link what matters.** If everything links to a `util` component, leave those
  links out; they say nothing. A level with more links than about twice its
  entities is usually too busy.
- **Several repositories** are several `Repository` elements, linked at the top
  level.

## The commands

```sh
gesso check estate.ron                            # report problems; prints "ok" and exits 0 when clean
gesso render estate.ron --screenshot estate.png   # draw the top level into an image
gesso render estate.ron --screenshot inside.png --open shop --open shop/api
gesso render estate.ron --screenshot all.png --open-all
gesso estate.ron                                  # open the viewer (for the user)
```

`check` needs nothing but the file. `render` and the viewer open a window, so
they need a display (`WAYLAND_DISPLAY` or `DISPLAY`); if there isn't one,
`check` alone is enough to hand the file over. `render` refuses a file that
`check` would report problems in.

If `gesso` isn't installed, build it from a checkout of its repository with
`cargo install --path .`.

## Before you hand it over

- `gesso check` prints `ok`.
- Every external system the code talks to is at the top level, linked from the
  repository.
- No level has more than about nine entities.
- Every entity has a `description` that says what it is for.
- Every link has a label, or is obvious without one.
- You looked at a render of the top level and of the opened repository, and
  could explain the system from them.
