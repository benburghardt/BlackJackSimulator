use std::path::{Path, PathBuf};

use bj_core::Rules;
use bj_strategy::{
    book_card, Bettor, CompiledChart, FlatBettor, loader::{load_chart_file, read_chart_file}, ChartStrategy, DealerMimic, ExploreScope,
    ExploreStrategy, IllustriousStrategy, InsuranceSetting, KellyBettor, MartingaleBettor, NoisyStrategy, OracleHoleMode, OracleHoleStrategy,
    OracleObjective, OracleShoeStrategy, PerfectCounterStrategy, Privileges, RandomStrategy,
    SpreadBettor, Strategy, TrainedBettor, TrainedStrategy, WithInsurance,
};

use crate::config::{BettingConfig, ExperimentConfig, SeatConfig};
use crate::error::SimError;
use crate::model_file::{is_model_path, load_bet_model, load_model};
use crate::resolved;

/// The built-in strategies with the options each reads. The path of a `.toml` chart
/// or a `.json` trained model is a strategy too, and reads none. [FR-RUN-002]
pub const STRATEGIES: &[(&str, &[&str])] = &[
    ("book_card", &[]),
    ("basic_computed", &[]),
    ("dealer_mimic", &["hit_soft_17"]),
    ("random", &["p_insurance"]),
    ("noisy", &["base", "base_params", "error_rate"]),
    ("explore", &["base", "base_params", "scope"]),
    ("oracle_hole", &["mode"]),
    ("oracle_shoe", &["choose_bets", "objective", "round_cost"]),
    ("illustrious_18", &[]),
    ("perfect_counter", &[]),
];

/// Options of the seat itself, whatever its strategy. [FR-STRAT-017] [FR-BET-001]
const SEAT_OPTIONS: &[&str] = &["bettor", "insurance"];

/// Process-level cache for computed basic strategy charts, keyed by rules hash.
/// Avoids recomputing the chart on every thread. [NFR-STRAT-002]
static COMPUTED_CHART_CACHE: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<u64, bj_strategy::CompiledChart>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

/// Compute a simple hash of the rules fields relevant to basic strategy.
fn rules_hash(rules: &Rules) -> u64 {
    use std::hash::{Hash, Hasher};
    use std::collections::hash_map::DefaultHasher;
    let mut h = DefaultHasher::new();
    // Hash each field that affects the computed chart.
    rules.decks.hash(&mut h);
    rules.dealer_hits_soft_17.hash(&mut h);
    // blackjack_payout doesn't affect the chart (only settlement)
    rules.hole_card.hash(&mut h);
    rules.enhc_lose.hash(&mut h);
    rules.surrender.hash(&mut h);
    rules.double_on.hash(&mut h);
    rules.double_after_split.hash(&mut h);
    rules.hit_split_aces.hash(&mut h);
    h.finish()
}

/// The `basic_computed` chart for these rules, computed once per rules hash
/// and process. [NFR-STRAT-002]
pub(crate) fn computed_chart(rules: &Rules) -> bj_strategy::CompiledChart {
    let mut cache = COMPUTED_CHART_CACHE.lock().unwrap();
    cache
        .entry(rules_hash(rules))
        .or_insert_with(|| bj_strategy::computed::compute_basic_chart(rules))
        .clone()
}

/// Resolve every seat of an experiment, rejecting tables that cannot be played.
pub fn resolve_seats(config: &ExperimentConfig) -> Result<Vec<Box<dyn Strategy>>, SimError> {
    let strategies = config
        .seats
        .iter()
        .map(|seat| resolve_strategy(seat, &config.rules))
        .collect::<Result<Vec<_>, _>>()?;

    // At most one oracle_shoe per table, wrapped ones included. [FR-STRAT-016]
    let oracles = strategies.iter().filter(|s| s.privileges().contains(Privileges::SHOE_ORDER));
    if oracles.count() > 1 {
        return Err(SimError::Config(
            "at most one oracle_shoe seat per table (nested oracles recurse without end)".into(),
        ));
    }
    reject_unpredictable_seats(&strategies)?;
    if config.betting.bankroll.is_some() && strategies.iter().any(|s| s.needs_predictable_table()) {
        reject_unplannable_bankroll(config)?;
    }
    if config.betting.sit_out && strategies.iter().any(|s| s.needs_predictable_table()) {
        reject_unplannable_absence(config)?;
    }
    Ok(strategies)
}

/// A whole-shoe oracle plans every later deal, so it must know who gets cards.
/// [FR-BET-015]
fn reject_unplannable_absence(config: &ExperimentConfig) -> Result<(), SimError> {
    for (i, seat) in config.seats.iter().enumerate() {
        if resolve_bettor(seat, &config.betting, &config.rules)?.may_sit_out() {
            return Err(SimError::Config(format!(
                "oracle_shoe with objective \"shoe\" needs a table it can predict, and with sit_out = true the \
                 bettor of seat {i} may sit rounds out; give that seat a \"flat\" bettor, use objective \"round\", \
                 or remove sit_out"
            )));
        }
    }
    Ok(())
}

