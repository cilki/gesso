//! `gesso skill`: the skill for having a coding agent model a codebase as an
//! estate file, to be saved where the agent looks for its skills.

use anyhow::{Context, Result};
use std::io::Write;

/// Embedded, so the skill describes the version of gesso that printed it.
const SKILL: &str = include_str!("../../SKILL.md");

/// Print the skill to standard output, exactly as it is in the repository.
pub fn run() -> Result<()> {
    std::io::stdout()
        .write_all(SKILL.as_bytes())
        .context("couldn't print the skill")
}
