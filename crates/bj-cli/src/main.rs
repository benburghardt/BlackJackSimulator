use std::path::{Path, PathBuf};
use std::sync::Arc;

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

/// Resolve the output directory template, substituting `{name}` and `{timestamp}`.
fn resolve_output_dir(template: &str, name: &str) -> PathBuf {
    let timestamp = chrono::Utc::now().format("%Y%m%d_%H%M%S").to_string();
    let resolved = template
        .replace("{name}", name)
        .replace("{timestamp}", &timestamp);
    PathBuf::from(resolved)
}

/// Run a simulation experiment from a TOML config file. [FR-RUN-008]
fn run_experiment(
    config_path: &Path,
    rounds_override: Option<u64>,
    seed_override: Option<u64>,
    threads_override: Option<usize>,
    out_dir_override: Option<String>,
) -> Result<()> {
    let config_toml_text = std::fs::read_to_string(config_path)
        .with_context(|| format!("reading config from {}", config_path.display()))?;
    let mut config = bj_sim::ExperimentConfig::from_toml(&config_toml_text)
        .with_context(|| format!("parsing config from {}", config_path.display()))?;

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
    if let Some(d) = out_dir_override {
        config.output.dir = Some(d);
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

    // Set up output directory and writer if output is requested. [FR-IO-006]
    let output_dir = if config.output.wants_output() {
        let dir_template = config.output.dir.as_deref().unwrap_or("runs/{name}/{timestamp}");
        let dir = resolve_output_dir(dir_template, &config.name);
        Some(dir)
    } else {
        None
    };

    // Ensure output directory exists when any output is needed.
    if let Some(ref out_dir) = output_dir {
        std::fs::create_dir_all(out_dir)
            .with_context(|| format!("creating output dir: {}", out_dir.display()))?;
    }

    type WriterArc = Arc<dyn Fn(u64, &[bj_sim::HandRow], &[bj_sim::DecisionRow]) -> Result<(), bj_sim::SimError> + Send + Sync>;
    let chunk_writer: Option<WriterArc> =
        if config.output.wants_row_output() {
            if let Some(ref out_dir) = output_dir {
                // Create output directories for rows.
                let hands_format = config.output.hands;
                let decisions_format = config.output.decisions;

                if !hands_format.is_none() {
                    let hands_dir = out_dir.join("hands");
                    std::fs::create_dir_all(&hands_dir)
                        .with_context(|| format!("creating hands dir: {}", hands_dir.display()))?;
                }
                if !decisions_format.is_none() {
                    let decisions_dir = out_dir.join("decisions");
                    std::fs::create_dir_all(&decisions_dir)
                        .with_context(|| format!("creating decisions dir: {}", decisions_dir.display()))?;
                }

                let out_dir_clone = out_dir.clone();
                Some(Arc::new(move |chunk_idx: u64, hand_rows: &[bj_sim::HandRow], decision_rows: &[bj_sim::DecisionRow]| {
                // Write hands. [FR-IO-001]
                if !hand_rows.is_empty() {
                    let hands_dir = out_dir_clone.join("hands");
                    if hands_format.wants_parquet() {
                        let path = hands_dir.join(format!("part-{chunk_idx:06}.parquet"));
                        bj_io::parquet_writer::write_hands_parquet(&path, hand_rows)
                            .map_err(|e| bj_sim::SimError::Io(std::io::Error::other(e.to_string())))?;
                    }
                    if hands_format.wants_csv() {
                        let path = hands_dir.join(format!("part-{chunk_idx:06}.csv"));
                        bj_io::csv_writer::write_hands_csv(&path, hand_rows)
                            .map_err(|e| bj_sim::SimError::Io(std::io::Error::other(e.to_string())))?;
                    }
                }

                // Write decisions. [FR-IO-002]
                if !decision_rows.is_empty() {
                    let decisions_dir = out_dir_clone.join("decisions");
                    if decisions_format.wants_parquet() {
                        let path = decisions_dir.join(format!("part-{chunk_idx:06}.parquet"));
                        bj_io::parquet_writer::write_decisions_parquet(&path, decision_rows)
                            .map_err(|e| bj_sim::SimError::Io(std::io::Error::other(e.to_string())))?;
                    }
                    if decisions_format.wants_csv() {
                        let path = decisions_dir.join(format!("part-{chunk_idx:06}.csv"));
                        bj_io::csv_writer::write_decisions_csv(&path, decision_rows)
                            .map_err(|e| bj_sim::SimError::Io(std::io::Error::other(e.to_string())))?;
                    }
                }
                Ok(())
            }))
            } else {
                None
            }
        } else {
            None
        };

    let start = chrono::Utc::now();
    let writer_ref: Option<&bj_sim::ChunkWriterFn> = chunk_writer.as_deref();
    let mut result = bj_sim::run_experiment(&config, writer_ref)
        .with_context(|| "simulation failed")?;
    let end = chrono::Utc::now();

    // Write manifest. [FR-RUN-007]
    if let Some(ref out_dir) = output_dir {
        result.output_dir = Some(out_dir.clone());
    }

    let manifest =
        bj_sim::Manifest::build(&config, &result, start, end, threads_used, config_toml_text.clone());

    if let Some(ref out_dir) = output_dir {
        let manifest_path = out_dir.join("manifest.json");
        std::fs::write(&manifest_path, manifest.to_json())
            .with_context(|| format!("writing manifest to {}", manifest_path.display()))?;

        // Write Excel summary workbook. [FR-IO-008]
        if config.output.excel_summary {
            if let Some(ref ea) = result.excel_accumulators {
                let xlsx_path = out_dir.join("summary.xlsx");
                bj_io::excel_writer::write_summary(
                    &xlsx_path,
                    &manifest,
                    &result.seat_accumulators,
                    ea,
                    &config_toml_text,
                )
                .with_context(|| format!("writing Excel summary to {}", xlsx_path.display()))?;
                eprintln!("Excel summary written to {}", xlsx_path.display());
            }
        }

        eprintln!("Output written to {}", out_dir.display());
    }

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

/// Replay a specific round from a completed run. [FR-IO-005]
fn replay(
    run_dir: &Path,
    chunk_idx: u64,
    round_idx: u64,
    print_events: bool,
) -> Result<()> {
    use bj_core::{Decision, Step, Table};
    use bj_core::event::EventLog;
    use bj_sim::seed::derive_chunk_seed;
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
    let chunk_seed = derive_chunk_seed(config.seed, chunk_idx);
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
