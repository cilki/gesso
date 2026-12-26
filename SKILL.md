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
   `*_API_KEY`), client libraries in the dependencies (a Postgres driver, a
   Redis client, an AWS SDK, a Stripe client), `Dockerfile`s and
   `docker-compose.yml`, Kubernetes manifests and Helm charts, Terraform, CI
   workflows, reverse proxy configuration, and deployment scripts.
2. **Write the top level.** One `Repository` for the codebase, and one entity
   for each thing outside it that it depends on or runs on: every database,
   cache, bucket, queue, external API, host, cluster and account, and the
   pipeline and registry it is built and shipped through. If the code uses an
   S3 bucket for one feature, that bucket is in the picture. Link the
   repository to each.
3. **Open up the repository.** List its main parts as `components`: the crates,
   packages, services or top-level modules. Aim for five to nine. If there are
   more, group them, and give the big ones `components` of their own.
4. **Link within each level.** Among siblings, link the relationships that
   explain how the thing works: who calls whom, who reads or writes what. Not
   every dependency is one of those; see [Choosing what to draw](#choosing-what-to-draw).
5. **Describe.** Give every entity a one- or two-sentence `description` of what
   it is _for_. This is what the reader sees when they click a node. It isn't
   shown in a render, so read your descriptions over in the file.
6. **Check.** Run `gesso check estate.ron` and fix everything it reports. Repeat
   until it reports no problems.
7. **Look.** Run `gesso render estate.ron --screenshot estate.png` and look at
   the image; then once more with `--open <repository id>`. If a level is a
   hairball, it has too many entities, too many links, or labels that are too
   long: group, prune, shorten.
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
        services: [Http(tls: true), Http(id: "metrics", port: 9100), Ssh()],
    ),

    // The top level: the repository and everything it depends on.
    Link(from: "shop", to: "orders-db", label: "reads and writes"),
    Link(from: "shop", to: "receipts", label: "worker uploads to"),
    Link(from: "shop", to: "paid-orders", label: "queues orders on"),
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
needs one when a host has two of the same protocol (`web/metrics` above).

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

A link is drawn as an arrow from `from` to `to`. Point it from the thing that
depends to the thing depended on (`api` to `store`), or along the way data
flows. Label it with a verb phrase read from `from` to `to`, of **three words
at most**: `reads`, `publishes to`, `deployed to`. Labels are drawn along the
links, and long ones run into each other long before the links do.

What the reader sees of a link depends on what they have open:

- A link is only drawn while both its ends are on screen. `shop/api` to
  `web/http` appears once both `shop` and `web` are open, and not before.
- When an entity is open, links to it stop at the edge of its region. They
  still say "the repository uses the database"; which part of the repository
  is for the label, or for a link one level down.

### Entities

All of them take `id`, and optionally `name` and `description`.

The code and what it keeps its data in:

| Element      | For                                                   | Its own fields                                 | Contains     |
| ------------ | ----------------------------------------------------- | ---------------------------------------------- | ------------ |
| `Repository` | A source code repository                              | `url`                                          | `components` |
| `Component`  | A part of a codebase: crate, package, service, module | `path` (relative to the repository root)       | `components` |
| `Database`   | A database                                            | `engine` (`"PostgreSQL"`)                      |              |
| `Cache`      | A cache                                               | `engine` (`"Redis"`)                           |              |
| `Bucket`     | An object storage bucket                              | `provider` (`"AWS S3"`)                        |              |
| `Queue`      | A message queue or topic                              | `engine` (`"Kafka"`)                           |              |
| `Api`        | A service someone else runs that the code calls       | `url`                                          |              |
| `Function`   | A function a platform runs on demand (a Lambda)       | `runtime` (`"nodejs22"`), `provider`           |              |
| `Vault`      | A store of secrets                                    | `engine` (`"HashiCorp Vault"`), `secrets`      |              |
| `Volume`     | A disk, a file system, a network share                | `engine` (`"ZFS"`), `size` (`"2 TiB"`)         |              |
| `Backup`     | A job that copies data somewhere safe                 | `engine` (`"restic"`), `schedule`, `retention` |              |

How it is built and where it runs:

| Element     | For                                                  | Its own fields                                          | Contains             |
| ----------- | ---------------------------------------------------- | ------------------------------------------------------- | -------------------- |
| `Pipeline`  | The CI/CD that builds, tests and deploys it          | `provider` (`"GitHub Actions"`), `url`                  |                      |
| `Registry`  | Where builds are published: images or packages       | `registry_kind`, `url`                                  |                      |
| `Host`      | A machine the code runs on or talks to               | `os`, `class`, `address`                                | `services`, `guests` |
| `Vm`        | A virtual machine a host runs                        | `os`, `address`, `vcpus`, `memory` (`"8 GiB"`)          | `services`, `guests` |
| `Container` | A container a host runs                              | `image` (`"nextcloud:29"`)                              | `services`           |
| `Cluster`   | A Kubernetes (or Nomad, Swarm) cluster               | `distribution` (`"k3s"`), `version`                     | `namespaces`         |
| `Namespace` | A namespace of a cluster                             |                                                         | `workloads`          |
| `Workload`  | Something a cluster runs                             | `workload_kind`, `image`, `replicas`, `schedule` (cron) |                      |
| `Cloud`     | An AWS account, a GCP project, an Azure subscription | `provider` (`"AWS"`), `account`, `region`               | `resources`          |
| `Monitor`   | What watches it: metrics, logs, alerts               | `monitor_kind`, `engine` (`"Grafana"`), `url`           |                      |

The network around it, and the rest:

| Element            | For                                                        | Its own fields                               | Contains   |
| ------------------ | ---------------------------------------------------------- | -------------------------------------------- | ---------- |
| `Network`          | A LAN, VLAN, VPC, subnet or VPN                            | `cidr` (`"10.0.20.0/24"`), `vlan`, `gateway` |            |
| `Proxy`            | A load balancer, reverse proxy or CDN in front of services | `proxy_kind`, `provider` (`"Caddy"`)         |            |
| `Firewall`         | A firewall, security group or WAF                          | `engine` (`"nftables"`), `rules`             |            |
| `Domain`           | A registered domain name                                   | `registrar`, `expires`                       | `records`  |
| `Record`           | One DNS record of a domain                                 | `record_type`, `value`, `ttl` (seconds)      |            |
| `Certificate`      | A TLS certificate                                          | `issuer`, `subjects`, `expires`              |            |
| `Key`              | An SSH, signing, encryption or API key                     | `key_kind`, `fingerprint`, `expires`         |            |
| `IdentityProvider` | Where people and programs sign in (SSO, a directory)       | `engine` (`"Keycloak"`), `url`               |            |
| `Account`          | An account on some service                                 | `service` (its domain), `username`           |            |
| `Team`             | A group of people who look after something                 | `contact`                                    | `members`  |
| `Person`           | Someone who runs, owns or uses part of it                  | `role`, `contact`                            |            |
| `Subscription`     | Something paid for again and again (a SaaS plan)           | `vendor`, `plan`, `cost`, `renews`           |            |
| `Generic`          | Anything else                                              | `kind` (a word or two), `icon`               | `children` |
| `Link`             | A relationship (not an entity: it has no `id`)             | `from`, `to`, `label`                        |            |

Every field but `id` is optional and none of them is checked against anything,
so leave out what doesn't apply: a `Component` that groups several files has no
single `path`. Dates (`expires`, `renews`), sizes (`memory`, `size`) and a
`cost` are written as text, the way you'd say them.

Everything in the tables is written at the top level except what goes inside
something:

- a `Component` inside a `Repository` or another `Component`;
- a service inside a `Host`, a `Vm` or a `Container`, in its `services`;
- a `Vm` or `Container` inside a `Host` or a `Vm`, in its `guests` (a VM that
  runs Docker has containers of its own);
- a `Namespace` inside a `Cluster`, and a `Workload` inside a `Namespace`;
- a `Record` inside a `Domain`;
- a `Person` at the top level or inside a `Team`, in its `members`;
- a `Vm` also inside a `Cloud`, in its `resources`, along with anything else a
  provider runs for you: `Function`, `Cluster`, `Database`, `Cache`, `Bucket`,
  `Queue`, `Volume`, `Backup`, `Registry`, `Pipeline`, `Network`, `Firewall`,
  `Proxy`, `Domain`, `Certificate`, `Vault`, `Key`, `IdentityProvider`,
  `Monitor` and `Generic`. All of these but `Vm` can be at the top level too;
- a `Generic` also inside another `Generic`.

A host's guests sit at the same depth as its services, so a container on one
host can link to a service on another: `hypervisor/photos` to `nas/nfs`.

A `Network` doesn't contain its hosts. Link each host to the networks it is on
(`label: "on"`), or leave networks out where there is only one.