/// A whole-shoe oracle follows its own money through the shoe, if it plays alone
/// and knows every later bet. See `money_plan`. [FR-BET-011]
fn reject_unplannable_bankroll(config: &ExperimentConfig) -> Result<(), SimError> {
    let bad = |why: &str| {
        Err(SimError::Config(format!(
            "oracle_shoe with objective \"shoe\" {why}; use objective \"round\" or remove [bankroll]"
        )))
    };
    let [seat] = config.seats.as_slice() else {
        return bad(
            "can play with a [bankroll] only alone at the table: its plan does not follow the \
             money of other seats",
        );
    };
    if get_f64_param(&seat.params, "round_cost", 0.0)? != 0.0 {
        return bad("cannot have a round_cost with a [bankroll]: its plan is for the most money");
    }
    if resolve_bettor(seat, &config.betting, &config.rules)?.fixed_units().is_none() {
        return bad(
            "can play with a [bankroll] only with a \"flat\" bettor or choose_bets = true: its \
             plan must know every later bet",
        );
    }
    Ok(())
}

/// The bettors with the settings each reads. [FR-BET-001]
pub const BETTORS: &[(&str, &[&str])] = &[
    ("flat", &["units"]),
    ("spread", &["units", "steps"]),
    ("kelly", &["fraction", "base_edge", "edge_per_count"]),
    ("martingale", &["units"]),
    ("trained", &["model", "fraction"]),
];

/// The bettor of a seat, by name or as a table with its settings, such as
/// `{ type = "flat", units = 5 }`. Without one the seat bets the table minimum.
/// [FR-BET-001] [FR-BET-002] [FR-BET-003] [FR-BET-004] [FR-BET-005] [FR-BET-013]
pub fn resolve_bettor(
    seat: &SeatConfig,
    betting: &BettingConfig,
    rules: &Rules,
) -> Result<Box<dyn Bettor>, SimError> {
    let bad = |why: String| SimError::Strategy(format!("bettor: {why}"));
    let empty = toml::Table::new();
    let (kind, params) = match seat.params.get("bettor") {
        None => ("flat", &empty),
        Some(toml::Value::String(kind)) => (kind.as_str(), &empty),
        Some(toml::Value::Table(t)) => match t.get("type") {
            Some(toml::Value::String(kind)) => (kind.as_str(), t),
            _ => return Err(bad("a table needs a 'type', such as { type = \"flat\", units = 5 }".into())),
        },
        Some(other) => return Err(bad(format!("must be a name or a table, got {other}"))),
    };
    let Some((_, known)) = BETTORS.iter().find(|(name, _)| *name == kind) else {
        let names: Vec<_> = BETTORS.iter().map(|(name, _)| format!("{name:?}")).collect();
        return Err(bad(format!("unknown type {kind:?}, expected one of {}", names.join(", "))));
    };
    if let Some(key) = params.keys().find(|k| *k != "type" && !known.contains(&k.as_str())) {
        return Err(bad(format!("{kind} has no param '{key}'")));
    }
    let limits = betting.limits;
    // The bet to start from: the table minimum unless `units` says otherwise.
    let units = || match params.get("units") {
        None => Ok(limits.min),
        // [FR-BET-015]
        Some(toml::Value::Integer(0)) if kind == "spread" && betting.sit_out => Ok(0),
        Some(toml::Value::Integer(0)) if kind == "spread" => Err(bad(
            "units = 0 sits rounds out below the first step, which the table must allow: set sit_out = true in \
             [betting]"
                .into(),
        )),
        Some(toml::Value::Integer(n)) if (limits.min as i64..=limits.max as i64).contains(n) => Ok(*n as u32),
        Some(other) => Err(bad(format!(
            "units must be a whole number within the table limits, {} to {}, got {other}",
            limits.min, limits.max
        ))),
    };
    let number = |name: &str, default: f64| match params.get(name) {
        None => Ok(default),
        Some(v) => as_number(v).ok_or_else(|| bad(format!("{name} must be a number, got {v}"))),
    };
    let needs_bankroll = || match betting.bankroll {
        Some(_) => Ok(()),
        None => Err(bad(format!("{kind} bets a share of the bankroll, so it needs a [bankroll]"))),
    };
    let fraction = || match number("fraction", KellyBettor::default().fraction)? {
        fraction if fraction <= 0.0 => Err(bad(format!("fraction must be above 0, got {fraction}"))),
        fraction => Ok(fraction),
    };
    match kind {
        "flat" => {
            Ok(Box::new(FlatBettor::new(units()?)))
        }
        "spread" => {
            let steps = match params.get("steps") {
                None => SpreadBettor::DEFAULT_STEPS.to_vec(),
                Some(v) => spread_steps(v).ok_or_else(|| {
                    bad(format!(
                        "steps must be [true count, units] pairs with rising counts and whole units \
                         of at least 1, such as [[2, 2], [3, 4]], got {v}"
                    ))
                })?,
            };
            let units = units()?;
            if units == 0 && steps.is_empty() {
                return Err(bad("a spread with units = 0 needs steps, or it never bets".into()));
            }
            // Compared as they are bet, moved into the table limits.
            let mut bet = if units == 0 { 0 } else { units.clamp(limits.min, limits.max) };
            for &(count, step) in &steps {
                let next = step.clamp(limits.min, limits.max);
                if next < bet {
                    return Err(bad(format!(
                        "a spread must not bet less as the count rises, but this one goes from {bet} to {next} \
                         at a true count of {count}. units is the bet below the first step, and does not \
                         scale the steps"
                    )));
                }
                bet = next;
            }
            Ok(Box::new(SpreadBettor::new(units, steps)))
        }
        "kelly" => {
            needs_bankroll()?;
            let default = KellyBettor::default();
            let kelly = KellyBettor {
                fraction: fraction()?,
                base_edge: number("base_edge", default.base_edge)?,
                edge_per_count: number("edge_per_count", default.edge_per_count)?,
            };
            if kelly.edge_per_count < 0.0 {
                return Err(bad(format!("edge_per_count must not be negative, got {}", kelly.edge_per_count)));
            }
            Ok(Box::new(kelly))
        }
        "martingale" => {
            Ok(Box::new(MartingaleBettor::new(units()?, limits.max)))
        }
        // [FR-BET-013]
        "trained" => {
            needs_bankroll()?;
            let Some(toml::Value::String(file)) = params.get("model") else {
                return Err(bad("trained needs a 'model', the path of a .json file".into()));
            };
            let model = load_bet_model(file)?;
            model.check_rules(rules).map_err(|e| SimError::Model { file: file.clone(), why: e.to_string() })?;
            Ok(Box::new(TrainedBettor::new(model, fraction()?)))
        }
        other => unreachable!("{other} is in BETTORS but is not made here"),
    }
}

