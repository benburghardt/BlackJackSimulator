use std::path::{Path, PathBuf};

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
    /// Run a simulation experiment [FR-RUN-008]
    Run {
        /// Path to experiment TOML config file
        config: PathBuf,
        /// Override number of rounds
        #[arg(long)]
        rounds: Option<u64>,
        /// Override master seed
        #[arg(long)]
        seed: Option<u64>,
        /// Override thread count (0 = all cores)
        #[arg(long)]
        threads: Option<usize>,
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
        Commands::Run {
            config,
            rounds,
            seed,
            threads,
        } => run_experiment(&config, rounds, seed, threads),
    }
}

/// Run a simulation experiment from a TOML config file. [FR-RUN-008]
fn run_experiment(
    config_path: &Path,
    rounds_override: Option<u64>,
    seed_override: Option<u64>,
    threads_override: Option<usize>,
) -> Result<()> {
    let mut config = bj_sim::ExperimentConfig::from_file(config_path)
        .with_context(|| format!("loading config from {}", config_path.display()))?;

    // Apply CLI overrides.
    if let Some(r) = rounds_override {
        config.rounds = r;
    }
    if let Some(s) = seed_override {
        config.seed = s;
    }
    if let Some(t) = threads_override {
        config.threads = t;
    }

    let threads_used = if config.threads == 0 {
        rayon::current_num_threads()
    } else {
        config.threads
    };

    eprintln!(
        "Running experiment {:?}: {} rounds, seed={}, {} threads, {} seat(s)",
        config.name,
        config.rounds,
        config.seed,
        threads_used,
        config.seats.len(),
    );

    let start = chrono::Utc::now();
    let result = bj_sim::run_experiment(&config)
        .with_context(|| "simulation failed")?;
    let end = chrono::Utc::now();

    let manifest =
        bj_sim::Manifest::build(&config, &result, start, end, threads_used);

    // Print manifest JSON to stdout.
    println!("{}", manifest.to_json());

    // Print summary to stderr.
    let wall = manifest.timing.wall_clock_secs;
    eprintln!(
        "Completed in {:.2}s ({:.0} seat-rounds/sec)",
        wall, manifest.timing.throughput_seat_rounds_per_sec
    );
    for seat in &manifest.seats {
        eprintln!(
            "  Seat {} ({}): mean_net={:.6}, 95% CI [{:.6}, {:.6}]",
            seat.index,
            seat.strategy_id,
            seat.mean_net,
            seat.ci_95_lower,
            seat.ci_95_upper,
        );
    }

    Ok(())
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