Use a `Cloud` when there is more in an account than fits at the top level, or
when there are several accounts to tell apart (production and staging, AWS and
Cloudflare):

```ron
Estate([
    Repository(id: "shop"),
    Cloud(id: "aws", name: "Production", provider: "AWS", region: "eu-central-1", resources: [
        Cluster(id: "eks", distribution: "EKS"),
        Database(id: "orders", engine: "RDS for PostgreSQL"),
        Bucket(id: "receipts", provider: "AWS S3"),
    ]),
    Link(from: "shop", to: "aws", label: "deployed to"),
    Link(from: "aws/eks", to: "aws/orders", label: "queries"),
])
```

What is inside it is a level down, so a link from the repository goes to the
cloud, and can't go to the bucket. When the code uses a handful of cloud
resources, write them at the top level instead, where the reader sees each one
and what it is for.

A host's or VM's `os` is one of `Unknown`, `Linux`, `Android`, `ArchLinux`,
`NixOS`, `Suse`, `Windows`, `MacOS`, and a host's `class` is `Server` (the
default), `Desktop` or `Mobile`. They pick a host's icon.

A few fields take one of a fixed set of bare names, and the first is the
default:

| Field           | Of         | One of                                                     |
| --------------- | ---------- | ---------------------------------------------------------- |
| `proxy_kind`    | `Proxy`    | `LoadBalancer`, `ReverseProxy`, `Cdn`                      |
| `registry_kind` | `Registry` | `Container` (images), `Package` (crates, npm, wheels)      |
| `workload_kind` | `Workload` | `Deployment`, `StatefulSet`, `DaemonSet`, `Job`, `CronJob` |
| `monitor_kind`  | `Monitor`  | `Metrics`, `Logs`, `Traces`, `Errors`, `Uptime`, `Alerts`  |
| `key_kind`      | `Key`      | `Ssh`, `Gpg`, `Signing`, `Encryption`, `Api`               |
| `record_type`   | `Record`   | `A`, `Aaaa`, `Cname`, `Mx`, `Txt`, `Ns`, `Srv`, `Caa`      |

A record's `id` is the name it is for (`www`, `@`). It has to be unique within
the domain, so when a name has several records give the others a suffix:
`@-mx`.

A `Vault`'s `secrets` and a `Certificate`'s `subjects` are lists of names:
`secrets: ["STRIPE_KEY"]`. A `Firewall`'s `rules` are a few words each:
`rules: ["443 from anywhere"]`. Never write a secret's value into the file, nor a
`Key` itself: its `fingerprint` is enough to tell it apart.