fn as_number(value: &toml::Value) -> Option<f64> {
    let number = value.as_float().or_else(|| value.as_integer().map(|n| n as f64))?;
    number.is_finite().then_some(number)
}

fn spread_steps(value: &toml::Value) -> Option<Vec<(f32, u32)>> {
    let steps = value
        .as_array()?
        .iter()
        .map(|step| match step.as_array()?.as_slice() {
            [count, units] => {
                let units = u32::try_from(units.as_integer()?).ok().filter(|&n| n >= 1)?;
                Some((as_number(count)? as f32, units))
            }
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    steps.windows(2).all(|w| w[0].0 < w[1].0).then_some(steps)
}

/// What to tell the user about the charts and indices the seats play from, each
/// message once. [FR-STRAT-022] [FR-STRAT-023] [FR-STRAT-024] [FR-ENGINE-007]
pub fn chart_warnings(seats: &[SeatConfig], rules: &Rules) -> Result<Vec<String>, SimError> {
    let mut out = Vec::new();
    for seat in seats {
        let mut seat = seat.clone();
        while matches!(seat.strategy.as_str(), "noisy" | "explore") {
            seat = base_seat(&seat)?;
        }
        let (kind, warnings) = match seat.strategy.as_str() {
            "book_card" => ("chart", book_card().unplayable_cells(rules)),
            "illustrious_18" => ("strategy", IllustriousStrategy::warnings(rules)),
            path if path.ends_with(".toml") => {
                ("chart", read_chart_file(Path::new(path))?.warnings(Some(rules)))
            }
            _ => continue,
        };
        for warning in warnings {
            let warning = format!("{kind} {}: {warning}", seat.strategy);
            if !out.contains(&warning) {
                out.push(warning);
            }
        }
    }
    Ok(out)
}

/// Whether a setting is the path of a file that a strategy or bettor reads.
fn is_file_path(value: &str) -> bool {
    value.ends_with(".toml") || value.ends_with(".json")
}

/// Call `visit` with each file that a seat reads: its strategy, and any option of it,
/// of the strategies inside it or of its bettor that is a path. No option is
/// anything else that looks like one. Always in the same order.
/// [FR-VIZ-012] [FR-IO-025]
pub(crate) fn visit_files(
    seat: &mut SeatConfig,
    visit: &mut dyn FnMut(&mut String) -> Result<(), SimError>,
) -> Result<(), SimError> {
    fn walk(
        value: &mut toml::Value,
        visit: &mut dyn FnMut(&mut String) -> Result<(), SimError>,
    ) -> Result<(), SimError> {
        match value {
            toml::Value::String(path) if is_file_path(path) => visit(path),
            toml::Value::Array(values) => values.iter_mut().try_for_each(|v| walk(v, visit)),
            toml::Value::Table(table) => table.iter_mut().try_for_each(|(_, v)| walk(v, visit)),
            _ => Ok(()),
        }
    }
    if is_file_path(&seat.strategy) {
        visit(&mut seat.strategy)?;
    }
    let mut params: Vec<_> = seat.params.iter_mut().collect();
    params.sort_by(|a, b| a.0.cmp(b.0));
    params.into_iter().try_for_each(|(_, value)| walk(value, visit))
}

/// Replace each relative path of a file that a seat reads by the full path of the
/// first of `folders` that has the file. For a program that is not run from the
/// folder `bjsim run` was. [FR-VIZ-012]
pub fn locate_charts(seats: &mut [SeatConfig], folders: &[PathBuf]) -> Result<(), SimError> {
    let mut locate = |file: &mut String| {
        if Path::new(file).is_absolute() {
            return Ok(());
        }
        match folders.iter().map(|f| f.join(&*file)).find(|p| p.is_file()) {
            Some(path) => {
                // Collected again so that it has one kind of separator.
                *file = path.components().collect::<PathBuf>().to_string_lossy().into_owned();
                Ok(())
            }
            None => Err(SimError::ChartNotFound {
                chart: file.clone(),
                folders: folders.iter().map(|f| f.display().to_string()).collect(),
            }),
        }
    };
    seats.iter_mut().try_for_each(|seat| visit_files(seat, &mut locate))
}

/// Why the results of an explore seat do not show which first play is best, if they
/// do not. A first play is only worth what the plays after it make of it, so those
/// must be good ones. [FR-IO-012]
pub(crate) fn unranked_reason(
    seat: &SeatConfig,
    strategy: &dyn Strategy,
    basic: &CompiledChart,
) -> Result<Option<String>, SimError> {
    if get_string_param(&seat.params, "scope")?.as_deref() == Some("all") {
        return Ok(Some("scope is all, so later plays are random".into()));
    }
    let base = base_seat(seat)?.strategy;
    let is_sound = match base.as_str() {
        "book_card" | "basic_computed" | "illustrious_18" | "perfect_counter" => true,
        path if path.ends_with(".toml") => strategy.chart().is_some_and(|c| c.hits_and_stands_like(basic)),
        path if is_model_path(path) => strategy.model().is_some_and(|m| m.hits_and_stands_like(basic)),
        _ => false,
    };
    Ok((!is_sound).then(|| format!("base {base} does not play on like basic strategy")))
}

/// The chart or model file a seat plays from, through any `noisy` or `explore` around it.
/// [FR-VIZ-012]
pub fn chart_file(seat: &SeatConfig) -> Result<Option<String>, SimError> {
    let mut seat = seat.clone();
    while matches!(seat.strategy.as_str(), "noisy" | "explore") {
        seat = base_seat(&seat)?;
    }
    Ok(is_file_path(&seat.strategy).then_some(seat.strategy))
}

/// A whole-shoe oracle plans rounds ahead, so every seat's answers must be
/// predictable. That includes its own: `noisy` around one, for example, would
/// not play the plan. [FR-STRAT-025]
fn reject_unpredictable_seats(strategies: &[Box<dyn Strategy>]) -> Result<(), SimError> {
    if !strategies.iter().any(|s| s.needs_predictable_table()) {
        return Ok(());
    }
    match strategies.iter().position(|s| !s.is_predictable()) {
        None => Ok(()),
        Some(i) => Err(SimError::Config(format!(
            "oracle_shoe with objective \"shoe\" needs a table it can predict, and the play of \
             seat {i} ({}) cannot be predicted",
            strategies[i].id()
        ))),
    }
}

/// The `objective` and `round_cost` params of an `oracle_shoe` seat. [FR-STRAT-025]
fn oracle_objective(
    params: &std::collections::HashMap<String, toml::Value>,
) -> Result<OracleObjective, SimError> {
    let round_cost = get_f64_param(params, "round_cost", resolved::ROUND_COST)?;
    if !round_cost.is_finite() || round_cost < 0.0 {
        return Err(SimError::Strategy(format!(
            "oracle_shoe round_cost must be 0 or more, got {round_cost}"
        )));
    }
    match get_string_param(params, "objective")?.as_deref() {
        None | Some(resolved::OBJECTIVE) if params.contains_key("round_cost") => Err(SimError::Strategy(
            "oracle_shoe round_cost needs objective = \"shoe\"".into(),
        )),
        None | Some(resolved::OBJECTIVE) => Ok(OracleObjective::Round),
        Some("shoe") => Ok(OracleObjective::Shoe { round_cost }),
        Some(other) => Err(SimError::Strategy(format!(
            "oracle_shoe objective must be \"round\" or \"shoe\", got {other:?}"
        ))),
    }
}

/// Resolve a seat config's strategy string + params into a boxed Strategy. [FR-RUN-002]
pub fn resolve_strategy(
    seat: &SeatConfig,
    rules: &Rules,
) -> Result<Box<dyn Strategy>, SimError> {
    check_options(seat, None)?;
    let insurance = insurance_setting(seat)?;
    let strategy = resolve_unwrapped(seat, rules, insurance)?;
    Ok(match insurance {
        Some(setting) => Box::new(WithInsurance::new(strategy, setting)),
        None => strategy,
    })
}

/// The options a strategy reads, or `None` for an unknown strategy.
fn strategy_options(strategy: &str) -> Option<&'static [&'static str]> {
    if is_file_path(strategy) {
        return Some(&[]);
    }
    STRATEGIES.iter().find(|(name, _)| *name == strategy).map(|(_, options)| *options)
}

fn unknown_strategy(name: &str) -> SimError {
    let known: Vec<String> = STRATEGIES.iter().map(|(name, _)| format!("{name:?}")).collect();
    SimError::Strategy(format!(
        "unknown strategy: {name:?}, expected {} or the path of a .toml chart file or a .json trained model",
        known.join(", ")
    ))
}

/// Reject an option that nothing would read. `wrapper` is the strategy whose
/// `base_params` these are, or `None` for the seat's own. [FR-RUN-002]
fn check_options(seat: &SeatConfig, wrapper: Option<&str>) -> Result<(), SimError> {
    let name = &seat.strategy;
    let Some(own) = strategy_options(name) else {
        return Err(unknown_strategy(name));
    };
    let of_seat = if wrapper.is_none() { SEAT_OPTIONS } else { &[] };
    let known = [own, of_seat].concat();
    // The first in order, so that the message does not vary between runs.
    let Some(key) = seat.params.keys().filter(|k| !known.contains(&k.as_str())).min() else {
        return Ok(());
    };

    let reads = |strategy: Option<&str>| {
        strategy.and_then(strategy_options).is_some_and(|options| options.contains(&key.as_str()))
    };
    let base = seat.params.get("base").and_then(|b| b.as_str()).filter(|_| own.contains(&"base"));
    let hint = if wrapper.is_some() && SEAT_OPTIONS.contains(&key.as_str()) {
        "it belongs on the seat, not in 'base_params'".to_string()
    } else if reads(base) {
        format!("it belongs in 'base_params', with the options of the base {}", base.unwrap_or_default())
    } else if reads(wrapper) {
        format!("it belongs beside 'base', with the options of {}", wrapper.unwrap_or_default())
    } else if known.is_empty() {
        "it takes none".to_string()
    } else {
        format!("it takes {}", known.join(", "))
    };
    Err(SimError::Strategy(format!("unknown option '{key}' for {name}: {hint}")))
}

/// The seat's strategy, before its `insurance` setting is applied. The setting
/// is still given to a strategy whose plays depend on it, a base included.
fn resolve_unwrapped(
    seat: &SeatConfig,
    rules: &Rules,
    insurance: Option<InsuranceSetting>,
) -> Result<Box<dyn Strategy>, SimError> {
    let das = rules.double_after_split;

    match seat.strategy.as_str() {
        "book_card" => {
            let chart = book_card();
            Ok(Box::new(ChartStrategy::new(chart, das)))
        }
        "basic_computed" => {
            Ok(Box::new(ChartStrategy::new(computed_chart(rules), das)))
        }
        "dealer_mimic" => {
            let hit_soft_17 = get_bool_param(&seat.params, "hit_soft_17", rules.dealer_hits_soft_17)?; // [FR-STRAT-020]
            Ok(Box::new(DealerMimic::new(hit_soft_17)))
        }
        "random" => {
            let p_insurance = get_probability(&seat.params, "p_insurance", resolved::P_INSURANCE)?; // [FR-STRAT-019]
            Ok(Box::new(RandomStrategy::new(p_insurance)))
        }
        "noisy" => {
            let error_rate = get_probability(&seat.params, "error_rate", resolved::ERROR_RATE)?;
            let base = resolve_unwrapped(&base_seat(seat)?, rules, insurance)?;
            Ok(Box::new(NoisyStrategy::new(base, error_rate)))
        }
        "explore" => {
            let base = resolve_unwrapped(&base_seat(seat)?, rules, insurance)?;
            // [FR-STRAT-018]
            let scope = match get_string_param(&seat.params, "scope")?.as_deref() {
                None | Some(resolved::SCOPE) => ExploreScope::FirstDecision,
                Some("all") => ExploreScope::All,
                Some(other) => {
                    return Err(SimError::Strategy(format!(
                        "explore scope must be 'first_decision' or 'all', got {other:?}"
                    )))
                }
            };
            Ok(Box::new(ExploreStrategy::new(base).with_scope(scope)))
        }
        "oracle_hole" => {
            let mode_str = get_string_param(&seat.params, "mode")?
                .unwrap_or_else(|| resolved::HOLE_MODE.to_string());
            let mode = match mode_str.as_str() {
                "approx" => OracleHoleMode::Approx,
                "exact" => OracleHoleMode::Exact,
                other => {
                    return Err(SimError::Strategy(format!(
                        "oracle_hole mode must be 'approx' or 'exact', got {:?}",
                        other
                    )));
                }
            };
            Ok(Box::new(OracleHoleStrategy::with_insurance(rules, mode, insurance)))
        }
        "oracle_shoe" => {
            let objective = oracle_objective(&seat.params)?;
            let oracle = OracleShoeStrategy::with_objective(objective);
            // [FR-BET-011]
            if !get_bool_param(&seat.params, "choose_bets", resolved::CHOOSE_BETS)? {
                return Ok(Box::new(oracle));
            }
            if objective == OracleObjective::Round {
                return Err(SimError::Strategy(
                    "oracle_shoe choose_bets needs objective = \"shoe\"".into(),
                ));
            }
            if seat.params.contains_key("bettor") {
                return Err(SimError::Strategy(
                    "a seat sets both 'choose_bets' and 'bettor'; give only one".into(),
                ));
            }
            Ok(Box::new(oracle.choosing_bets()))
        }
        // [FR-STRAT-024]
        "illustrious_18" => Ok(Box::new(IllustriousStrategy::new(computed_chart(rules), das))),
        // [FR-STRAT-026]
        "perfect_counter" => Ok(Box::new(PerfectCounterStrategy::with_insurance(rules, insurance))),
        other => {
            // Try as a .toml file path.
            if other.ends_with(".toml") {
                let path = Path::new(other);
                let chart = load_chart_file(path)?;
                Ok(Box::new(ChartStrategy::new(chart, das)))
            } else if is_model_path(other) {
                Ok(Box::new(trained(other, rules)?))
            } else {
                Err(unknown_strategy(other))
            }
        }
    }
}

/// A trained model as a player at a table with these rules. [FR-STRAT-029]
fn trained(file: &str, rules: &Rules) -> Result<TrainedStrategy, SimError> {
    let fail = |why: String| SimError::Model { file: file.into(), why };
    let model = load_model(file)?;
    if STRATEGIES.iter().any(|(name, _)| *name == model.name) {
        return Err(fail(format!("its name, {:?}, is that of a built-in strategy", model.name)));
    }
    model.check_rules(rules).map_err(|e| fail(e.to_string()))?;
    TrainedStrategy::new(model, rules, computed_chart(rules)).map_err(|e| fail(e.to_string()))
}

/// A seat's `insurance`: `"never"`, `"always"` or `{ p = 0.x }`. [FR-STRAT-017]
fn insurance_setting(seat: &SeatConfig) -> Result<Option<InsuranceSetting>, SimError> {
    let setting = match seat.params.get("insurance") {
        None => return Ok(None),
        Some(toml::Value::String(s)) if s == "never" => InsuranceSetting::Never,
        Some(toml::Value::String(s)) if s == "always" => InsuranceSetting::Always,
        Some(toml::Value::Table(t)) if t.len() == 1 && t.contains_key("p") => {
            let p = get_probability(&t.clone().into_iter().collect(), "p", 0.0)
                .map_err(|e| SimError::Strategy(format!("insurance: {e}")))?;
            InsuranceSetting::Probability(p)
        }
        Some(other) => {
            return Err(SimError::Strategy(format!(
                "insurance must be \"never\", \"always\" or {{ p = 0.x }}, got {other}"
            )))
        }
    };
    if sets_p_insurance(&seat.params) {
        return Err(SimError::Strategy(
            "a seat sets both 'insurance' and 'p_insurance'; give only one".into(),
        ));
    }
    Ok(Some(setting))
}

/// Whether a seat's params, or those of a strategy it wraps, set `p_insurance`.
fn sets_p_insurance<'a>(params: impl IntoIterator<Item = (&'a String, &'a toml::Value)>) -> bool {
    params.into_iter().any(|(key, value)| match value {
        toml::Value::Table(base) if key == "base_params" => sets_p_insurance(base),
        _ => key == "p_insurance",
    })
}

