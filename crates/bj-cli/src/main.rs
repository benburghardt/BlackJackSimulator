use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use bj_sim::aggregator::Estimate;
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
        /// Override output directory, which must not hold a run yet
        #[arg(long = "out")]
        out_dir: Option<String>,
        /// Write the first N rounds' events to events.jsonl [FR-IO-016]
        #[arg(long, value_name = "N")]
        events: Option<u64>,
    },
    /// Check an experiment without simulating [FR-RUN-015]
    Validate {
        /// Path to experiment TOML config file
        config: PathBuf,
    },
    /// Measure rounds per second [FR-RUN-016]
    Bench {
        /// Strategy ID or path to a TOML chart file
        #[arg(long, value_name = "ID", default_value = "book_card")]
        strategy: String,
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
                if id_or_path == "basic_computed" {
                    anyhow::bail!(
                        "the chart of basic_computed depends on the rules: write it to a file with \
                         `bjsim strategy compute --rules <rules.toml> -o chart.toml`, then show that file"
                    );
                }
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
            events,
        } => {
            let overrides =
                bj_sim::RunOverrides { rounds, seed, threads, out_dir, events_jsonl_rounds: events };
            run_experiment(&config, &overrides)
        }
        Commands::Validate { config } => validate(&config),
        Commands::Bench { strategy } => bench(&strategy),
        Commands::Replay {
            run,
            chunk,
            round,
            events,
        } => replay(&run, chunk, round, events),
    }
}

