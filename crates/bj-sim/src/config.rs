use std::collections::HashMap;
use std::path::Path;

use serde::Deserialize;

use bj_core::Rules;
use bj_strategy::BetLimits;

use crate::error::SimError;

/// Top-level experiment configuration parsed from TOML. [FR-RUN-001]
#[derive(Debug, Clone)]
pub struct ExperimentConfig {
    pub name: String,
    pub rounds: u64,
    pub seed: u64,
    pub chunk_rounds: u64,
    pub threads: usize,
    /// Sweep point index; 0 for a run without a sweep. [FR-RUN-009]
    pub config_id: u32,
    pub rules: Rules,
    pub seats: Vec<SeatConfig>,
    pub betting: BettingConfig,
    pub output: OutputConfig,
}

/// The table's money rules; each seat's bettor is one of its params.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BettingConfig {
    /// `[betting]`. [FR-BET-001]
    pub limits: BetLimits,
    /// `[bankroll]`; without it funds are unlimited and there are no sessions.
    /// [FR-BET-006]
    pub bankroll: Option<BankrollConfig>,
    /// Shows amounts in dollars as well; no result depends on it. [FR-BET-010]
    pub dollars_per_unit: Option<f64>,
    /// Whether a seat may bet nothing and only watch a round. [FR-BET-015]
    pub sit_out: bool,
}

/// What every seat starts a session with, and how long a session lasts. [FR-BET-006]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BankrollConfig {
    pub units: u32,
    pub session_rounds: u64,
}

impl Default for BankrollConfig {
    fn default() -> Self {
        BankrollConfig { units: 200, session_rounds: 500 }
    }
}

impl BettingConfig {
    fn from_raw(betting: Option<RawBetting>, bankroll: Option<BankrollConfig>) -> Result<Self, SimError> {
        let default = BetLimits::default();
        let betting = betting.unwrap_or_default();
        let config = BettingConfig {
            limits: BetLimits {
                min: betting.min_bet.unwrap_or(default.min),
                max: betting.max_bet.unwrap_or(default.max),
            },
            bankroll,
            dollars_per_unit: betting.dollars_per_unit,
            sit_out: betting.sit_out,
        };
        config.validate()?;
        Ok(config)
    }

    /// From an object holding the `betting` and `bankroll` tables. [FR-RUN-013]
    pub fn from_json(text: &str) -> Result<Self, SimError> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Raw {
            betting: Option<RawBetting>,
            bankroll: Option<BankrollConfig>,
        }
        let raw: Raw = serde_json::from_str(text).map_err(|e| SimError::Config(format!("betting: {e}")))?;
        Self::from_raw(raw.betting, raw.bankroll)
    }

    pub fn validate(&self) -> Result<(), SimError> {
        let BetLimits { min, max } = self.limits;
        if min < 1 || max < min {
            return Err(SimError::Config(format!(
                "betting: min_bet must be at least 1 and no more than max_bet, got {min} and {max}"
            )));
        }
        if let Some(d) = self.dollars_per_unit.filter(|d| !(d.is_finite() && *d > 0.0)) {
            return Err(SimError::Config(format!("betting: dollars_per_unit must be above 0, got {d}")));
        }
        if let Some(b) = self.bankroll {
            if b.units < min {
                return Err(SimError::Config(format!(
                    "bankroll: {} units do not cover the minimum bet of {min}",
                    b.units
                )));
            }
            if b.session_rounds == 0 {
                return Err(SimError::Config("bankroll: session_rounds must be > 0".into()));
            }
        }
        Ok(())
    }
}

/// Sessions are never cut short, so round counts are whole sessions. [FR-BET-006]
fn check_whole_sessions(name: &str, rounds: u64, session_rounds: u64) -> Result<(), SimError> {
    let over = rounds % session_rounds;
    if over == 0 {
        return Ok(());
    }
    let below = rounds - over;
    let nearest = if below == 0 || 2 * over >= session_rounds { below + session_rounds } else { below };
    Err(SimError::Config(format!(
        "{name} = {rounds} is not a multiple of bankroll.session_rounds = {session_rounds}; \
         the nearest valid value is {nearest}"
    )))
}

/// Per-seat configuration.
#[derive(Debug, Clone)]
pub struct SeatConfig {
    pub strategy: String,
    pub params: HashMap<String, toml::Value>,
}

/// Output format of the hands, decisions or bets table. [FR-IO-003]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputFormat {
    Parquet,
    Csv,
    Both,
    None,
}

impl OutputFormat {
    pub fn wants_parquet(self) -> bool {
        matches!(self, OutputFormat::Parquet | OutputFormat::Both)
    }

    pub fn wants_csv(self) -> bool {
        matches!(self, OutputFormat::Csv | OutputFormat::Both)
    }