A host's `services` are the protocols it speaks. Each takes an optional `port`
(leave it out for the protocol's usual one), and a few have a field of their
own:

| Service     | Protocol                  | Usual port    | Its own fields                         |
| ----------- | ------------------------- | ------------- | -------------------------------------- |
| `Http`      | A web server or HTTP API  | 80, or 443    | `tls`                                  |
| `Ssh`       | Remote shell              | 22            |                                        |
| `Rdp`       | Windows remote desktop    | 3389          |                                        |
| `Vnc`       | VNC remote desktop        | 5900          |                                        |
| `Smb`       | Windows file sharing      | 445           | `shares`                               |
| `Nfs`       | NFS file sharing          | 2049          | `exports`                              |
| `Docker`    | A Docker daemon           | 2376          |                                        |
| `Libvirt`   | A libvirt daemon          | 16509         |                                        |
| `Snmp`      | SNMP monitoring           | 161           |                                        |
| `Ipmi`      | A management controller   | 623           |                                        |
| `Rtsp`      | A video stream            | 554           |                                        |
| `Onvif`     | A camera's control API    | 80            |                                        |
| `Ups`       | A UPS (Network UPS Tools) | 3493          |                                        |
| `Wol`       | Wake-on-LAN               | 9             | `mac`                                  |
| `Dns`       | A DNS server              | 53            | `zones`                                |
| `Smtp`      | Sending and relaying mail | 25, or 465    | `tls`                                  |
| `Imap`      | Reading mailboxes         | 143, or 993   | `tls`                                  |
| `Mqtt`      | An MQTT broker            | 1883, or 8883 | `tls`, `topics`                        |
| `Wireguard` | A WireGuard VPN endpoint  | 51820         | `peers`                                |
| `Ldap`      | An LDAP directory         | 389, or 636   | `tls`, `base_dn` (`"dc=home,dc=arpa"`) |
| `Ntp`       | A time server             | 123           |                                        |
| `Postgres`  | A PostgreSQL server       | 5432          | `databases`                            |
| `Redis`     | A Redis server            | 6379          |                                        |

The second port is the one used with `tls: true`.

`Postgres` and `Redis` are the servers as a host runs them. The data the code
keeps is a top-level `Database` or `Cache` either way; draw the service too
only when the host is in the picture, and link the two levels by their
parents: `Link(from: "shop", to: "orders-db")` and
`Link(from: "orders-db", to: "db-host")`.

Here is the infrastructure side of an estate, from the code's point of view:

```ron
Estate([
    Repository(id: "shop", components: [Component(id: "api"), Component(id: "worker")]),
    Pipeline(id: "ci", provider: "GitHub Actions", description: "Tests every push; deploys main."),
    Registry(id: "images", url: "ghcr.io/example", description: "The API and worker images."),
    Cluster(
        id: "prod",
        distribution: "EKS",
        namespaces: [
            Namespace(id: "shop", workloads: [
                Workload(id: "api", image: "ghcr.io/example/api", replicas: 3),
                Workload(id: "worker", image: "ghcr.io/example/worker"),
                Workload(id: "cleanup", workload_kind: CronJob, schedule: "0 3 * * *"),
            ]),
        ],
    ),
    Cache(id: "sessions", engine: "Redis", description: "Login sessions, so the API is stateless."),
    Proxy(id: "edge", proxy_kind: Cdn, provider: "Cloudflare", description: "Caches the storefront."),
    Domain(id: "example.com", registrar: "Namecheap", records: [
        Record(id: "@", record_type: A, value: "203.0.113.10"),
        Record(id: "www", record_type: Cname, value: "example.com"),
    ]),
    Certificate(id: "tls", issuer: "Let's Encrypt", subjects: ["example.com", "*.example.com"]),
    Vault(id: "secrets", engine: "AWS Secrets Manager", secrets: ["STRIPE_KEY", "DATABASE_URL"]),
    Generic(id: "oncall", kind: "Rota", description: "Whoever is paged when the API is down."),

    Link(from: "shop", to: "ci", label: "built by"),
    Link(from: "ci", to: "images", label: "pushes to"),
    Link(from: "prod", to: "images", label: "pulls from"),
    Link(from: "shop", to: "prod", label: "deployed to"),
    Link(from: "shop", to: "sessions", label: "api stores in"),
    Link(from: "shop", to: "secrets", label: "reads"),
    Link(from: "edge", to: "prod", label: "fetches from"),
    Link(from: "example.com", to: "edge", label: "points at"),
    Link(from: "edge", to: "tls", label: "serves"),
    Link(from: "oncall", to: "prod", label: "watches"),

    // A workload is the code it runs, deployed: link it to that component one
    // level down by its parents, as above, and between workloads here.
    Link(from: "prod/shop/worker", to: "prod/shop/api", label: "calls"),
])
```

Use `Generic` when nothing else fits (a rota, a spreadsheet someone updates by
hand) and say what it is in `kind`, as `oncall` does above.

`icon` is the path of one of gesso's built-in icons. Leave it out for a plain
hexagon. The paths are:

- `protocol/http.svg`, and likewise for every other service in the table
  above, in lower case (`protocol/wireguard.svg`)
- `software/repository.svg`, `software/component.svg`,
  `software/database.svg`, `software/cache.svg`, `software/bucket.svg`,
  `software/queue.svg`, `software/api.svg`, `software/function.svg`,
  `software/pipeline.svg`, `software/registry.svg`
- `device/server.svg`, `device/desktop.svg`, `device/mobile.svg`
- `guest/vm.svg`, `guest/container.svg`
- `orchestration/cluster.svg`, `orchestration/namespace.svg`,
  `orchestration/workload.svg`, `orchestration/job.svg`
- `network/network.svg`, `network/domain.svg`, `network/record.svg`,
  `network/load-balancer.svg`, `network/reverse-proxy.svg`, `network/cdn.svg`,
  `network/firewall.svg`
- `security/certificate.svg`, `security/vault.svg`, `security/key.svg`,
  `security/identity-provider.svg`
- `cloud/cloud.svg`
- `storage/volume.svg`, `storage/backup.svg`
- `observability/monitor.svg`
- `organization/team.svg`, `organization/person.svg`,
  `organization/subscription.svg`
- `account/account.svg`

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
- **Draw what the code talks to itself.** If it reaches a model provider only
  through a proxy, the proxy is in the picture and the provider is a sentence
  in the proxy's `description`.
- **A program it runs is a system too.** For code whose job is driving other
  programs (`git`, a compiler, an agent CLI), those are what it depends on:
  draw the ones the job is about as `Generic` entities with a `kind` like
  `CLI tool`, and skip the incidental ones. The same goes for a directory or
  file it keeps its state in.
- **When the top level outgrows ten, fold the minor things together.** Helper
  tools can share one `Generic` with a `Generic` child for each, and the
  `Pipeline` and `Registry` can become a sentence in the repository's
  `description`. Keep what the system can't run without (its database, its
  queue, the cluster it runs on) as nodes of their own.
