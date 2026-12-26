//! The model of a virtual estate: what a `.ron` file describes.
//!
//! A file is one [`Estate`], which is a flat list of [`Element`]s:
//!
//! ```ron
//! Estate([
//!     Host(id: "web", os: NixOS, services: [Http(tls: true), Ssh()]),
//!     Host(id: "db", services: [Ssh()]),
//!     Link(from: "web", to: "db", label: "queries"),
//! ])
//! ```
//!
//! Every element but [`Link`] is an _entity_: something with an id, an icon and
//! possibly other entities inside it (a host's services, a repository's
//! components). What may contain what is fixed by the types here, so a file
//! that nests the wrong thing doesn't parse.
//!
//! An entity is addressed by its _path_: its own id, prefixed by the ids of
//! everything it's inside, joined with `/` (`web/http`). Its _depth_ is how
//! many things it's inside, and a link may only join two entities at the same
//! depth. That rule is checked when the estate is turned into a
//! [`Graph`](crate::graph::Graph), along with everything else serde can't see.
//!
//! These types are also what `gesso lsp` completes and validates against, so
//! the doc comments on them are what a user reads when hovering in an editor.

use ron::value::RawValue;
use serde::{Deserialize, Serialize};
use std::fmt;

pub mod account;
pub mod cloud;
pub mod generic;
pub mod guest;
pub mod host;
pub mod network;
pub mod observability;
pub mod orchestration;
pub mod organization;
pub mod security;
pub mod service;
pub mod software;
pub mod storage;

pub use account::Account;
pub use cloud::{Cloud, Resource};
pub use generic::Generic;
pub use guest::{Container, Guest, Vm};
pub use host::{DeviceClass, Host, Os};
pub use network::{Domain, Firewall, Network, Proxy, ProxyKind, Record, RecordType};
pub use observability::{Monitor, MonitorKind};
pub use orchestration::{Cluster, Namespace, Workload, WorkloadKind};
pub use organization::{Person, Subscription, Team};
pub use security::{Certificate, IdentityProvider, Key, KeyKind, Vault};
pub use service::Service;
pub use software::{
    Api, Bucket, Cache, Component, Database, Function, Pipeline, Queue, Registry, RegistryKind,
    Repository,
};
pub use storage::{Backup, Volume};

/// A virtual estate: every element gesso draws, in one flat list.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Estate(pub Vec<Element>);

/// One element of an estate: an entity, or a link between two entities.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Element {
    /// A machine: a server, a workstation, a phone.
    Host(Host),
    /// An account on some service.
    Account(Account),
    /// A source code repository.
    Repository(Repository),
    /// A database.
    Database(Database),
    /// An object storage bucket.
    Bucket(Bucket),
    /// A message queue or topic.
    Queue(Queue),
    /// A service reached over the network that this estate doesn't run.
    Api(Api),
    /// A cache, like Redis or Memcached.
    Cache(Cache),
    /// A registry of container images or packages.
    Registry(Registry),
    /// A function run on demand by a platform, like a Lambda.
    Function(Function),
    /// A CI/CD pipeline.
    Pipeline(Pipeline),
    /// A network: a LAN, a VLAN, a VPC, a subnet.
    Network(Network),
    /// A registered domain name and its DNS records.
    Domain(Domain),
    /// A load balancer, a reverse proxy or a CDN.
    Proxy(Proxy),
    /// A TLS certificate.
    Certificate(Certificate),
    /// A store of secrets.
    Vault(Vault),
    /// A cluster that schedules workloads, like Kubernetes.
    Cluster(Cluster),
    /// An account with a cloud provider, and the resources in it.
    Cloud(Cloud),
    /// A disk, a file system or a share.
    Volume(Volume),
    /// A backup job.
    Backup(Backup),
    /// A firewall, or a security group.
    Firewall(Firewall),
    /// An SSH key, a signing key, an API key.
    Key(Key),
    /// Where people and programs sign in.
    IdentityProvider(IdentityProvider),
    /// Something that watches the estate: metrics, logs, alerts.
    Monitor(Monitor),
    /// A group of people.
    Team(Team),
    /// Someone who runs, owns or uses part of the estate.
    Person(Person),
    /// Something paid for again and again, like a SaaS plan.
    Subscription(Subscription),
    /// Anything there is no dedicated type for yet.
    Generic(Generic),
    /// A relationship between two entities at the same depth.
    Link(Link),
}

