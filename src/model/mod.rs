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

use serde::{Deserialize, Serialize};
use std::fmt;

pub mod account;
pub mod generic;
pub mod host;
pub mod service;
pub mod software;

pub use account::Account;
pub use generic::Generic;
pub use host::{DeviceClass, Host, Os};
pub use service::Service;
pub use software::{Api, Bucket, Component, Database, Queue, Repository};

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

/// Pushes a detail row unless the value is empty.
pub(crate) fn detail(rows: &mut Vec<(&'static str, String)>, label: &'static str, value: &str) {
    if !value.is_empty() {
        rows.push((label, value.to_string()));
    }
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
    pub fn from_ron(text: &str) -> Result<Self, ParseError> {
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
/// The parser doesn't keep positions, so this reads them off the text: an
/// element starts wherever something follows the `[` of the root list or a `,`
/// directly inside it. It is for pointing at an element that parsed but has
/// something else wrong with it, so compare how many it finds with how many
/// elements the estate has before trusting it.
pub fn element_lines(text: &str) -> Vec<usize> {
    let chars: Vec<char> = text.chars().collect();
    let mut lines = Vec::new();
    let mut line = 1;
    // The brackets the scan is inside of, outermost first. Elements are
    // directly inside a `[` that is directly inside a `(`.
    let mut open: Vec<char> = Vec::new();
    let mut expecting = false;

    let mut at = 0;
    while at < chars.len() {
        let c = chars[at];
        let next = chars.get(at + 1).copied();
        at += 1;
        match c {
            '\n' => line += 1,
            c if c.is_whitespace() => {}
            '/' if next == Some('/') => {
                while at < chars.len() && chars[at] != '\n' {
                    at += 1;
                }
            }
            '/' if next == Some('*') => {
                // Block comments nest.
                at += 1;
                let mut depth = 1;
                while at < chars.len() && depth > 0 {
                    match (chars[at], chars.get(at + 1)) {
                        ('*', Some('/')) => {
                            depth -= 1;
                            at += 1;
                        }
                        ('/', Some('*')) => {
                            depth += 1;
                            at += 1;
                        }
                        ('\n', _) => line += 1,
                        _ => {}
                    }
                    at += 1;
                }
            }
            '"' => {
                while at < chars.len() && chars[at] != '"' {
                    match chars[at] {
                        '\\' => at += 1,
                        '\n' => line += 1,
                        _ => {}
                    }
                    at += 1;
                }
                at += 1;
            }
            _ => {
                if expecting && open == ['(', '['] && c != ']' && c != ',' {
                    lines.push(line);
                    expecting = false;
                }
                match c {
                    '(' | '[' | '{' => {
                        open.push(c);
                        if open == ['(', '['] {
                            expecting = true;
                        }
                    }
                    ')' | ']' | '}' => {
                        open.pop();
                    }
                    ',' if open == ['(', '['] => expecting = true,
                    _ => {}
                }
            }
        }
    }
    lines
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
    }

    #[test]
    fn an_empty_estate_has_no_elements_to_find() {
        assert_eq!(element_lines("Estate([])"), Vec::<usize>::new());
        assert_eq!(element_lines("Estate([\n])"), Vec::<usize>::new());
        assert_eq!(element_lines(""), Vec::<usize>::new());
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

    #[test]
    fn nesting_the_wrong_thing_does_not_parse() {
        // A host holds services, not components.
        assert!(
            Estate::from_ron(r#"Estate([Host(id: "web", services: [Component(id: "api")])])"#)
                .is_err()
        );
    }
}