/// The strategy a `noisy` or `explore` seat wraps: `base`, configured by the
/// `base_params` table. [FR-STRAT-021]
pub(crate) fn base_seat(seat: &SeatConfig) -> Result<SeatConfig, SimError> {
    let strategy = get_string_param(&seat.params, "base")?.ok_or_else(|| {
        SimError::Strategy(format!("{} strategy requires 'base' param", seat.strategy))
    })?;
    let params = match seat.params.get("base_params") {
        Some(toml::Value::Table(t)) => t.clone().into_iter().collect(),
        Some(other) => {
            return Err(SimError::Strategy(format!("param 'base_params' must be a table, got {other}")))
        }
        None => Default::default(),
    };
    let base = SeatConfig { strategy, params };
    check_options(&base, Some(&seat.strategy))?;
    Ok(base)
}

fn get_bool_param(
    params: &std::collections::HashMap<String, toml::Value>,
    key: &str,
    default: bool,
) -> Result<bool, SimError> {
    match params.get(key) {
        Some(toml::Value::Boolean(b)) => Ok(*b),
        Some(other) => Err(SimError::Strategy(format!(
            "param '{key}' must be a boolean, got {other}"
        ))),
        None => Ok(default),
    }
}

fn get_f64_param(
    params: &std::collections::HashMap<String, toml::Value>,
    key: &str,
    default: f64,
) -> Result<f64, SimError> {
    match params.get(key) {
        Some(toml::Value::Float(f)) => Ok(*f),
        Some(toml::Value::Integer(i)) => Ok(*i as f64),
        Some(other) => Err(SimError::Strategy(format!("param '{key}' must be a number, got {other}"))),
        None => Ok(default),
    }
}

