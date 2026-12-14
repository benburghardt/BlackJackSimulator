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
        /// Override output directory
        #[arg(long = "out")]
        out_dir: Option<String>,
    },
    /// Replay a specific round from a completed run [FR-IO-005]
    Replay {
        /// Path to the run output directory (containing manifest.json)
        #[arg(long)]
        run: PathBuf,
        /// Chunk index to replay
        #[arg(long)]
        chunk: u64,
        /// Round index within the chunk to replay
        #[arg(long)]
        round: u64,
        /// Print event log for the target round
        #[arg(long)]
        events: bool,
    },
}

#[derive(Subcommand)]
enum StrategyAction {
    /// Print a strategy chart grid
    Show {
        /// Strategy ID (e.g. "book_card") or path to a TOML chart file
        id_or_path: String,
    },
    /// Compute optimal basic strategy chart from rules [FR-STRAT-013]
    Compute {
        /// Path to a TOML file containing [rules] (experiment config or standalone)
        #[arg(long)]
        rules: PathBuf,
        /// Output path for the computed chart TOML
        #[arg(short, long)]
        o: PathBuf,
    },
    /// Show cell differences between two charts [FR-STRAT-014]
    Diff {
        /// First chart: "book_card", "basic_computed", or path to TOML file
        a: String,
        /// Second chart: "book_card", "basic_computed", or path to TOML file
        b: String,
        /// Path to rules TOML (required when using "basic_computed")
        #[arg(long)]
        rules: Option<PathBuf>,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Commands::Strategy { action } => match action {
            StrategyAction::Show { id_or_path } => {
                let chart = load_chart(&id_or_path, None)?;
                print!("{}", bj_strategy::show::format_chart(&chart));
                Ok(())
            }
            StrategyAction::Compute { rules, o } => {
                let parsed_rules = load_rules(&rules)?;
                eprintln!("Computing basic strategy chart...");
                let chart = bj_strategy::computed::compute_basic_chart(&parsed_rules);
                bj_strategy::loader::write_chart_file(&o, &chart)
                    .with_context(|| format!("writing chart to {}", o.display()))?;
                eprintln!("Chart written to {}", o.display());
                Ok(())
            }
            StrategyAction::Diff { a, b, rules } => {
                let parsed_rules = rules.as_ref().map(|p| load_rules(p)).transpose()?;
                let chart_a = load_chart(&a, parsed_rules.as_ref())?;
                let chart_b = load_chart(&b, parsed_rules.as_ref())?;
                diff_charts(&chart_a, &chart_b);
                Ok(())
            }
        },
        Commands::Run {
            config,
            rounds,
            seed,
            threads,
            out_dir,
        } => run_experiment(&config, rounds, seed, threads, out_dir),
        Commands::Replay {
            run,
            chunk,
            round,
            events,
        } => replay(&run, chunk, round, events),
    }
}

/// Run a simulation experiment (or sweep) from a TOML config file. [FR-RUN-008] [FR-RUN-011]
fn run_experiment(
    config_path: &Path,
    rounds: Option<u64>,
    seed: Option<u64>,
    threads: Option<usize>,
    out_dir: Option<String>,
) -> Result<()> {
    let overrides = bj_sim::RunOverrides { rounds, seed, threads, out_dir };

    let outcome = bj_io::run::run_experiment_file(config_path, &overrides, &mut |id, total, desc| {
        if total > 1 {
            eprintln!("Sweep point {}/{} (config_id {id}): {desc}", id + 1, total);
        }
    })
    .with_context(|| format!("running {}", config_path.display()))?;

    let first = &outcome.points[0].manifest.experiment;
    eprintln!(
        "Experiment {:?}: {} point(s), {} rounds each, seed={}, {} threads",
        outcome.name,
        outcome.points.len(),
        first.rounds,
        first.seed,
        first.threads,
    );

    // Manifest (plain run) or sweep index (sweep) to stdout.
    println!("{}", outcome.to_json());

    for p in &outcome.points {
        let m = &p.manifest;
        if outcome.is_sweep {
            eprintln!("[{}] {}", p.point.config_id, bj_sim::sweep::describe(&p.point.params));
        }
        eprintln!(
            "  Completed in {:.2}s ({:.0} seat-rounds/sec)",
            m.timing.wall_clock_secs, m.timing.throughput_seat_rounds_per_sec
        );
        for seat in &m.seats {
            eprintln!(
                "  Seat {} ({}): mean_net={:.6}, 95% CI [{:.6}, {:.6}]",
                seat.index, seat.strategy_id, seat.mean_net, seat.ci_95_lower, seat.ci_95_upper,
            );
        }
    }
    if let Some(p) = &outcome.summary_path {
        eprintln!("Excel summary written to {}", p.display());
    }
    if let Some(d) = &outcome.output_dir {
        eprintln!("Output written to {}", d.display());
    }

    Ok(())
}

