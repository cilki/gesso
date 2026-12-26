//! The graph an estate is drawn from.
//!
//! The [model](crate::model) is typed: a host is a different struct from a
//! repository. Drawing doesn't care, so an [`Estate`] is flattened into a
//! [`Graph`] of uniform [`GraphNode`]s first, and that is all the
//! [`EstatePlugin`](crate::estate::EstatePlugin) ever sees. An application with
//! its own data can skip the model and build a `Graph` directly with
//! [`Graph::add_node`] and [`Graph::add_link`].
//!
//! Flattening is also where an estate is checked for the mistakes its types
//! can't rule out: ids that clash, links that point nowhere, links that join
//! entities at different depths. Each becomes a [`Problem`], and the graph
//! holds whatever was left.

use crate::model::{Element, Entity, Estate};
use std::collections::HashMap;
use std::fmt;

/// One entity of the graph.
#[derive(Debug, Clone, PartialEq)]
pub struct GraphNode {
    /// The ids from the top level down to this node, joined with `/`.
    pub path: String,
    /// The node this one is inside, if any.
    pub parent: Option<usize>,
    /// The nodes inside this one, which appear when it is opened.
    pub children: Vec<usize>,
    /// How many nodes this one is inside. Links only join nodes of one depth.
    pub depth: usize,
    /// The name shown to the user.
    pub name: String,
    /// What kind of thing this is, as shown to the user.
    pub kind: String,
    /// Path of the icon, under the asset root.
    pub icon: String,
    /// A sentence or two about what this is. May be empty.
    pub description: String,
    /// Label and value rows for the node's panel.
    pub details: Vec<(String, String)>,
}

/// A link between two nodes of the same depth.
#[derive(Debug, Clone, PartialEq)]
pub struct GraphLink {
    pub from: usize,
    pub to: usize,
    /// What the relationship is. May be empty.
    pub label: String,
}

/// Everything there is to draw: nodes, how they nest, and the links between
/// them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Graph {
    pub nodes: Vec<GraphNode>,
    pub links: Vec<GraphLink>,
    by_path: HashMap<String, usize>,
}

/// Something wrong with an estate that its types couldn't rule out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub message: String,
    /// Which of the estate's elements the problem is in, by its place in the
    /// list, when the problem came from [`Graph::build`]. An entity inside
    /// another is counted as the top-level element it is inside.
    pub element: Option<usize>,
}