impl Element {
    /// This element as an entity, unless it's a [`Link`].
    pub fn entity(&self) -> Option<&dyn Entity> {
        match self {
            Element::Host(entity) => Some(entity),
            Element::Account(entity) => Some(entity),
            Element::Repository(entity) => Some(entity),
            Element::Database(entity) => Some(entity),
            Element::Bucket(entity) => Some(entity),
            Element::Queue(entity) => Some(entity),
            Element::Api(entity) => Some(entity),
            Element::Cache(entity) => Some(entity),
            Element::Registry(entity) => Some(entity),
            Element::Function(entity) => Some(entity),
            Element::Pipeline(entity) => Some(entity),
            Element::Network(entity) => Some(entity),
            Element::Domain(entity) => Some(entity),
            Element::Proxy(entity) => Some(entity),
            Element::Certificate(entity) => Some(entity),
            Element::Vault(entity) => Some(entity),
            Element::Cluster(entity) => Some(entity),
            Element::Cloud(entity) => Some(entity),
            Element::Volume(entity) => Some(entity),
            Element::Backup(entity) => Some(entity),
            Element::Firewall(entity) => Some(entity),
            Element::Key(entity) => Some(entity),
            Element::IdentityProvider(entity) => Some(entity),
            Element::Monitor(entity) => Some(entity),
            Element::Team(entity) => Some(entity),
            Element::Person(entity) => Some(entity),
            Element::Subscription(entity) => Some(entity),
            Element::Generic(entity) => Some(entity),
            Element::Link(_) => None,
        }
    }
}

/// A relationship between two entities.
///
/// Both ends must be at the same depth: a host links to a host, a service to a
/// service (on the same host or another one), never a host to a service.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Link {
    /// Path of the entity the link starts at, like `web` or `web/http`.
    pub from: String,
    /// Path of the entity the link ends at.
    pub to: String,
    /// What the relationship is, shown along the link. Keep it to a few words.
    #[serde(default)]
    pub label: String,
}

/// What every entity in an estate can say about itself.
///
/// This is how the typed model is read generically: the
/// [`Graph`](crate::graph::Graph) is built by walking entities through it.
pub trait Entity {
    /// What kind of thing this is, as shown to the user (`Host`, `SSH`).
    fn kind(&self) -> String;

    /// The id as written in the file. May be empty; see
    /// [`default_id`](Entity::default_id).
    fn id(&self) -> &str;

    /// The id used when none is written, for kinds that are usually the only
    /// one of their kind among their siblings (a host's `ssh`). Empty for
    /// kinds that must be given one.
    fn default_id(&self) -> &'static str {
        ""
    }

    /// The name shown to the user. May be empty, in which case the id is shown.
    fn name(&self) -> &str;

    /// A sentence or two about what this is for. May be empty.
    fn description(&self) -> &str;

    /// Path of the icon this is drawn with, under the asset root.
    fn icon(&self) -> String;

    /// The fields worth showing in this entity's panel, as label and value.
    /// One with an empty value is left out of the [`Graph`](crate::graph::Graph).
    fn details(&self) -> Vec<(&'static str, String)> {
        Vec::new()
    }

    /// The entities inside this one, which appear when it is opened.
    fn children(&self) -> Vec<&dyn Entity> {
        Vec::new()
    }
}

/// Implements the three [`Entity`] accessors every model struct backs with
/// fields of the same name.
macro_rules! common_fields {
    () => {
        fn id(&self) -> &str {
            &self.id
        }

        fn name(&self) -> &str {
            &self.name
        }

        fn description(&self) -> &str {
            &self.description
        }
    };
}
pub(crate) use common_fields;

/// The value of a detail whose field is a number, where 0 is not written.
pub(crate) fn unless_zero(number: impl Into<u32>) -> String {
    match number.into() {
        0 => String::new(),
        number => number.to_string(),
    }
}

/// The [`Entity::children`] of an entity that holds one kind of thing.
pub(crate) fn entities<E: Entity>(children: &[E]) -> Vec<&dyn Entity> {
    children.iter().map(|child| child as &dyn Entity).collect()
}

/// Why a file could not be read as an [`Estate`].
#[derive(Debug, Clone, PartialEq)]
pub struct ParseError {
    /// Line the problem was found on, starting at 1.
    pub line: usize,
    /// Column the problem was found at, starting at 1.
    pub column: usize,
    pub message: String,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: {}", self.line, self.column, self.message)
    }
}