    /// As in an experiment file.
    pub fn name(self) -> &'static str {
        match self {
            OutputFormat::Parquet => "parquet",
            OutputFormat::Csv => "csv",
            OutputFormat::Both => "both",
            OutputFormat::None => "none",
        }
    }

    pub fn is_none(self) -> bool {
        matches!(self, OutputFormat::None)
    }
}

/// The output directory unless `dir` names another. `bj-io` fills in the braces.
pub const DEFAULT_OUTPUT_DIR: &str = "runs/{name}/{timestamp}";

/// Output configuration. [FR-IO-003]
#[derive(Debug, Clone)]
pub struct OutputConfig {
    pub dir: Option<String>,
    pub hands: OutputFormat,
    pub decisions: OutputFormat,
    /// One row per bet (`FR-IO-030`).
    pub bets: OutputFormat,
    pub sample_every: u64,
    /// Write `summary.xlsx` (`FR-IO-008`, `FR-IO-015`).
    pub excel_summary: bool,
    /// Write the first N rounds' events to `events.jsonl`; 0 writes none (`FR-IO-016`).
    pub events_jsonl_rounds: u64,
    /// Record the perfect counter's EV of each legal action with every decision
    /// (`FR-IO-022`).
    pub counter_ev: bool,
    /// Record what the round about to be dealt is worth with every bet (`FR-IO-030`).
    pub round_ev: bool,
}

impl OutputConfig {
    /// Whether any per-round output is requested (hands/decisions/bets tables).
    pub fn wants_row_output(&self) -> bool {
        !self.hands.is_none() || !self.decisions.is_none() || !self.bets.is_none()
    }

    /// Whether any output at all is requested (rows, excel summary or event log).
    pub fn wants_output(&self) -> bool {
        self.wants_row_output() || self.excel_summary || self.events_jsonl_rounds > 0
    }
}