/// Replay a specific round from a completed run. [FR-IO-005]
fn replay(
    run_dir: &Path,
    chunk_idx: u64,
    round_idx: u64,
    print_events: bool,
) -> Result<()> {
    use bj_core::{Decision, Step, Table};
    use bj_core::event::EventLog;
    use bj_sim::seed::{derive_chunk_seed, derive_point_seed};
    use bj_sim::seed::splitmix64;
    use rand::SeedableRng;
    use rand_xoshiro::Xoshiro256PlusPlus;

    // Read manifest.
    let manifest_path = run_dir.join("manifest.json");
    let manifest_text = std::fs::read_to_string(&manifest_path)
        .with_context(|| format!("reading manifest from {}", manifest_path.display()))?;
    let manifest: bj_sim::Manifest = serde_json::from_str(&manifest_text)
        .with_context(|| "parsing manifest JSON")?;

    // Parse config from stored TOML.
    let config = bj_sim::ExperimentConfig::from_toml(&manifest.config_toml)
        .with_context(|| "parsing stored config TOML from manifest")?;

    // Validate chunk and round indices.
    let chunk_rounds = if chunk_idx == config.rounds / config.chunk_rounds && config.rounds % config.chunk_rounds > 0 {
        config.rounds % config.chunk_rounds
    } else {
        config.chunk_rounds
    };
    if round_idx >= chunk_rounds {
        anyhow::bail!(
            "round index {} is out of range for chunk {} (max {})",
            round_idx, chunk_idx, chunk_rounds - 1
        );
    }

    // Recreate table and RNGs from seed.
    // The stored TOML already carries any CLI overrides; config_id selects
    // the sweep point's stream. [FR-RUN-010]
    let point_seed = derive_point_seed(config.seed, manifest.experiment.config_id);
    let chunk_seed = derive_chunk_seed(point_seed, chunk_idx);
    let mut shoe_rng = Xoshiro256PlusPlus::seed_from_u64(chunk_seed);

    let num_seats = config.seats.len();
    let mut seat_rngs: Vec<bj_strategy::SeatRng> = (0..num_seats)
        .map(|seat_idx| {
            let seat_seed = splitmix64(chunk_seed.wrapping_add(seat_idx as u64 + 1));
            Xoshiro256PlusPlus::seed_from_u64(seat_seed)
        })
        .collect();

    let mut strats: Vec<Box<dyn bj_strategy::Strategy>> = config
        .seats
        .iter()
        .map(|seat| bj_sim::resolve::resolve_strategy(seat, &config.rules).unwrap())
        .collect();

    let mut table = Table::new(config.rules.clone());
    table.shuffle_and_burn(&mut shoe_rng, &mut ());

    // Play rounds 0..=round_idx, using EventLog only on the target round.
    for r in 0..=round_idx {
        if table.needs_shuffle() {
            table.shuffle_and_burn(&mut shoe_rng, &mut ());
        }

        let is_target = r == round_idx;
        let mut log = EventLog::default();

        let obs: &mut dyn bj_core::Observer = if is_target && print_events {
            &mut log
        } else {
            &mut ()
        };

        let mut step = table.begin_round(obs);

        loop {
            match step {
                Step::NeedDecision { seat, view, .. } => {
                    let action = strats[seat].decide(&view, &mut seat_rngs[seat]);
                    step = table.apply(Decision::Play(action), obs);
                }
                Step::NeedInsurance { seat, view } => {
                    let take = strats[seat].insurance(&view, &mut seat_rngs[seat]);
                    step = table.apply(Decision::Insurance(take), obs);
                }
                Step::NeedEvenMoney { seat, view } => {
                    let take = strats[seat].even_money(&view, &mut seat_rngs[seat]);
                    step = table.apply(Decision::EvenMoney(take), obs);
                }
                Step::RoundComplete(result) => {
                    if is_target {
                        // Print the round result as JSON.
                        if print_events {
                            eprintln!("--- Events for chunk {} round {} ---", chunk_idx, round_idx);
                            for event in &log.events {
                                eprintln!("  {:?}", event);
                            }
                            eprintln!("---");
                        }

                        // Print result summary.
                        println!("{{");
                        println!("  \"chunk\": {},", chunk_idx);
                        println!("  \"round\": {},", round_idx);
                        println!("  \"dealer_total\": {},", result.dealer_total);
                        println!("  \"dealer_blackjack\": {},", result.dealer_blackjack);
                        println!("  \"dealer_cards\": {:?},", result.dealer_cards.iter().map(|c| c.value()).collect::<Vec<_>>());
                        println!("  \"seats\": [");
                        for (si, seat) in result.seats.iter().enumerate() {
                            println!("    {{");
                            println!("      \"total_net\": {},", seat.total_net);
                            println!("      \"insurance_net\": {},", seat.insurance_net);
                            println!("      \"insured\": {},", seat.insured);
                            println!("      \"even_money_taken\": {},", seat.even_money_taken);
                            println!("      \"hands\": [");
                            for (hi, hand) in seat.hands.iter().enumerate() {
                                println!("        {{");
                                println!("          \"outcome\": \"{:?}\",", hand.outcome);
                                println!("          \"net\": {},", hand.net);
                                println!("          \"bet\": {},", hand.bet);
                                println!("          \"cards\": {:?},", hand.cards.iter().map(|c| c.value()).collect::<Vec<_>>());
                                println!("          \"doubled\": {},", hand.doubled);
                                println!("          \"surrendered\": {},", hand.surrendered);
                                println!("          \"is_blackjack\": {}", hand.is_blackjack);
                                let comma = if hi + 1 < seat.hands.len() { "," } else { "" };
                                println!("        }}{}", comma);
                            }
                            println!("      ]");
                            let comma = if si + 1 < result.seats.len() { "," } else { "" };
                            println!("    }}{}", comma);
                        }
                        println!("  ]");
                        println!("}}");
                    }
                    break;
                }
            }
        }
    }

    Ok(())
}

