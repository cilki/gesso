//! What the `gesso` program does, one module per subcommand.

use gesso::graph::Graph;
use gesso::model::{Estate, element_lines};
use std::path::Path;

pub mod check;
pub mod lsp;
pub mod view;

/// An estate file, read as far as it could be.
pub struct Loaded {
    /// What there is to draw. `None` when the file couldn't be read or parsed
    /// at all.
    pub graph: Option<Graph>,
    /// Everything wrong with the file, each ready to print.
    pub problems: Vec<String>,
}

/// Read and check the estate file at `path`.
///
/// Problems are prefixed with the file's path, and with the line (and for a
/// syntax error the column) where there is one to give, in the form compilers
/// use.
pub fn load(path: &Path) -> Loaded {
    match std::fs::read_to_string(path) {
        Ok(text) => check(&path.display().to_string(), &text),
        Err(error) => Loaded {
            graph: None,
            problems: vec![format!("{}: {error}", path.display())],
        },
    }
}

/// Check the text of an estate file. `file` is what its problems are prefixed
/// with.
pub fn check(file: &str, text: &str) -> Loaded {
    let estate = match Estate::from_ron(text) {
        Ok(estate) => estate,
        Err(error) => {
            return Loaded {
                graph: None,
                problems: vec![format!("{file}:{error}")],
            };
        }
    };

    let (graph, problems) = Graph::build(&estate);
    // Each with the element it is in, by its place in the file.
    let mut problems: Vec<(Option<usize>, String)> = problems
        .into_iter()
        .map(|problem| (problem.element, problem.message))
        .collect();

    // The viewer only serves the icons built into gesso, so one that isn't
    // among them would draw nothing.
    for (index, node) in graph.nodes.iter().enumerate() {
        if gesso::assets::dir().get_file(&node.icon).is_none() {
            let outermost = &graph.nodes[graph.ancestor_at(index, 0)].path;
            // Of two elements with one id the graph keeps the first.
            let element = estate.0.iter().position(|element| {
                element
                    .entity()
                    .is_some_and(|entity| entity.id() == outermost)
            });
            problems.push((
                element,
                format!(
                    "there is no icon \"{}\" (used by \"{}\")",
                    node.icon, node.path
                ),
            ));
        }
    }
    // In the order they are in the file.
    problems.sort_by_key(|(element, _)| *element);

    // Where each element is, to say where a problem with one is.
    let lines = element_lines(text);
    let problems = problems
        .into_iter()
        .map(
            |(element, message)| match element.and_then(|element| lines.get(element)) {
                Some(line) => format!("{file}:{line}: {message}"),
                None => format!("{file}: {message}"),
            },
        )
        .collect();

    Loaded {
        graph: Some(graph),
        problems,
    }
}

#[cfg(test)]
mod test_load {
    use super::*;
    use std::path::PathBuf;

    /// Write `text` to a scratch file and load it.
    fn load_text(name: &str, text: &str) -> (PathBuf, Loaded) {
        let path = std::env::temp_dir().join(format!("gesso-test-{}-{name}", std::process::id()));
        std::fs::write(&path, text).unwrap();
        let loaded = load(&path);
        std::fs::remove_file(&path).unwrap();
        (path, loaded)
    }

    #[test]
    fn a_good_file_has_no_problems() {
        let (_, loaded) = load_text(
            "good.ron",
            r#"Estate([Host(id: "web", services: [Ssh()]), Generic(id: "lb", icon: "protocol/http.svg")])"#,
        );
        assert_eq!(loaded.problems, Vec::<String>::new());
        assert_eq!(loaded.graph.unwrap().nodes.len(), 3);
    }

    #[test]
    fn a_syntax_error_is_located() {
        let (path, loaded) = load_text("syntax.ron", "Estate([\n  Host(id: 7),\n])");
        assert!(loaded.graph.is_none());
        assert_eq!(loaded.problems.len(), 1);
        assert!(
            loaded.problems[0].starts_with(&format!("{}:2:", path.display())),
            "{}",
            loaded.problems[0]
        );
    }