- **Draw the network when the code is about it.** A `Network`, `Domain`,
  `Certificate` or `Proxy` belongs in the picture when the repository
  configures it (an infrastructure repository, a reverse proxy's config, DNS
  in Terraform) or the code can't be understood without it. An application
  that is merely served behind a load balancer someone else runs doesn't need
  one.
- **A cluster's workloads follow what is deployed.** Give each `Namespace` the
  `Workload`s the manifests define, not one per component: two components
  shipped in one image are one workload.
- **One of several is one node.** If the code works with any one of GitHub,
  GitLab or Gitea, draw a `Generic` for "the code forge" with a child for each,
  and say in its `description` that only one is used at a time. The same goes
  for anything optional: the format has no way to mark it, so the description
  has to.
- **Components follow the code's own boundaries.** Use the units the build
  system already has (workspace members, packages, deployable services). Don't
  invent a layering the code doesn't have.
- **A flat codebase still gets grouped.** One package with thirty modules has
  no boundaries to follow, and thirty nodes is not a picture. Group the modules
  by what they are responsible for, name each group for that, and put the real
  modules inside it with their real `path`s. Say in the repository's
  `description` that the grouping is yours.
- **Keep a level to nine entities or fewer.** More than that, and the reader is
  looking at a list. Group related ones under a parent `Component`.
- **Go a third level only where it earns it.** The biggest or most important
  component is worth opening up; a 200-line utility crate is not.
- **Leave out the noise.** Test helpers, generated code, vendored dependencies
  and ordinary libraries (a JSON parser, a logging crate) aren't part of the
  picture. A dependency belongs in it when it is a _system_ the code talks to.
- **Link what matters.** A component nearly everything uses (settings, logging,
  a `util` module) doesn't need a link from each of them; those links say
  nothing and bury the ones that do. Likewise a coordinator that calls
  everything: link it to the two or three things that define what it does. A
  level with more links than about twice its entities is too busy.
- **Several repositories** are several `Repository` elements, linked at the top
  level.

## The commands

```sh
gesso check estate.ron                            # report problems, without opening a window
gesso render estate.ron --screenshot estate.png   # draw the top level into an image
gesso render estate.ron --screenshot inside.png --open shop --open shop/api
gesso render estate.ron --screenshot all.png --open-all
gesso estate.ron                                  # open the viewer (for the user)
```

`check` prints one problem per line and exits non-zero, or exits zero having
printed a summary:

```
estate.ron:14: the link from "shop/api" to "receipts" joins depth 1 to depth 0, and a link can only join entities at the same depth; link "shop" to "receipts" instead
estate.ron: 1 problem
```

```
estate.ron: ok (14 entities over 3 depths, 9 links)
```

A problem names the line its element starts on. A syntax error is reported
alone, with its line and column, because nothing after it was read: fix it and
check again.

`render` writes a 1600 by 1000 image, prints its path, and takes a few
seconds. In it, each entity is its icon with its name and kind underneath, and
`+3` beside an icon means three things are inside it. `--open` takes an
entity's path and can be repeated; opening something opens everything it is
inside as well. `--open-all` is rarely worth looking at beyond a small estate.
`render` refuses a file that `check` reports problems in.

`check` needs nothing but the file. `render` and the viewer open a window, so
they need a display (`WAYLAND_DISPLAY` or `DISPLAY`); if there isn't one,
`check` alone is enough to hand the file over.

If `gesso` isn't installed, build it from a checkout of its repository with
`cargo install --path .`.

## Before you hand it over

- `gesso check` reports no problems.
- Every external system the code talks to is at the top level, linked from the
  repository.
- Every entity has a `description` that says what it is for.
- Every link has a label of three words or fewer, or is obvious without one.
- You looked at a render of the top level and of the opened repository, and
  could explain the system from them.