// --- Raw TOML structs ---
//
// A field here is all it takes for a section or key to be accepted; any other
// is an error. Seat options are checked in `resolve`. [FR-RUN-001]

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawConfig {
    experiment: RawExperiment,
    #[serde(default)]
    rules: Option<toml::Value>,
    #[serde(default)]
    seats: Option<Vec<RawSeat>>,
    #[serde(default)]
    betting: Option<RawBetting>,
    #[serde(default)]
    bankroll: Option<BankrollConfig>,
    #[serde(default)]
    output: Option<RawOutput>,
    #[serde(default)]
    sweep: Option<toml::Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawExperiment {
    name: String,
    rounds: u64,
    seed: u64,
    #[serde(default = "default_chunk_rounds")]
    chunk_rounds: u64,
    #[serde(default)]
    threads: usize,
}

fn default_chunk_rounds() -> u64 {
    10_000
}

#[derive(Deserialize)]
struct RawSeat {
    strategy: String,
    #[serde(flatten)]
    params: HashMap<String, toml::Value>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawBetting {
    min_bet: Option<u32>,
    max_bet: Option<u32>,
    dollars_per_unit: Option<f64>,
    #[serde(default)]
    sit_out: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawOutput {
    dir: Option<String>,
    #[serde(default)]
    hands: Option<String>,
    #[serde(default)]
    decisions: Option<String>,
    #[serde(default)]
    bets: Option<String>,
    #[serde(default)]
    sample_every: Option<u64>,
    #[serde(default)]
    excel_summary: Option<bool>,
    #[serde(default)]
    events_jsonl_rounds: Option<u64>,
    #[serde(default)]
    counter_ev: bool,
    #[serde(default)]
    round_ev: bool,
}

fn parse_output_format(s: &str) -> Result<OutputFormat, SimError> {
    match s.to_lowercase().as_str() {
        "parquet" => Ok(OutputFormat::Parquet),
        "csv" => Ok(OutputFormat::Csv),
        "both" => Ok(OutputFormat::Both),
        "none" => Ok(OutputFormat::None),
        _ => Err(SimError::Config(format!(
            "invalid output format {:?}, expected parquet/csv/both/none",
            s
        ))),
    }
}

impl ExperimentConfig {
    /// Parse an experiment config from TOML text. [FR-RUN-001]
    pub fn from_toml(text: &str) -> Result<Self, SimError> {
        Self::from_raw(toml::from_str(text)?)
    }

    /// An experiment that has been parsed already, such as the one in a manifest.
    /// [FR-IO-025]
    pub fn from_table(table: toml::Table) -> Result<Self, SimError> {
        Self::from_raw(table.try_into()?)
    }

    fn from_raw(raw: RawConfig) -> Result<Self, SimError> {
        if raw.sweep.is_some() {
            return Err(SimError::Config(
                "config has a [sweep] section; expand it with sweep::expand_sweep first".into(),
            ));
        }

        let seats_in_rules = raw.rules.as_ref().and_then(|r| r.get("seats")).cloned();

        // Parse rules: start from defaults, overlay TOML values.
        let mut rules = match raw.rules {
            Some(val) => rules_over_defaults(val)?,
            None => Rules::default(),
        };

        // Parse seats.
        let seats_raw = raw.seats.unwrap_or_default();
        if seats_raw.is_empty() {
            return Err(SimError::Config("at least one [[seats]] entry is required".into()));
        }
        if seats_raw.len() > 7 {
            return Err(SimError::Config(format!(
                "max 7 seats, got {}",
                seats_raw.len()
            )));
        }

        // Set seat count from [[seats]] array length.
        if let Some(given) = seats_in_rules.filter(|s| s.as_integer() != Some(seats_raw.len() as i64)) {
            return Err(SimError::Config(format!(
                "rules: `seats` is {given}, but there are {} [[seats]] entries; it can be left out",
                seats_raw.len()
            )));
        }
        rules.seats = seats_raw.len() as u8;
        rules.validate()?;

        let seats: Vec<SeatConfig> = seats_raw
            .into_iter()
            .map(|s| Ok(SeatConfig { strategy: s.strategy, params: flatten_seat_params(s.params)? }))
            .collect::<Result<_, SimError>>()?;

        let output = match raw.output {
            Some(o) => {
                let hands = match o.hands.as_deref() {
                    Some(s) => parse_output_format(s)?,
                    None => OutputFormat::None,
                };
                let decisions = match o.decisions.as_deref() {
                    Some(s) => parse_output_format(s)?,
                    None => OutputFormat::None,
                };
                let bets = match o.bets.as_deref() {
                    Some(s) => parse_output_format(s)?,
                    None => OutputFormat::None,
                };
                let sample_every = o.sample_every.unwrap_or(1);
                if sample_every == 0 {
                    return Err(SimError::Config("sample_every must be > 0".into()));
                }
                // [FR-IO-022]
                if o.counter_ev && decisions.is_none() {
                    return Err(SimError::Config(
                        "output: counter_ev adds columns to the decisions table, so it needs `decisions`".into(),
                    ));
                }
                // [FR-IO-030]
                if o.round_ev {
                    if bets.is_none() {
                        return Err(SimError::Config(
                            "output: round_ev is a column of the bets table, so it needs `bets`".into(),
                        ));
                    }
                    bj_strategy::RoundEv::new(&rules)
                        .map_err(|why| SimError::Config(format!("output: round_ev can be calculated {why}")))?;
                }
                OutputConfig {
                    dir: o.dir,
                    hands,
                    decisions,
                    bets,
                    sample_every,
                    excel_summary: o.excel_summary.unwrap_or(false),
                    events_jsonl_rounds: o.events_jsonl_rounds.unwrap_or(0),
                    counter_ev: o.counter_ev,
                    round_ev: o.round_ev,
                }
            }
            None => OutputConfig {
                dir: None,
                hands: OutputFormat::None,
                decisions: OutputFormat::None,
                bets: OutputFormat::None,
                sample_every: 1,
                excel_summary: false,
                events_jsonl_rounds: 0,
                counter_ev: false,
                round_ev: false,
            },
        };

        let exp = raw.experiment;
        if exp.rounds == 0 {
            return Err(SimError::Config("rounds must be > 0".into()));
        }
        if exp.chunk_rounds == 0 {
            return Err(SimError::Config("chunk_rounds must be > 0".into()));
        }

        let betting = BettingConfig::from_raw(raw.betting, raw.bankroll)?;
        if let Some(b) = betting.bankroll {
            check_whole_sessions("chunk_rounds", exp.chunk_rounds, b.session_rounds)?;
            check_whole_sessions("rounds", exp.rounds, b.session_rounds)?;
        }

        Ok(ExperimentConfig {
            name: exp.name,
            rounds: exp.rounds,
            seed: exp.seed,
            chunk_rounds: exp.chunk_rounds,
            threads: exp.threads,
            config_id: 0,
            rules,
            seats,
            betting,
            output,
        })
    }

    /// How many chunks a run is divided into.
    pub fn num_chunks(&self) -> u64 {
        self.rounds.div_ceil(self.chunk_rounds)
    }

    /// Rounds in one chunk: the last may be short, and past it there are none.
    /// With a bankroll this is the most it can play; sessions in which every
    /// seat is ruined end early. [FR-BET-006]
    pub fn rounds_in_chunk(&self, chunk: u64) -> u64 {
        self.rounds.saturating_sub(chunk.saturating_mul(self.chunk_rounds)).min(self.chunk_rounds)
    }

    /// Parse from a TOML file path. [FR-RUN-001]
    pub fn from_file(path: &Path) -> Result<Self, SimError> {
        let text = std::fs::read_to_string(path)?;
        Self::from_toml(&text)
    }
}

/// Rules from a table that may leave keys out. A key that is no rule is an
/// error. [FR-RUN-001] [FR-STRAT-013]
pub fn rules_over_defaults(given: toml::Value) -> Result<Rules, SimError> {
    // Merged as TOML, so that `Rules` itself still needs every key.
    let default_val = toml::Value::try_from(Rules::default())
        .map_err(|e| SimError::Config(format!("internal default serialization: {e}")))?;
    merge_toml_tables(default_val, given)
        .try_into::<Rules>()
        .map_err(|e| SimError::Config(format!("rules: {e}")))
}

/// Accept both seat param forms: flat keys beside `strategy`, and the
/// SPEC §8.1 inline table `params = { ... }`. Keys inside `params` win. [FR-RUN-001]
pub fn flatten_seat_params(
    mut params: HashMap<String, toml::Value>,
) -> Result<HashMap<String, toml::Value>, SimError> {
    match params.remove("params") {
        Some(toml::Value::Table(inner)) => params.extend(inner),
        Some(other) => {
            return Err(SimError::Config(format!("a seat's 'params' must be a table, got {other}")))
        }
        None => {}
    }
    Ok(params)
}

/// Merge two TOML values, with `overlay` taking priority over `base`.
fn merge_toml_tables(base: toml::Value, overlay: toml::Value) -> toml::Value {
    match (base, overlay) {
        (toml::Value::Table(mut base_map), toml::Value::Table(overlay_map)) => {
            for (k, v) in overlay_map {
                let merged = match base_map.remove(&k) {
                    Some(base_v) => merge_toml_tables(base_v, v),
                    None => v,
                };
                base_map.insert(k, merged);
            }
            toml::Value::Table(base_map)
        }
        (_base, overlay) => overlay,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_minimal() {
        let toml = r#"
[experiment]
name = "test"
rounds = 1000
seed = 42

[[seats]]
strategy = "book_card"
"#;
        let cfg = ExperimentConfig::from_toml(toml).unwrap();
        assert_eq!(cfg.name, "test");
        assert_eq!(cfg.rounds, 1000);
        assert_eq!(cfg.seed, 42);
        assert_eq!(cfg.chunk_rounds, 10_000);
        assert_eq!(cfg.seats.len(), 1);
        assert_eq!(cfg.rules.seats, 1);
        assert_eq!(cfg.rules.decks, 6); // default
    }

    #[test]
    fn parse_with_rules_override() {
        let toml = r#"
[experiment]
name = "test"
rounds = 1000
seed = 42

[rules]
decks = 8
dealer_hits_soft_17 = true

[[seats]]
strategy = "book_card"
"#;
        let cfg = ExperimentConfig::from_toml(toml).unwrap();
        assert_eq!(cfg.rules.decks, 8);
        assert!(cfg.rules.dealer_hits_soft_17);
        // Defaults preserved
        assert_eq!(cfg.rules.blackjack_payout, 1.5);
    }

    #[test]
    fn reject_zero_rounds() {
        let toml = r#"
[experiment]
name = "test"
rounds = 0
seed = 42

[[seats]]
strategy = "book_card"
"#;
        assert!(ExperimentConfig::from_toml(toml).is_err());
    }

    #[test]
    fn reject_no_seats() {
        let toml = r#"
[experiment]
name = "test"
rounds = 1000
seed = 42
"#;
        assert!(ExperimentConfig::from_toml(toml).is_err());
    }

    #[test]
    fn reject_sweep() {
        let toml = r#"
[experiment]
name = "test"
rounds = 1000
seed = 42

[[seats]]
strategy = "book_card"

[sweep]
foo = "bar"
"#;
        let err = ExperimentConfig::from_toml(toml).unwrap_err();
        assert!(err.to_string().contains("expand_sweep"));
    }

    #[test]
    fn seat_params_inline_table_form() {
        let toml = r#"
[experiment]
name = "test"
rounds = 1000
seed = 42

[[seats]]
strategy = "noisy"
params = { base = "book_card", error_rate = 0.05 }
"#;
        let cfg = ExperimentConfig::from_toml(toml).unwrap();
        assert_eq!(cfg.seats[0].params["base"].as_str(), Some("book_card"));
        assert_eq!(cfg.seats[0].params["error_rate"].as_float(), Some(0.05));
        assert!(!cfg.seats[0].params.contains_key("params"));
    }

    #[test]
    fn seat_params_captured() {
        let toml = r#"
[experiment]
name = "test"
rounds = 1000
seed = 42

[[seats]]
strategy = "noisy"
base = "book_card"
error_rate = 0.1
"#;
        let cfg = ExperimentConfig::from_toml(toml).unwrap();
        assert_eq!(cfg.seats[0].strategy, "noisy");
        assert!(cfg.seats[0].params.contains_key("base"));
        assert!(cfg.seats[0].params.contains_key("error_rate"));
    }
}