/// Run a simulation experiment (or sweep) from a TOML config file. [FR-RUN-008] [FR-RUN-011]
fn run_experiment(config_path: &Path, overrides: &bj_sim::RunOverrides) -> Result<()> {
    let outcome = bj_io::run::run_experiment_file(config_path, overrides, &mut |id, total, desc| {
        if total > 1 {
            eprintln!("Sweep point {}/{} (config_id {id}): {desc}", id + 1, total);
        }
    })
    .with_context(|| config_path.display().to_string())?;
    print_warnings(&outcome.warnings);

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
        let dollars = |units: f64| match m.experiment.dollars_per_unit {
            Some(d) => format!(" (${:.2})", units * d),
            None => String::new(),
        };
        for seat in &m.seats {
            eprintln!(
                "  Seat {} ({}): mean_net={:.6}{}, 95% CI [{:.6}, {:.6}]",
                seat.index,
                seat.strategy_id,
                seat.mean_net,
                dollars(seat.mean_net),
                seat.ci_95_lower,
                seat.ci_95_upper,
            );
            if seat.total_shoes > 0 {
                eprintln!(
                    "    per shoe ({} shoes): mean_net={:.4}, 95% CI [{:.4}, {:.4}]",
                    seat.total_shoes,
                    seat.mean_net_per_shoe,
                    seat.ci_95_lower_per_shoe,
                    seat.ci_95_upper_per_shoe,
                );
            }
            print_betting(seat, dollars);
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

/// What a seat's bets came to. [FR-BET-009] [FR-BET-010]
fn print_betting(seat: &bj_sim::manifest::ManifestSeat, dollars: impl Fn(f64) -> String) {
    let interval = |e: &Estimate, show: &dyn Fn(f64) -> String| {
        let end = |v: Option<f64>| v.map_or("none".into(), show);
        format!("{}, 95% CI [{}, {}]", show(e.value), end(e.ci_95_lower), end(e.ci_95_upper))
    };
    let percent = |v: f64| format!("{:.3}%", v * 100.0);
    if let Some(r) = &seat.return_per_initial_bet {
        let bet = seat.mean_initial_bet;
        eprintln!("    per initial bet (mean {bet:.3}{}): {}", dollars(bet), interval(r, &percent));
    }
    if let Some((n0, score)) = seat.n0.as_ref().zip(seat.score.as_ref()) {
        eprintln!("    N0: {} rounds", interval(n0, &|v| format!("{v:.0}")));
        eprintln!("    SCORE: {}", interval(score, &|v| format!("{v:.2}")));
    }
    if let Some(s) = &seat.sessions {
        eprintln!("    {} sessions of {:.0} rounds on average", s.count, s.mean_rounds);
        eprintln!("    risk of ruin: {}", interval(&s.risk_of_ruin, &percent));
        let units = |v: f64| format!("{v:.2}{}", dollars(v));
        eprintln!("    mean drawdown: {}", interval(&s.mean_drawdown, &units));
    }
}

/// [FR-RUN-015]
fn validate(config_path: &Path) -> Result<()> {
    // The same context as `run_experiment`, so the whole message matches.
    let checked = bj_io::run::check_experiment_file(config_path)
        .with_context(|| config_path.display().to_string())?;
    print_warnings(&checked.warnings);

    let points = &checked.expansion.points;
    let first = &points[0].config;
    println!(
        "{}: valid, {} warning(s). Experiment {:?}: {} point(s), {} rounds each, {} seat(s)",
        config_path.display(),
        checked.warnings.len(),
        first.name,
        points.len(),
        first.rounds,
        first.seats.len(),
    );
    Ok(())
}

/// [FR-RUN-016]
fn bench(strategy: &str) -> Result<()> {
    let result = bj_sim::bench::measure(strategy, std::time::Duration::from_secs(2))
        .with_context(|| format!("benchmarking {strategy}"))?;
    if cfg!(debug_assertions) {
        eprintln!("warning: this is a debug build, many times slower than --release");
    }
    println!(
        "{strategy}: {:.0} rounds/sec ({} rounds in {:.2}s; one seat, one thread, {}, no output)",
        result.rounds_per_sec(),
        result.rounds,
        result.elapsed.as_secs_f64(),
        bj_sim::bench::RULES_SUMMARY,
    );
    Ok(())
}

/// Replay a specific round from a completed run. [FR-IO-005]
fn replay(
    run_dir: &Path,
    chunk_idx: u64,
    round_idx: u64,
    print_events: bool,
) -> Result<()> {
    let manifest_path = run_dir.join("manifest.json");
    if !manifest_path.exists() && run_dir.join("sweep.json").exists() {
        anyhow::bail!(
            "{} holds a sweep: replay one of its point-NNN folders, such as {}",
            run_dir.display(),
            run_dir.join("point-000").display()
        );
    }
    let manifest_text = std::fs::read_to_string(&manifest_path)
        .with_context(|| format!("reading manifest from {}", manifest_path.display()))?;
    let mut replay = bj_sim::RunReplay::from_manifest(&manifest_text)
        .with_context(|| format!("replaying {}", manifest_path.display()))?
        .at_chunk(chunk_idx)?;

    let chunk_rounds = replay.config().rounds_in_chunk(chunk_idx);
    if round_idx >= chunk_rounds {
        anyhow::bail!(
            "round index {} is out of range for chunk {} (max {})",
            round_idx, chunk_idx, chunk_rounds - 1
        );
    }

    // Play rounds 0..=round_idx, keeping only the target round's events.
    let mut events = Vec::new();
    let mut last_round = 0;
    while let Some(e) = replay.next_event()? {
        // Bankroll sessions that end early shorten a chunk. [FR-BET-006]
        if e.chunk != chunk_idx {
            break;
        }
        last_round = e.round;
        if e.round == round_idx {
            let done = matches!(e.event, bj_core::GameEvent::RoundEnd);
            events.push(e.event);
            if done {
                break;
            }
        }
    }
    if last_round < round_idx {
        anyhow::bail!(
            "round index {} is out of range for chunk {} (max {})",
            round_idx, chunk_idx, last_round
        );
    }
    let result = replay.last_result().context("the round did not finish")?;

    if print_events {
        eprintln!("--- Events for chunk {} round {} ---", chunk_idx, round_idx);
        for event in &events {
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

    Ok(())
}

/// [FR-STRAT-022] [FR-STRAT-023]
fn print_warnings(warnings: impl IntoIterator<Item = impl std::fmt::Display>) {
    for w in warnings {
        eprintln!("warning: {w}");
    }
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
                let file = bj_strategy::loader::read_chart_file(&path)
                    .with_context(|| format!("loading chart from {}", path.display()))?;
                let warnings = file.warnings(rules);
                print_warnings(warnings.iter().map(|w| format!("chart {id_or_path}: {w}")));
                Ok(file.chart)
            } else if bj_sim::resolve::STRATEGIES.iter().any(|(name, _)| *name == id_or_path) {
                anyhow::bail!("{id_or_path} is a valid strategy, but it has no chart to print or compare")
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
    let as_experiment = bj_sim::ExperimentConfig::from_toml(&text);
    if let Ok(config) = as_experiment {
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
    // An experiment that does not load has its own reason to give.
    if toml::from_str::<toml::Table>(&text).is_ok_and(|t| t.contains_key("experiment")) {
        as_experiment.with_context(|| format!("reading rules from {}", path.display()))?;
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
