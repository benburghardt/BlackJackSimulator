//! The configuration a run used, with every default filled in, and the files it
//! read. The manifest holds both, so that a run replays the same after a default
//! has changed, and is refused after a file has. [FR-IO-025]

use std::path::Path;

use bj_core::Rules;
use bj_strategy::{BetLimits, KellyBettor, SpreadBettor};
use serde::{Deserialize, Serialize};
use toml::{Table, Value};

use crate::config::{ExperimentConfig, OutputConfig, OutputFormat, SeatConfig, DEFAULT_OUTPUT_DIR};
use crate::error::SimError;
use crate::resolve::{base_seat, visit_files, STRATEGIES};
use crate::sha256::sha256_hex;

// Defaults of the strategies' options, for `resolve` and `option_default`.
pub(crate) const P_INSURANCE: f64 = 0.5; // [FR-STRAT-019]
pub(crate) const ERROR_RATE: f64 = 0.0;
pub(crate) const SCOPE: &str = "first_decision";
pub(crate) const HOLE_MODE: &str = "approx";
pub(crate) const OBJECTIVE: &str = "round";
pub(crate) const ROUND_COST: f64 = 0.0;
pub(crate) const CHOOSE_BETS: bool = false;

impl ExperimentConfig {
    /// This experiment as an experiment file that leaves nothing out. Reading it
    /// back with `from_table` gives the same run.
    pub fn resolved(&self) -> Result<Table, SimError> {
        let int = |n: u64| {
            i64::try_from(n).map(Value::Integer).map_err(|_| SimError::Config(format!("{n} is too large")))
        };
        let format = |f: OutputFormat| Value::from(f.name());

        let mut root = Table::new();
        let experiment = [
            ("name", Value::from(self.name.clone())),
            ("rounds", int(self.rounds)?),
            ("seed", int(self.seed)?),
            ("chunk_rounds", int(self.chunk_rounds)?),
            ("threads", int(self.threads as u64)?),
        ];
        root.insert("experiment".into(), table(experiment));
        let rules = Value::try_from(&self.rules);
        root.insert("rules".into(), rules.map_err(|e| SimError::Config(format!("rules: {e}")))?);

        let limits = self.betting.limits;
        let mut betting = vec![("min_bet", limits.min.into()), ("max_bet", limits.max.into())];
        betting.extend(self.betting.dollars_per_unit.map(|d| ("dollars_per_unit", d.into())));
        betting.push(("sit_out", self.betting.sit_out.into())); // [FR-BET-015]
        root.insert("betting".into(), table(betting));
        if let Some(b) = self.betting.bankroll {
            let bankroll = [("units", b.units.into()), ("session_rounds", int(b.session_rounds)?)];
            root.insert("bankroll".into(), table(bankroll));
        }

        let seats = self.seats.iter().map(|seat| {
            let params = seat_params(seat, &self.rules, limits)?;
            Ok(table([("strategy", seat.strategy.clone().into()), ("params", params.into())]))
        });
        root.insert("seats".into(), Value::Array(seats.collect::<Result<_, SimError>>()?));

        // Taken apart so that an option added there cannot be left out here.
        let OutputConfig {
            dir, hands, decisions, bets, sample_every, excel_summary, events_jsonl_rounds, counter_ev, round_ev,
        } = &self.output;
        let output = [
            ("dir", dir.as_deref().unwrap_or(DEFAULT_OUTPUT_DIR).into()),
            ("hands", format(*hands)),
            ("decisions", format(*decisions)),
            ("bets", format(*bets)),
            ("sample_every", int(*sample_every)?),
            ("excel_summary", (*excel_summary).into()),
            ("events_jsonl_rounds", int(*events_jsonl_rounds)?),
            ("counter_ev", (*counter_ev).into()),
            ("round_ev", (*round_ev).into()),
        ];
        root.insert("output".into(), table(output));
        Ok(root)
    }
}