impl std::error::Error for ParseError {}

impl Estate {
    /// Read an estate from the text of a `.ron` file.
    ///
    /// RON's `unwrap_variant_newtypes` extension is always on, which is what
    /// lets an element be written `Host(id: "web")` rather than
    /// `Host(Host(id: "web"))`. A file doesn't have to enable it.
    ///
    /// A leading byte order mark is skipped: some Windows tools (Notepad
    /// before Windows 10 1903, Windows PowerShell's `-Encoding utf8`) start a
    /// UTF-8 file with one, and RON would otherwise refuse the file at 1:1.
    pub fn from_ron(text: &str) -> Result<Self, ParseError> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        ron_options()
            .from_str::<Estate>(text)
            .map_err(|error| ParseError {
                line: error.span.start.line,
                column: error.span.start.col,
                message: error.code.to_string(),
            })
    }

    /// Write this estate the way a file spells it.
    pub fn to_ron(&self) -> String {
        let config = ron::ser::PrettyConfig::default().struct_names(true);
        ron_options()
            .to_string_pretty(self, config)
            .expect("an estate always serializes")
    }
}

/// The line each element of an estate starts on, in the order they are
/// written, counting from 1.
///
/// It is for pointing at an element that parsed but has something else wrong
/// with it. The parser doesn't keep positions, so the text is parsed again
/// with each element kept as it is written, and the lines are counted up to
/// where it starts. Text that isn't an estate has no elements.
pub fn element_lines(text: &str) -> Vec<usize> {
    #[derive(Deserialize)]
    #[serde(rename = "Estate")]
    struct Written<'a>(#[serde(borrow)] Vec<&'a RawValue>);

    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let Ok(Written(elements)) = ron_options().from_str(text) else {
        return Vec::new();
    };
    elements
        .into_iter()
        .map(|element| {
            // Trimmed of the space and comments around it, it is still a
            // slice of `text`, so where it starts is how far in it is.
            let start = element.trim().get_ron().as_ptr() as usize - text.as_ptr() as usize;
            1 + text[..start].matches('\n').count()
        })
        .collect()
}

fn ron_options() -> ron::Options {
    ron::Options::default()
        .with_default_extension(ron::extensions::Extensions::UNWRAP_VARIANT_NEWTYPES)
}

#[cfg(test)]
mod test_model {
    use super::*;