    #[test]
    fn a_problem_with_an_element_says_which_line_it_is_on() {
        let (path, loaded) = load_text(
            "lines.ron",
            "Estate([\n    Host(id: \"web\",\n        services: [Http(), Http()]),\n    // nothing here\n    Link(from: \"web\", to: \"db\"),\n])",
        );
        let file = path.display();
        assert_eq!(
            loaded.problems,
            [
                format!(
                    "{file}:2: two entities are both \"web/http\" (HTTP and HTTP); give one \
                     of them another id"
                ),
                format!(
                    "{file}:5: the link from \"web\" to \"db\" ends at \"db\", which doesn't exist"
                ),
            ]
        );
    }

    #[test]
    fn a_missing_file_is_a_problem_not_a_panic() {
        let loaded = load(Path::new("/nonexistent/estate.ron"));
        assert!(loaded.graph.is_none());
        assert!(loaded.problems[0].starts_with("/nonexistent/estate.ron: "));
    }

    #[test]
    fn an_unknown_icon_is_reported_on_the_line_of_what_uses_it() {
        let (path, loaded) = load_text(
            "icon.ron",
            "Estate([\n    Generic(id: \"a\", icon: \"nope.svg\"),\n    \
             Generic(id: \"b\", children: [Generic(id: \"c\", icon: \"nope.svg\")]),\n    \
             Link(from: \"a\", to: \"z\"),\n    Generic(id: \"d\", icon: \"gone.svg\"),\n])",
        );
        let file = path.display();
        // Among the other problems, in the order of the file.
        assert_eq!(
            loaded.problems,
            [
                format!("{file}:2: there is no icon \"nope.svg\" (used by \"a\")"),
                format!("{file}:3: there is no icon \"nope.svg\" (used by \"b/c\")"),
                format!(
                    "{file}:4: the link from \"a\" to \"z\" ends at \"z\", which doesn't exist"
                ),
                format!("{file}:5: there is no icon \"gone.svg\" (used by \"d\")"),
            ]
        );
        // Still drawn, just without the icons.
        assert_eq!(loaded.graph.unwrap().nodes.len(), 4);
    }

    /// The `ron` code blocks of a Markdown document.
    fn ron_blocks(markdown: &str) -> Vec<&str> {
        markdown
            .split("```ron\n")
            .skip(1)
            .filter_map(|rest| rest.split("```").next())
            .collect()
    }

    /// The skill teaches by example, so its examples have to be ones gesso
    /// accepts. The README has none at the moment; it is counted so that one
    /// added to it is checked too.
    #[test]
    fn the_documented_examples_are_clean() {
        let documents = [
            ("SKILL.md", include_str!("../../SKILL.md"), 2),
            ("README.md", include_str!("../../README.md"), 0),
        ];
        for (name, markdown, expected) in documents {
            let blocks = ron_blocks(markdown);
            assert_eq!(blocks.len(), expected, "{name}");
            for (index, block) in blocks.into_iter().enumerate() {
                let loaded = check(&format!("{name} example {}", index + 1), block);
                assert_eq!(loaded.problems, Vec::<String>::new());
                assert!(!loaded.graph.unwrap().nodes.is_empty());
            }
        }
    }

    /// So do the examples in the model's own documentation.
    #[test]
    fn the_model_documentation_example_is_clean() {
        let blocks = ron_blocks(include_str!("../model/mod.rs"));
        assert_eq!(blocks.len(), 1);
        // Strip the doc comment markers the block is written behind.
        let text: String = blocks[0]
            .lines()
            .map(|line| line.trim_start_matches("//!").to_string() + "\n")
            .collect();
        assert_eq!(check("model", &text).problems, Vec::<String>::new());
    }

    /// Every estate shipped as an example has to be one gesso accepts.
    #[test]
    fn the_examples_are_clean() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/estates");
        let mut checked = 0;
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|extension| extension == "ron") {
                let loaded = load(&path);
                assert_eq!(loaded.problems, Vec::<String>::new(), "{}", path.display());
                checked += 1;
            }
        }
        assert!(checked >= 2, "expected the example estates to be there");
    }
}