fn table<'a>(entries: impl IntoIterator<Item = (&'a str, Value)>) -> Value {
    Value::Table(entries.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

fn seat_params(seat: &SeatConfig, rules: &Rules, limits: BetLimits) -> Result<Table, SimError> {
    let insures = seat.params.contains_key("insurance");
    let mut params = strategy_params(seat, rules, insures)?;
    // An oracle that chooses its bets has no bettor. Without `insurance`, the
    // strategy answers for itself.
    if params.get("choose_bets").and_then(Value::as_bool) != Some(true) {
        params.insert("bettor".into(), bettor(seat.params.get("bettor"), limits)?);
    }
    Ok(params)
}

/// A strategy's options, those of the strategies it wraps included.
fn strategy_params(seat: &SeatConfig, rules: &Rules, insures: bool) -> Result<Table, SimError> {
    let mut params: Table = seat.params.clone().into_iter().collect();
    let options = STRATEGIES.iter().find(|(name, _)| *name == seat.strategy).map_or(&[][..], |(_, o)| o);
    for option in options {
        if !params.contains_key(*option) {
            if let Some(value) = option_default(&seat.strategy, option, &params, rules, insures) {
                params.insert(option.to_string(), value);
            }
        }
    }
    if options.contains(&"base_params") {
        let base = strategy_params(&base_seat(seat)?, rules, insures)?;
        params.insert("base_params".into(), base.into());
    }
    Ok(params)
}

/// What a strategy uses for an option that is left out. `None` if there is no
/// default: the option must be given, or may not be with the seat's other options.
fn option_default(strategy: &str, option: &str, params: &Table, rules: &Rules, insures: bool) -> Option<Value> {
    Some(match (strategy, option) {
        ("dealer_mimic", "hit_soft_17") => rules.dealer_hits_soft_17.into(),
        ("random", "p_insurance") if !insures => P_INSURANCE.into(),
        ("noisy", "error_rate") => ERROR_RATE.into(),
        ("explore", "scope") => SCOPE.into(),
        ("oracle_hole", "mode") => HOLE_MODE.into(),
        ("oracle_shoe", "objective") => OBJECTIVE.into(),
        ("oracle_shoe", "round_cost") if params.get("objective").and_then(Value::as_str) == Some("shoe") => {
            ROUND_COST.into()
        }
        ("oracle_shoe", "choose_bets") => CHOOSE_BETS.into(),
        _ => return None,
    })
}

/// The table form of a seat's `bettor`, with its defaults.
fn bettor(given: Option<&Value>, limits: BetLimits) -> Result<Value, SimError> {
    let mut filled = match given {
        Some(Value::Table(t)) => t.clone(),
        Some(kind) => [("type".to_string(), kind.clone())].into_iter().collect(),
        None => [("type".to_string(), "flat".into())].into_iter().collect(),
    };
    let units = ("units", Value::from(limits.min));
    let kelly = KellyBettor::default();
    let defaults = match filled.get("type").and_then(Value::as_str) {
        Some("spread") => {
            let steps = SpreadBettor::DEFAULT_STEPS;
            let steps = steps.map(|(count, bet)| Value::Array(vec![f64::from(count).into(), bet.into()]));
            vec![units, ("steps", Value::Array(steps.to_vec()))]
        }
        Some("kelly") => vec![
            ("fraction", kelly.fraction.into()),
            ("base_edge", kelly.base_edge.into()),
            ("edge_per_count", kelly.edge_per_count.into()),
        ],
        Some("flat" | "martingale") => vec![units],
        Some("trained") => vec![("fraction", kelly.fraction.into())],
        // As `resolve_bettor` does, so that no type can be added there alone.
        _ => return Err(SimError::Strategy(format!("bettor: unknown type in {filled}"))),
    };
    for (option, value) in defaults {
        filled.entry(option).or_insert(value);
    }
    Ok(filled.into())
}

/// A file outside the experiment that a strategy or bettor reads, by its contents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StrategyFile {
    /// As the experiment names it.
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
}

/// The files a seat's strategy and bettor read, as the experiment names them.
fn files_of(seat: &SeatConfig) -> Result<Vec<String>, SimError> {
    let mut files = Vec::new();
    visit_files(&mut seat.clone(), &mut |path| {
        files.push(path.clone());
        Ok(())
    })?;
    Ok(files)
}

/// Every file the seats read, each once.
pub fn strategy_files(seats: &[SeatConfig]) -> Result<Vec<StrategyFile>, SimError> {
    let mut files: Vec<StrategyFile> = Vec::new();
    for path in seats.iter().map(files_of).collect::<Result<Vec<_>, _>>()?.into_iter().flatten() {
        if files.iter().any(|f| f.path == path) {
            continue;
        }
        let data = std::fs::read(&path).map_err(|e| SimError::Config(format!("cannot read {path}: {e}")))?;
        files.push(StrategyFile { path, bytes: data.len() as u64, sha256: sha256_hex(&data) });
    }
    Ok(files)
}

/// Refuse a file that is not what the run read. `seats` are as in the manifest,
/// and `located` the same with the paths where the files are now. A file that
/// cannot be read is left for its strategy to report.
pub fn check_files(recorded: &[StrategyFile], seats: &[SeatConfig], located: &[SeatConfig]) -> Result<(), SimError> {
    for (seat, located) in seats.iter().zip(located) {
        for (name, path) in files_of(seat)?.iter().zip(files_of(located)?) {
            let Some(file) = recorded.iter().find(|f| f.path == *name) else { continue };
            let Ok(data) = std::fs::read(Path::new(&path)) else { continue };
            if sha256_hex(&data) != file.sha256 {
                return Err(SimError::FileChanged { path, sha256: file.sha256.clone(), recorded: file.path.clone() });
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Charts and models, of a strategy, of one inside it, and of a bettor.
    /// [FR-IO-025] [FR-VIZ-012]
    #[test]
    fn every_file_a_seat_reads_is_recorded_checked_and_located() {
        let dir = std::env::temp_dir().join(format!("bjsim-files-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["a.toml", "b.json", "edge.json"] {
            std::fs::write(dir.join(name), name).unwrap();
        }
        let seat = |strategy: &str, params: &str| SeatConfig {
            strategy: strategy.into(),
            params: params.parse::<Table>().unwrap().into_iter().collect(),
        };
        let seats = [
            seat("b.json", "bettor = { type = 'trained', model = 'edge.json' }"),
            seat("noisy", "base = 'explore'\nbase_params = { base = 'a.toml' }\nbettor = 'flat'"),
        ];
        let mut located = seats.clone();
        crate::resolve::locate_charts(&mut located, std::slice::from_ref(&dir)).unwrap();
        let recorded: Vec<StrategyFile> = strategy_files(&located)
            .unwrap()
            .into_iter()
            .map(|f| StrategyFile { path: Path::new(&f.path).file_name().unwrap().to_str().unwrap().into(), ..f })
            .collect();
        let names: Vec<_> = recorded.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(names, ["b.json", "edge.json", "a.toml"]);
        check_files(&recorded, &seats, &located).unwrap();
        for name in names {
            std::fs::write(dir.join(name), "changed").unwrap();
            let error = check_files(&recorded, &seats, &located).unwrap_err().to_string();
            assert!(error.contains(&format!("{name} has changed")), "{error}");
            std::fs::write(dir.join(name), name).unwrap();
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
