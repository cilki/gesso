//! `gesso check`: say what is wrong with an estate file.

use super::load;
use anyhow::Result;
use std::path::Path;
use std::process::ExitCode;

/// Check the file at `path`, printing each problem on a line of its own to
/// standard error. Fails when there is any.
pub fn run(path: &Path) -> Result<ExitCode> {
    let loaded = load(path);
    for problem in &loaded.problems {
        eprintln!("{problem}");
    }

    if !loaded.problems.is_empty() {
        let count = loaded.problems.len();
        eprintln!(
            "{}: {count} problem{}",
            path.display(),
            if count == 1 { "" } else { "s" }
        );
        return Ok(ExitCode::FAILURE);
    }

    if let Some(graph) = loaded.graph {
        let deepest = graph.nodes.iter().map(|node| node.depth).max();
        println!(
            "{}: ok ({} entities over {} depths, {} links)",
            path.display(),
            graph.nodes.len(),
            deepest.map_or(0, |depth| depth + 1),
            graph.links.len(),
        );
    }
    Ok(ExitCode::SUCCESS)
}