    #[test]
    fn an_element_is_written_without_repeating_its_type() {
        let estate = Estate::from_ron(
            r#"Estate([
                Host(id: "web", os: NixOS, services: [Http(tls: true), Ssh()]),
                Bucket(id: "assets"),
                Link(from: "web", to: "assets", label: "reads"),
            ])"#,
        )
        .unwrap();

        assert_eq!(estate.0.len(), 3);
        let Element::Host(host) = &estate.0[0] else {
            panic!("expected a host");
        };
        assert_eq!(host.os, Os::NixOS);
        assert_eq!(host.services.len(), 2);
        assert_eq!(
            estate.0[2],
            Element::Link(Link {
                from: "web".to_string(),
                to: "assets".to_string(),
                label: "reads".to_string(),
            })
        );
    }

    #[test]
    fn what_is_written_reads_back_the_same() {
        let estate = Estate::from_ron(
            r#"Estate([
                Host(id: "web", services: [Http(port: 8080), Smb(shares: ["media"])]),
                Repository(id: "shop", components: [
                    Component(id: "api", components: [Component(id: "auth")]),
                ]),
                Generic(id: "cdn", kind: "CDN", children: [Generic(id: "edge")]),
                Link(from: "web", to: "shop"),
            ])"#,
        )
        .unwrap();

        assert_eq!(Estate::from_ron(&estate.to_ron()).unwrap(), estate);
    }

    #[test]
    fn a_syntax_error_says_where() {
        let error =
            Estate::from_ron("Estate([\n    Host(id: \"web\", os: Plan9),\n])").unwrap_err();
        assert_eq!(error.line, 2);
        assert!(error.message.contains("Plan9"), "{}", error.message);
    }

    #[test]
    fn a_byte_order_mark_is_skipped() {
        let text = "\u{feff}Estate([\n    Host(id: \"web\"),\n])";
        assert_eq!(Estate::from_ron(text).unwrap().0.len(), 1);
        assert_eq!(element_lines(text), [2]);

        // Errors are still placed as the editor shows them.
        let error = Estate::from_ron("\u{feff}Estate([\n    Host(id: 7),\n])").unwrap_err();
        assert_eq!(error.line, 2);
    }

    #[test]
    fn each_element_is_found_on_its_line() {
        let text = r#"#![enable(implicit_some, unwrap_variant_newtypes)]
// Host(id: "commented out"),
Estate([
    Host(
        id: "web",
        description: "Serves [the shop], (mostly).",
        services: [Http(), Ssh()],
    ),
    /* Bucket(id: "gone"), /* nested */ */
    Bucket(id: "assets"), Queue(id: "jobs"),

    Link(from: "web", to: "assets"),
])
"#;
        assert_eq!(element_lines(text), [4, 10, 10, 12]);
        assert_eq!(Estate::from_ron(text).unwrap().0.len(), 4);

        // A string is read as RON reads it, a raw one with a quote in it too.
        let text = "Estate([\n    Host(id: \"a\", description: r#\"the 27\" one\"#),\n    Host(id: \"b\"),\n])";
        assert_eq!(element_lines(text), [2, 3]);
        assert_eq!(Estate::from_ron(text).unwrap().0.len(), 2);

        // Whatever parses as an estate has a line for each of its elements.
        assert_eq!(
            element_lines(EVERY_KIND).len(),
            Estate::from_ron(EVERY_KIND).unwrap().0.len()
        );
    }

    #[test]
    fn an_empty_estate_has_no_elements_to_find() {
        assert_eq!(element_lines("Estate([])"), Vec::<usize>::new());
        assert_eq!(element_lines("Estate([\n])"), Vec::<usize>::new());
        assert_eq!(element_lines(""), Vec::<usize>::new());
        // Nor does text that isn't one.
        assert_eq!(
            element_lines("Estate([\n    Host(id: \"web\",\n])"),
            Vec::<usize>::new()
        );
    }

    #[test]
    fn a_misspelt_field_is_an_error_rather_than_ignored() {
        let error =
            Estate::from_ron(r#"Estate([Host(id: "web", adress: "10.0.0.1")])"#).unwrap_err();
        assert!(error.message.contains("adress"), "{}", error.message);

        // Inside a nested entity too.
        assert!(
            Estate::from_ron(r#"Estate([Host(id: "web", services: [Http(tsl: true)])])"#).is_err()
        );
    }

    /// One of every kind, and every variant that picks a different icon.
    const EVERY_KIND: &str = r#"Estate([
        Host(id: "h", os: NixOS, services: [
            Http(), Ssh(), Rdp(), Vnc(), Smb(), Nfs(), Docker(), Libvirt(), Snmp(), Ipmi(),
            Rtsp(), Onvif(), Ups(), Wol(), Dns(), Smtp(), Imap(), Mqtt(), Wireguard(), Ldap(),
            Ntp(), Postgres(), Redis(),
        ], guests: [
            Vm(id: "vm", guests: [Container(id: "inner")]),
            Container(id: "c", services: [Http()]),
        ]),
        Account(id: "account"),
        Repository(id: "repo", components: [Component(id: "component")]),
        Database(id: "database"),
        Bucket(id: "bucket"),
        Queue(id: "queue"),
        Api(id: "api"),
        Cache(id: "cache"),
        Registry(id: "registry"),
        Function(id: "function"),
        Pipeline(id: "pipeline"),
        Network(id: "network"),
        Domain(id: "domain", records: [Record(id: "@", record_type: Mx)]),
        Proxy(id: "lb"),
        Proxy(id: "rp", proxy_kind: ReverseProxy),
        Proxy(id: "cdn", proxy_kind: Cdn),
        Certificate(id: "certificate"),
        Vault(id: "vault"),
        Cluster(id: "cluster", namespaces: [Namespace(id: "ns", workloads: [
            Workload(id: "deployment"),
            Workload(id: "cron", workload_kind: CronJob),
        ])]),
        Cloud(id: "cloud", resources: [
            Vm(id: "vm"), Function(id: "function"), Cluster(id: "cluster"),
            Database(id: "database"), Cache(id: "cache"), Bucket(id: "bucket"),
            Queue(id: "queue"), Volume(id: "volume"), Backup(id: "backup"),
            Registry(id: "registry"), Pipeline(id: "pipeline"), Network(id: "network"),
            Firewall(id: "firewall"), Proxy(id: "proxy"), Domain(id: "domain"),
            Certificate(id: "certificate"), Vault(id: "vault"), Key(id: "key"),
            IdentityProvider(id: "sso"), Monitor(id: "monitor"), Generic(id: "generic"),
        ]),
        Volume(id: "volume"),
        Backup(id: "backup"),
        Firewall(id: "firewall"),
        Key(id: "key"),
        IdentityProvider(id: "sso"),
        Monitor(id: "metrics"),
        Monitor(id: "uptime", monitor_kind: Uptime),
        Team(id: "team", members: [Person(id: "member")]),
        Person(id: "person"),
        Subscription(id: "subscription"),
        Generic(id: "generic"),
    ])"#;

    #[test]
    fn every_kind_is_drawn_with_an_icon_gesso_has() {
        let (graph, problems) = crate::graph::Graph::build(&Estate::from_ron(EVERY_KIND).unwrap());
        assert_eq!(problems, Vec::new());
        let missing: Vec<&str> = graph
            .nodes
            .iter()
            .filter(|node| crate::assets::dir().get_file(&node.icon).is_none())
            .map(|node| node.icon.as_str())
            .collect();
        assert!(missing.is_empty(), "no such icons: {missing:?}");
    }

    #[test]
    fn a_host_holds_its_services_then_its_guests() {
        let (graph, _) = crate::graph::Graph::build(
            &Estate::from_ron(
                r#"Estate([Host(id: "hv", services: [Ssh()], guests: [
                    Vm(id: "nas", services: [Smb()], guests: [Container(id: "photos", services: [Http()])]),
                ])])"#,
            )
            .unwrap(),
        );
        let paths: Vec<(&str, usize)> = graph
            .nodes
            .iter()
            .map(|node| (node.path.as_str(), node.depth))
            .collect();
        assert_eq!(
            paths,
            [
                ("hv", 0),
                ("hv/ssh", 1),
                ("hv/nas", 1),
                ("hv/nas/smb", 2),
                ("hv/nas/photos", 2),
                ("hv/nas/photos/http", 3),
            ]
        );
    }

    #[test]
    fn a_cloud_holds_resources_that_hold_things_of_their_own() {
        let text = r#"Estate([
            Cloud(id: "aws", provider: "AWS", resources: [
                Vm(id: "bastion", services: [Ssh()]),
                Cluster(id: "eks", namespaces: [Namespace(id: "shop")]),
                Bucket(id: "assets"),
            ]),
            Cloud(id: "gcp", resources: [Bucket(id: "assets")]),
            Link(from: "aws/assets", to: "gcp/assets", label: "copied to"),
        ])"#;
        let estate = Estate::from_ron(text).unwrap();
        assert_eq!(Estate::from_ron(&estate.to_ron()).unwrap(), estate);

        let (graph, problems) = crate::graph::Graph::build(&estate);
        assert_eq!(problems, Vec::new());
        let paths: Vec<&str> = graph.nodes.iter().map(|node| node.path.as_str()).collect();
        assert_eq!(
            paths,
            [
                "aws",
                "aws/bastion",
                "aws/bastion/ssh",
                "aws/eks",
                "aws/eks/shop",
                "aws/assets",
                "gcp",
                "gcp/assets",
            ]
        );
        assert_eq!(graph.links.len(), 1);

        // A cloud doesn't hold what isn't a resource.
        assert!(
            Estate::from_ron(r#"Estate([Cloud(id: "aws", resources: [Person(id: "ada")])])"#)
                .is_err()
        );
    }

    #[test]
    fn a_kind_with_variants_says_which_it_is() {
        let (graph, _) = crate::graph::Graph::build(&Estate::from_ron(EVERY_KIND).unwrap());
        let kind = |path: &str| {
            graph
                .nodes
                .iter()
                .find(|node| node.path == path)
                .unwrap()
                .kind
                .clone()
        };
        assert_eq!(kind("lb"), "Load balancer");
        assert_eq!(kind("cdn"), "CDN");
        assert_eq!(kind("domain/@"), "MX record");
        assert_eq!(kind("cluster/ns/cron"), "CronJob");
        assert_eq!(kind("registry"), "Container registry");
        assert_eq!(kind("uptime"), "Uptime check");
        assert_eq!(kind("key"), "SSH key");
    }

    #[test]
    fn nesting_the_wrong_thing_does_not_parse() {
        // A host holds services, not components.
        assert!(
            Estate::from_ron(r#"Estate([Host(id: "web", services: [Component(id: "api")])])"#)
                .is_err()
        );
    }
}