fn get_probability(
    params: &std::collections::HashMap<String, toml::Value>,
    key: &str,
    default: f64,
) -> Result<f64, SimError> {
    let p = get_f64_param(params, key, default)?;
    if !(0.0..=1.0).contains(&p) {
        return Err(SimError::Strategy(format!("param '{key}' must be between 0 and 1, got {p}")));
    }
    Ok(p)
}

fn get_string_param(
    params: &std::collections::HashMap<String, toml::Value>,
    key: &str,
) -> Result<Option<String>, SimError> {
    match params.get(key) {
        Some(toml::Value::String(s)) => Ok(Some(s.clone())),
        Some(other) => Err(SimError::Strategy(format!(
            "param '{key}' must be a string, got {other}"
        ))),
        None => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn default_rules() -> Rules {
        Rules::default()
    }

    #[test]
    fn resolve_book_card() {
        let seat = SeatConfig {
            strategy: "book_card".into(),
            params: HashMap::new(),
        };
        let s = resolve_strategy(&seat, &default_rules()).unwrap();
        assert_eq!(s.id(), "book_card");
    }

    #[test]
    fn resolve_basic_computed() {
        let seat = SeatConfig {
            strategy: "basic_computed".into(),
            params: HashMap::new(),
        };
        let s = resolve_strategy(&seat, &default_rules()).unwrap();
        assert_eq!(s.id(), "basic_computed");
    }

    #[test]
    fn resolve_dealer_mimic() {
        let seat = SeatConfig {
            strategy: "dealer_mimic".into(),
            params: HashMap::new(),
        };
        let s = resolve_strategy(&seat, &default_rules()).unwrap();
        assert_eq!(s.id(), "dealer_mimic");
    }

    #[test]
    fn resolve_random() {
        let seat = SeatConfig {
            strategy: "random".into(),
            params: HashMap::new(),
        };
        let s = resolve_strategy(&seat, &default_rules()).unwrap();
        assert_eq!(s.id(), "random");
    }

    #[test]
    fn resolve_noisy() {
        let mut params = HashMap::new();
        params.insert("base".into(), toml::Value::String("book_card".into()));
        params.insert("error_rate".into(), toml::Value::Float(0.1));
        let seat = SeatConfig {
            strategy: "noisy".into(),
            params,
        };
        let s = resolve_strategy(&seat, &default_rules()).unwrap();
        assert_eq!(s.id(), "noisy");
    }

    #[test]
    fn resolve_explore() {
        let mut params = HashMap::new();
        params.insert("base".into(), toml::Value::String("book_card".into()));
        let seat = SeatConfig {
            strategy: "explore".into(),
            params,
        };
        let s = resolve_strategy(&seat, &default_rules()).unwrap();
        assert_eq!(s.id(), "explore");
    }

    #[test]
    fn reject_unknown() {
        let seat = SeatConfig {
            strategy: "nonexistent".into(),
            params: HashMap::new(),
        };
        assert!(resolve_strategy(&seat, &default_rules()).is_err());
    }

    #[test]
    fn noisy_requires_base() {
        let seat = SeatConfig {
            strategy: "noisy".into(),
            params: HashMap::new(),
        };
        assert!(resolve_strategy(&seat, &default_rules()).is_err());
    }

    #[test]
    fn resolve_oracle_hole_approx() {
        let seat = SeatConfig {
            strategy: "oracle_hole".into(),
            params: HashMap::new(),
        };
        let s = resolve_strategy(&seat, &default_rules()).unwrap();
        assert_eq!(s.id(), "oracle_hole");
    }

    #[test]
    fn resolve_oracle_hole_exact() {
        let mut params = HashMap::new();
        params.insert("mode".into(), toml::Value::String("exact".into()));
        let seat = SeatConfig {
            strategy: "oracle_hole".into(),
            params,
        };
        let s = resolve_strategy(&seat, &default_rules()).unwrap();
        assert_eq!(s.id(), "oracle_hole");
    }

    #[test]
    fn resolve_oracle_hole_bad_mode() {
        let mut params = HashMap::new();
        params.insert("mode".into(), toml::Value::String("bad".into()));
        let seat = SeatConfig {
            strategy: "oracle_hole".into(),
            params,
        };
        assert!(resolve_strategy(&seat, &default_rules()).is_err());
    }

    fn oracle_shoe_with(params: &str) -> Result<Box<dyn Strategy>, SimError> {
        let params = toml::from_str(params).unwrap();
        resolve_strategy(&SeatConfig { strategy: "oracle_shoe".into(), params }, &default_rules())
    }

    /// [FR-STRAT-025]
    #[test]
    fn oracle_shoe_accepts_known_objectives_only() {
        assert!(oracle_shoe_with("objective = 'round'").is_ok());
        assert!(oracle_shoe_with("objective = 'shoe'").is_ok());
        assert!(oracle_shoe_with("objective = 'shoe'\nround_cost = 1.59").is_ok());
        for bad in [
            "objective = 'day'",
            "objective = 1",
            "objective = 'shoe'\nround_cost = 'a lot'",
            "objective = 'shoe'\nround_cost = -1",
            "objective = 'shoe'\nround_cost = inf",
            "objective = 'round'\nround_cost = 1",
            "round_cost = 1",
        ] {
            assert!(oracle_shoe_with(bad).is_err(), "{bad}");
        }
    }

    /// [FR-STRAT-025]
    #[test]
    fn whole_shoe_oracle_rejects_unpredictable_neighbors() {
        let table = |objective: &str, neighbor: &str| {
            let toml = format!(
                "[experiment]\nname = 't'\nrounds = 1\nseed = 1\n\
                 [[seats]]\nstrategy = 'oracle_shoe'\nparams = {{ objective = '{objective}' }}\n\
                 [[seats]]\n{neighbor}\n"
            );
            resolve_seats(&ExperimentConfig::from_toml(&toml).unwrap()).map(|s| s.len())
        };
        for neighbor in [
            "strategy = 'random'",
            "strategy = 'noisy'\nparams = { base = 'book_card', error_rate = 0.1 }",
            "strategy = 'explore'\nparams = { base = 'book_card' }",
        ] {
            let err = table("shoe", neighbor).unwrap_err().to_string();
            assert!(err.contains("cannot be predicted"), "{err}");
            assert_eq!(table("round", neighbor).unwrap(), 2);
        }
        for neighbor in ["book_card", "basic_computed", "dealer_mimic", "oracle_hole"] {
            assert_eq!(table("shoe", &format!("strategy = '{neighbor}'")).unwrap(), 2);
        }
        let err = table("round", "strategy = 'oracle_shoe'").unwrap_err().to_string();
        assert!(err.contains("at most one oracle_shoe"), "{err}");
    }

    /// [FR-STRAT-025]
    #[test]
    fn whole_shoe_oracle_cannot_be_wrapped_in_random_play() {
        let oracle = |objective| -> Box<dyn Strategy> {
            Box::new(OracleShoeStrategy::with_objective(objective))
        };
        let shoe = OracleObjective::Shoe { round_cost: 0.0 };
        assert!(reject_unpredictable_seats(&[oracle(shoe)]).is_ok());
        for (objective, ok) in [(OracleObjective::Round, true), (shoe, false)] {
            let noisy: Box<dyn Strategy> = Box::new(NoisyStrategy::new(oracle(objective), 0.1));
            let explore: Box<dyn Strategy> = Box::new(ExploreStrategy::new(oracle(objective)));
            assert_eq!(reject_unpredictable_seats(&[noisy]).is_ok(), ok);
            assert_eq!(reject_unpredictable_seats(&[explore]).is_ok(), ok);
        }
    }

    #[test]
    fn resolve_oracle_shoe() {
        let seat = SeatConfig {
            strategy: "oracle_shoe".into(),
            params: HashMap::new(),
        };
        let s = resolve_strategy(&seat, &default_rules()).unwrap();
        assert_eq!(s.id(), "oracle_shoe");
    }
}
