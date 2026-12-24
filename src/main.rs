//! The `gesso` program: draw an estate file, check one, serve the language
//! server for editing them, or print the skill for having an agent write one.

use clap::{Args, Parser, Subcommand};
use std::path::PathBuf;
use std::process::ExitCode;

mod cli;

/// Visualize virtual systems as a 2D graph.
#[derive(Parser, Debug)]
#[command(name = "gesso", version, args_conflicts_with_subcommands = true)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,

    #[command(flatten)]
    view: ViewArgs,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Check an estate file and report what is wrong with it, without opening
    /// a window
    Check {
        /// The estate file to check
        file: PathBuf,
    },
    /// Draw an estate file into an image and exit
    Render {
        /// The estate file to draw
        file: PathBuf,

        /// Where to write the image; the extension picks the format (`.png`)
        #[arg(long, value_name = "IMAGE")]
        screenshot: PathBuf,

        #[command(flatten)]
        open: OpenArgs,
    },
    /// Serve the language server for estate files on stdin and stdout
    Lsp,
    /// Print the skill that teaches a coding agent to model a codebase as an
    /// estate file
    ///
    /// Save it where your agent looks for skills. For Claude Code:
    /// `mkdir -p ~/.claude/skills/gesso && gesso skill > ~/.claude/skills/gesso/SKILL.md`
    Skill,
}

/// Arguments of the viewer, which is what runs when no subcommand is named.
#[derive(Args, Debug)]
struct ViewArgs {
    /// The estate file to draw; it is drawn again whenever it changes
    file: Option<PathBuf>,

    #[command(flatten)]
    open: OpenArgs,
}

/// Which composites start out open.
#[derive(Args, Debug, Clone, Default)]
pub struct OpenArgs {
    /// Start with this entity open, by path (`web`, `shop/api`); repeatable
    #[arg(long, value_name = "PATH")]
    pub open: Vec<String>,

    /// Start with every entity open
    #[arg(long, conflicts_with = "open")]
    pub open_all: bool,
}

fn main() -> ExitCode {
    let cli = Cli::parse();

    let result = match cli.command {
        Some(Command::Check { file }) => cli::check::run(&file),
        Some(Command::Render {
            file,
            screenshot,
            open,
        }) => cli::view::render(file, screenshot, open),
        Some(Command::Lsp) => cli::lsp::run().map(|()| ExitCode::SUCCESS),
        Some(Command::Skill) => cli::skill::run().map(|()| ExitCode::SUCCESS),
        None => match cli.view.file {
            Some(file) => cli::view::view(file, cli.view.open),
            None => {
                use clap::CommandFactory;
                Cli::command().print_help().ok();
                return ExitCode::FAILURE;
            }
        },
    };

    match result {
        Ok(code) => code,
        Err(error) => {
            eprintln!("gesso: {error:#}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod test_cli {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn the_command_line_is_well_formed() {
        Cli::command().debug_assert();
    }

    #[test]
    fn a_bare_file_opens_the_viewer() {
        let cli = Cli::parse_from(["gesso", "shop.ron", "--open", "web", "--open", "shop/api"]);
        assert!(cli.command.is_none());
        assert_eq!(cli.view.file, Some(PathBuf::from("shop.ron")));
        assert_eq!(cli.view.open.open, ["web", "shop/api"]);
    }

    /// The README's first step. Without the subcommand it is taken for a file
    /// to open.
    #[test]
    fn skill_is_a_command_and_not_a_file() {
        let cli = Cli::parse_from(["gesso", "skill"]);
        assert!(matches!(cli.command, Some(Command::Skill)));
        assert_eq!(cli.view.file, None);
    }

    #[test]
    fn render_needs_somewhere_to_write() {
        assert!(Cli::try_parse_from(["gesso", "render", "shop.ron"]).is_err());
        let cli = Cli::parse_from([
            "gesso",
            "render",
            "shop.ron",
            "--screenshot",
            "shop.png",
            "--open-all",
        ]);
        let Some(Command::Render { open, .. }) = cli.command else {
            panic!("expected render");
        };
        assert!(open.open_all);
    }
}