impl Problem {
    fn new(message: String) -> Self {
        Self {
            message,
            element: None,
        }
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

/// What a new node is made of; see [`Graph::add_node`].
#[derive(Debug, Clone, Default)]
pub struct NodeSpec {
    /// Unique among the node's siblings, without a `/`.
    pub id: String,
    pub name: String,
    pub kind: String,
    pub icon: String,
    pub description: String,
    pub details: Vec<(String, String)>,
}

impl Graph {
    /// Flatten an estate, reporting everything wrong with it.
    ///
    /// The graph is always usable: an entity or link with a problem is left
    /// out, and the rest is kept.
    pub fn build(estate: &Estate) -> (Graph, Vec<Problem>) {
        let mut graph = Graph::default();
        let mut problems = Vec::new();

        for (place, element) in estate.0.iter().enumerate() {
            if let Some(entity) = element.entity() {
                let already = problems.len();
                graph.add_entity(None, entity, &mut problems);
                for problem in &mut problems[already..] {
                    problem.element = Some(place);
                }
            }
        }
        // Links second, so one may be written above what it joins.
        for (place, element) in estate.0.iter().enumerate() {
            if let Element::Link(link) = element
                && let Err(mut problem) = graph.add_link(&link.from, &link.to, &link.label)
            {
                problem.element = Some(place);
                problems.push(problem);
            }
        }
        // In the order they are in the file.
        problems.sort_by_key(|problem| problem.element);

        (graph, problems)
    }

    fn add_entity(
        &mut self,
        parent: Option<usize>,
        entity: &dyn Entity,
        problems: &mut Vec<Problem>,
    ) {
        let id = match entity.id() {
            "" => entity.default_id(),
            id => id,
        };
        let spec = NodeSpec {
            id: id.to_string(),
            name: entity.name().to_string(),
            kind: entity.kind(),
            icon: entity.icon(),
            description: entity.description().to_string(),
            details: entity
                .details()
                .into_iter()
                .filter(|(_, value)| !value.is_empty())
                .map(|(label, value)| (label.to_string(), value))
                .collect(),
        };
        match self.add_node(parent, spec) {
            Ok(index) => {
                for child in entity.children() {
                    self.add_entity(Some(index), child, problems);
                }
            }
            Err(problem) => problems.push(problem),
        }
    }

    /// Add a node inside `parent`, or at the top level.
    ///
    /// Fails, leaving the graph as it was, when the id is empty, contains a
    /// `/`, or is already taken by a sibling.
    pub fn add_node(&mut self, parent: Option<usize>, spec: NodeSpec) -> Result<usize, Problem> {
        let inside = match parent {
            Some(parent) => format!(" in \"{}\"", self.nodes[parent].path),
            None => String::new(),
        };
        if spec.id.is_empty() {
            return Err(Problem::new(format!(
                "an entity ({}){inside} has no id; give it one so links can name it",
                spec.kind
            )));
        }
        if spec.id.contains('/') {
            return Err(Problem::new(format!(
                "the id \"{}\"{inside} contains a \"/\", which is what separates the ids in a path",
                spec.id
            )));
        }

        let path = match parent {
            Some(parent) => format!("{}/{}", self.nodes[parent].path, spec.id),
            None => spec.id.clone(),
        };
        if let Some(&existing) = self.by_path.get(&path) {
            return Err(Problem::new(format!(
                "two entities are both \"{path}\" ({} and {}); give one of them another id",
                self.nodes[existing].kind, spec.kind
            )));
        }

        let index = self.nodes.len();
        self.nodes.push(GraphNode {
            path: path.clone(),
            parent,
            children: Vec::new(),
            depth: parent.map_or(0, |parent| self.nodes[parent].depth + 1),
            name: if spec.name.is_empty() {
                spec.id
            } else {
                spec.name
            },
            kind: spec.kind,
            icon: spec.icon,
            description: spec.description,
            details: spec.details,
        });
        if let Some(parent) = parent {
            self.nodes[parent].children.push(index);
        }
        self.by_path.insert(path, index);
        Ok(index)
    }

    /// Add a link between the nodes at two paths.
    ///
    /// Fails, leaving the graph as it was, when either path names nothing, when
    /// both name the same node, or when the two nodes are at different depths.
    pub fn add_link(&mut self, from: &str, to: &str, label: &str) -> Result<usize, Problem> {
        let name = format!("the link from \"{from}\" to \"{to}\"");
        let from_index = self.resolve(from).map_err(|hint| {
            Problem::new(format!(
                "{name} starts at \"{from}\", which doesn't exist{hint}"
            ))
        })?;
        let to_index = self.resolve(to).map_err(|hint| {
            Problem::new(format!(
                "{name} ends at \"{to}\", which doesn't exist{hint}"
            ))
        })?;
        if from_index == to_index {
            return Err(Problem::new(format!("{name} joins an entity to itself")));
        }

        let (from_depth, to_depth) = (self.nodes[from_index].depth, self.nodes[to_index].depth);
        if from_depth != to_depth {
            // What to write instead: the deeper end's ancestor at the shallower
            // end's depth, which is the nearest thing a link can reach.
            let depth = from_depth.min(to_depth);
            let lifted_from = &self.nodes[self.ancestor_at(from_index, depth)].path;
            let lifted_to = &self.nodes[self.ancestor_at(to_index, depth)].path;
            let instead = if lifted_from == lifted_to {
                String::new()
            } else {
                format!("; link \"{lifted_from}\" to \"{lifted_to}\" instead")
            };
            return Err(Problem::new(format!(
                "{name} joins depth {from_depth} to depth {to_depth}, and a link can only join \
                 entities at the same depth{instead}"
            )));
        }

        self.links.push(GraphLink {
            from: from_index,
            to: to_index,
            label: label.to_string(),
        });
        Ok(self.links.len() - 1)
    }

    /// The node at `path`, or a hint about what was probably meant.
    fn resolve(&self, path: &str) -> Result<usize, String> {
        if let Some(index) = self.index_of(path) {
            return Ok(index);
        }
        // A path written without its parents is the likeliest slip.
        let last = path.rsplit('/').next().unwrap_or(path);
        let mut candidates: Vec<&str> = self
            .nodes
            .iter()
            .filter(|node| node.path.rsplit('/').next() == Some(last))
            .map(|node| node.path.as_str())
            .collect();
        candidates.sort_unstable();
        Err(match candidates.as_slice() {
            [] => String::new(),
            [one] => format!("; did you mean \"{one}\"?"),
            many => format!("; did you mean one of \"{}\"?", many.join("\", \"")),
        })
    }

    /// The index of the node at `path`.
    pub fn index_of(&self, path: &str) -> Option<usize> {
        self.by_path.get(path).copied()
    }

    /// The node at `path`.
    pub fn node(&self, path: &str) -> Option<&GraphNode> {
        self.index_of(path).map(|index| &self.nodes[index])
    }

    /// The ancestor of `index` at `depth`, or the node itself if it is no
    /// deeper than that.
    pub fn ancestor_at(&self, mut index: usize, depth: usize) -> usize {
        while self.nodes[index].depth > depth {
            match self.nodes[index].parent {
                Some(parent) => index = parent,
                None => break,
            }
        }
        index
    }

    /// The nodes `index` is inside, outermost first.
    pub fn ancestors(&self, index: usize) -> Vec<usize> {
        let mut ancestors = Vec::new();
        let mut current = self.nodes[index].parent;
        while let Some(parent) = current {
            ancestors.push(parent);
            current = self.nodes[parent].parent;
        }
        ancestors.reverse();
        ancestors
    }

    /// The nodes matching `query`, best match first, for finding something by
    /// name.
    ///
    /// Matching ignores case. A node whose name or id starts with the query
    /// comes first, then one whose name or path contains it, then one whose
    /// kind does, then one whose description or a detail's value does (not a
    /// detail's label, which would make "port" find every service). Nodes that
    /// match equally well keep their order in the graph, so the same query
    /// always gives the same list. A blank query matches nothing.
    pub fn find(&self, query: &str) -> Vec<usize> {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return Vec::new();
        }
        let has = |text: &str| text.to_lowercase().contains(&query);
        let mut found: Vec<(u8, usize)> = self
            .nodes
            .iter()
            .enumerate()
            .filter_map(|(index, node)| {
                let id = node.path.rsplit('/').next().unwrap_or(&node.path);
                let rank = if node.name.to_lowercase().starts_with(&query)
                    || id.to_lowercase().starts_with(&query)
                {
                    0
                } else if has(&node.name) || has(&node.path) {
                    1
                } else if has(&node.kind) {
                    2
                } else if has(&node.description) || node.details.iter().any(|(_, value)| has(value))
                {
                    3
                } else {
                    return None;
                };
                Some((rank, index))
            })
            .collect();
        // Stable, so a tie keeps graph order.
        found.sort_by_key(|(rank, _)| *rank);
        found.into_iter().map(|(_, index)| index).collect()
    }

    /// The icons the graph uses, each once.
    pub fn icons(&self) -> Vec<&str> {
        let mut icons: Vec<&str> = self.nodes.iter().map(|node| node.icon.as_str()).collect();
        icons.sort_unstable();
        icons.dedup();
        icons
    }
}

#[cfg(test)]
mod test_graph {
    use super::*;