fn load_chart(id_or_path: &str, rules: Option<&bj_core::Rules>) -> Result<bj_strategy::CompiledChart> {
    match id_or_path {
        "book_card" => Ok(bj_strategy::book_card()),
        "basic_computed" => {
            let r = rules.ok_or_else(|| {
                anyhow::anyhow!("basic_computed requires --rules to be specified")
            })?;
            Ok(bj_strategy::computed::compute_basic_chart(r))
        }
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

/// Load rules from a TOML file. Supports both experiment configs and standalone [rules] files.
fn load_rules(path: &Path) -> Result<bj_core::Rules> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("reading rules from {}", path.display()))?;

    // Try parsing as a full experiment config first.
    if let Ok(config) = bj_sim::ExperimentConfig::from_toml(&text) {
        return Ok(config.rules);
    }

    // Try parsing as a standalone rules table.
    #[derive(serde::Deserialize)]
    struct RulesWrapper {
        rules: bj_core::Rules,
    }
    if let Ok(wrapper) = toml::from_str::<RulesWrapper>(&text) {
        return Ok(wrapper.rules);
    }

    // Try parsing directly as Rules.
    toml::from_str::<bj_core::Rules>(&text)
        .with_context(|| format!("parsing rules from {}", path.display()))
}

/// Print cell-by-cell differences between two charts.
fn diff_charts(a: &bj_strategy::CompiledChart, b: &bj_strategy::CompiledChart) {
    let dealer_labels = ["2", "3", "4", "5", "6", "7", "8", "9", "T", "A"];
    let mut count = 0;

    // Hard hands
    for total in 4u8..=21 {
        let idx = (total - 4) as usize;
        for (col, dlabel) in dealer_labels.iter().enumerate() {
            if a.hard[idx][col] != b.hard[idx][col] {
                println!(
                    "hard {:<3} vs {}: {} → {}",
                    total, dlabel, a.hard[idx][col], b.hard[idx][col]
                );
                count += 1;
            }
        }
    }

    // Soft hands
    for total in 12u8..=21 {
        let idx = (total - 12) as usize;
        for (col, dlabel) in dealer_labels.iter().enumerate() {
            if a.soft[idx][col] != b.soft[idx][col] {
                let label = if total == 12 {
                    "A,A*".to_string()
                } else {
                    format!("A,{}", total - 11)
                };
                println!(
                    "soft {:<3} vs {}: {} → {}",
                    label, dlabel, a.soft[idx][col], b.soft[idx][col]
                );
                count += 1;
            }
        }
    }

    // Pairs
    for value in 1u8..=10 {
        let idx = (value - 1) as usize;
        for (col, dlabel) in dealer_labels.iter().enumerate() {
            if a.pairs[idx][col] != b.pairs[idx][col] {
                let label = match value {
                    1 => "A,A".to_string(),
                    10 => "T,T".to_string(),
                    v => format!("{v},{v}"),
                };
                println!(
                    "pair {:<3} vs {}: {} → {}",
                    label, dlabel, a.pairs[idx][col], b.pairs[idx][col]
                );
                count += 1;
            }
        }
    }

    if count == 0 {
        println!("Charts are identical.");
    } else {
        println!("\n{count} cell(s) differ.");
    }
}
