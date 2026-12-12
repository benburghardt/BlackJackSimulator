use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "bjsim", about = "Blackjack strategy simulator")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Strategy inspection commands
    Strategy {
        #[command(subcommand)]
        action: StrategyAction,
    },
}

#[derive(Subcommand)]
enum StrategyAction {
    /// Print a strategy chart grid
    Show {
        /// Strategy ID (e.g. "book_card") or path to a TOML chart file
        id_or_path: String,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Commands::Strategy { action } => match action {
            StrategyAction::Show { id_or_path } => {
                let chart = load_chart(&id_or_path)?;
                print!("{}", bj_strategy::show::format_chart(&chart));
                Ok(())
            }
        },
    }
}

fn load_chart(id_or_path: &str) -> Result<bj_strategy::CompiledChart> {
    // Check if it's a known built-in ID.
    match id_or_path {
        "book_card" => Ok(bj_strategy::book_card()),
        _ => {
            // Try as a file path.
            let path = PathBuf::from(id_or_path);
            if path.exists() {
                bj_strategy::loader::load_chart_file(&path)
                    .with_context(|| format!("loading chart from {}", path.display()))
            } else {
                anyhow::bail!(
                    "unknown strategy ID {:?} and no file found at that path",
                    id_or_path
                )
            }
        }
    }
}