    fn build(text: &str) -> (Graph, Vec<String>) {
        let estate = Estate::from_ron(text).expect("the estate parses");
        let (graph, problems) = Graph::build(&estate);
        (graph, problems.into_iter().map(|p| p.message).collect())
    }

    const SHOP: &str = r#"Estate([
        Host(id: "web", name: "Web server", os: NixOS, services: [Http(tls: true), Ssh()]),
        Host(id: "db", services: [Ssh()]),
        Repository(id: "shop", components: [
            Component(id: "api", components: [Component(id: "auth")]),
            Component(id: "worker"),
        ]),
        Bucket(id: "assets"),
        Link(from: "web", to: "db"),
        Link(from: "shop", to: "assets", label: "uploads"),
        Link(from: "shop/api", to: "web/http", label: "served by"),
    ])"#;

    #[test]
    fn an_estate_flattens_into_paths_and_depths() {
        let (graph, problems) = build(SHOP);
        assert_eq!(problems, Vec::<String>::new());

        let paths: Vec<(&str, usize)> = graph
            .nodes
            .iter()
            .map(|node| (node.path.as_str(), node.depth))
            .collect();
        assert_eq!(
            paths,
            [
                ("web", 0),
                ("web/http", 1),
                ("web/ssh", 1),
                ("db", 0),
                ("db/ssh", 1),
                ("shop", 0),
                ("shop/api", 1),
                ("shop/api/auth", 2),
                ("shop/worker", 1),
                ("assets", 0),
            ]
        );

        let web = graph.node("web").unwrap();
        assert_eq!(web.name, "Web server");
        assert_eq!(web.icon, "os/NixOS.svg");
        assert_eq!(web.children.len(), 2);
        // Without a name, the id is what's shown.
        assert_eq!(graph.node("web/http").unwrap().name, "http");
        assert_eq!(graph.links.len(), 3);
        assert_eq!(graph.links[2].label, "served by");
    }

    fn found<'a>(graph: &'a Graph, query: &str) -> Vec<&'a str> {
        graph
            .find(query)
            .into_iter()
            .map(|index| graph.nodes[index].path.as_str())
            .collect()
    }

    #[test]
    fn finding_ranks_a_name_or_id_that_starts_with_the_query_first() {
        let (graph, _) = build(SHOP);
        // "Web server" by its name, then the two inside it by their paths.
        assert_eq!(found(&graph, "web"), ["web", "web/http", "web/ssh"]);
        // An id repeats under different parents: each is found, in graph
        // order, and case doesn't matter.
        assert_eq!(found(&graph, "SSH"), ["web/ssh", "db/ssh"]);
        // A name is found from the middle too, and ahead of a detail: both
        // hosts are of the class "Server".
        assert_eq!(found(&graph, "server"), ["web", "db"]);
        // By what it is, when nothing is called that.
        assert_eq!(found(&graph, "bucket"), ["assets"]);
        assert_eq!(found(&graph, "  "), Vec::<&str>::new());
        assert_eq!(found(&graph, "nothing here"), Vec::<&str>::new());
    }

    #[test]
    fn finding_reaches_descriptions_last() {
        let (graph, _) = build(
            r#"Estate([
                Host(id: "gateway", description: "Sends traffic to the api"),
                Repository(id: "shop", components: [Component(id: "api")]),
                Repository(id: "rapid"),
            ])"#,
        );
        // The id that starts with it, the one that has it inside, and the
        // description that mentions it, though the description is first in the
        // file.
        assert_eq!(found(&graph, "api"), ["shop/api", "rapid", "gateway"]);
    }

    #[test]
    fn a_detail_that_is_not_written_has_no_row() {
        let (graph, _) = build(
            r#"Estate([
                Network(id: "lan", cidr: "10.0.0.0/24"),
                Network(id: "iot", vlan: 20),
                Network(id: "bare"),
            ])"#,
        );
        let details = |path: &str| graph.node(path).unwrap().details.clone();
        let row = |label: &str, value: &str| (label.to_string(), value.to_string());
        assert_eq!(details("lan"), [row("CIDR", "10.0.0.0/24")]);
        assert_eq!(details("iot"), [row("VLAN", "20")]);
        assert_eq!(details("bare"), []);
    }

    #[test]
    fn two_of_a_protocol_need_ids() {
        let (graph, problems) = build(
            r#"Estate([Host(id: "web", services: [Http(), Http(port: 8080), Http(id: "admin")])])"#,
        );
        assert_eq!(
            problems,
            ["two entities are both \"web/http\" (HTTP and HTTP); give one of them another id"]
        );
        // The first one and the named one are kept.
        assert!(graph.node("web/http").is_some());
        assert!(graph.node("web/admin").is_some());
        assert_eq!(graph.node("web").unwrap().children.len(), 2);
    }

    #[test]
    fn ids_are_shared_across_kinds() {
        let (_, problems) = build(r#"Estate([Host(id: "shop"), Repository(id: "shop")])"#);
        assert_eq!(problems.len(), 1);
        assert!(
            problems[0].contains("(Host and Repository)"),
            "{}",
            problems[0]
        );
    }

    #[test]
    fn an_entity_needs_an_id() {
        let (graph, problems) = build(r#"Estate([Host(id: ""), Bucket(id: "a/b")])"#);
        assert_eq!(graph.nodes.len(), 0);
        assert_eq!(problems.len(), 2);
        assert!(
            problems[0].starts_with("an entity (Host) has no id"),
            "{}",
            problems[0]
        );
        assert!(problems[1].contains("contains a \"/\""), "{}", problems[1]);
    }

    #[test]
    fn a_link_to_nothing_suggests_what_was_meant() {
        let (graph, problems) = build(
            r#"Estate([
                Host(id: "web", services: [Ssh()]),
                Host(id: "db", services: [Ssh()]),
                Link(from: "web", to: "http"),
                Link(from: "ssh", to: "web/ssh"),
                Link(from: "web", to: "nowhere"),
            ])"#,
        );
        assert_eq!(graph.links.len(), 0);
        assert_eq!(
            problems,
            [
                "the link from \"web\" to \"http\" ends at \"http\", which doesn't exist",
                "the link from \"ssh\" to \"web/ssh\" starts at \"ssh\", which doesn't exist; \
                 did you mean one of \"db/ssh\", \"web/ssh\"?",
                "the link from \"web\" to \"nowhere\" ends at \"nowhere\", which doesn't exist",
            ]
        );
    }

    #[test]
    fn a_link_stays_at_one_depth() {
        let (graph, problems) = build(
            r#"Estate([
                Host(id: "web", services: [Http()]),
                Host(id: "db"),
                Link(from: "web/http", to: "db"),
                Link(from: "web", to: "web/http"),
                Link(from: "web", to: "web"),
            ])"#,
        );
        assert_eq!(graph.links.len(), 0);
        assert_eq!(
            problems,
            [
                "the link from \"web/http\" to \"db\" joins depth 1 to depth 0, and a link can \
                 only join entities at the same depth; link \"web\" to \"db\" instead",
                // Lifting this one would join "web" to itself, so nothing is suggested.
                "the link from \"web\" to \"web/http\" joins depth 0 to depth 1, and a link can \
                 only join entities at the same depth",
                "the link from \"web\" to \"web\" joins an entity to itself",
            ]
        );
    }

    #[test]
    fn a_link_may_cross_between_parents() {
        let (graph, problems) = build(
            r#"Estate([
                Host(id: "web", services: [Http()]),
                Repository(id: "shop", components: [Component(id: "api")]),
                Link(from: "shop/api", to: "web/http"),
            ])"#,
        );
        assert_eq!(problems, Vec::<String>::new());
        assert_eq!(graph.links.len(), 1);
    }

    #[test]
    fn a_graph_can_be_built_without_the_model() {
        let mut graph = Graph::default();
        let cluster = graph
            .add_node(
                None,
                NodeSpec {
                    id: "cluster".to_string(),
                    ..Default::default()
                },
            )
            .unwrap();
        for id in ["a", "b"] {
            graph
                .add_node(
                    Some(cluster),
                    NodeSpec {
                        id: id.to_string(),
                        ..Default::default()
                    },
                )
                .unwrap();
        }
        graph.add_link("cluster/a", "cluster/b", "").unwrap();

        assert_eq!(
            graph.ancestors(graph.index_of("cluster/b").unwrap()),
            [cluster]
        );
        assert_eq!(graph.nodes[cluster].name, "cluster");
    }
}
