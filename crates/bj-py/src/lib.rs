//! Native module `bjsim._bjsim`. The public Python API (`bjsim.run`,
//! `bjsim.Env`, `RunResult`) is in `python/bjsim/__init__.py`; this layer only
//! converts values and releases the GIL around simulation work.

use std::collections::HashMap;
use std::path::PathBuf;

use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};

use bj_core::{Action, Rules};
use bj_io::schema::FeatureValue;
use bj_sim::config::{flatten_seat_params, SeatConfig};
use bj_sim::rows::remaining_by_value_to_rank;
use bj_sim::{AgentEnv, AgentObs, BetOffer, BettingConfig, EnvStep, RunOverrides};

/// Action codes as in the `decisions` table: H=0, S=1, D=2, P=3, R=4.
const ACTION_LETTERS: [char; 5] = ['H', 'S', 'D', 'P', 'R'];

/// Run an experiment file; returns the outcome as a JSON string. `show_progress` is
/// called with the text to show, from another thread. [FR-RUN-012] [FR-RUN-020]
#[pyfunction]
#[pyo3(signature = (path, rounds=None, seed=None, threads=None, out=None, show_progress=None))]
fn run_json(
    py: Python<'_>,
    path: PathBuf,
    rounds: Option<u64>,
    seed: Option<u64>,
    threads: Option<usize>,
    out: Option<String>,
    show_progress: Option<Py<PyAny>>,
) -> PyResult<String> {
    let overrides = RunOverrides { rounds, seed, threads, out_dir: out, ..Default::default() };
    let show = show_progress.map(|show| -> bj_io::progress::ShowProgress {
        // A run does not fail because this cannot be shown.
        Box::new(move |text: &str| Python::attach(|py| drop(show.call1(py, (text,)))))
    });
    let outcome = py
        .detach(|| bj_io::run::run_experiment_file_with(&path, &overrides, &mut |_, _, _| {}, show))
        .map_err(|e| PyRuntimeError::new_err(format!("{}: {e}", path.display())))?;

    let points: Vec<serde_json::Value> = outcome
        .points
        .iter()
        .map(|p| {
            serde_json::json!({
                "config_id": p.point.config_id,
                "params": p.point.params.iter().map(|(k, v)| (k.clone(), toml_to_json(v))).collect::<serde_json::Map<_, _>>(),
                "output_dir": p.output_dir.as_ref().map(|d| d.display().to_string()),
                "manifest": serde_json::from_str::<serde_json::Value>(&p.manifest.to_json()).unwrap_or_default(),
            })
        })
        .collect();
    let json = serde_json::json!({
        "run_id": outcome.run_id,
        "name": outcome.name,
        "is_sweep": outcome.is_sweep,
        "keys": outcome.keys,
        "output_dir": outcome.output_dir.as_ref().map(|d| d.display().to_string()),
        "summary_path": outcome.summary_path.as_ref().map(|d| d.display().to_string()),
        "points": points,
        "warnings": outcome.warnings,
    });
    Ok(json.to_string())
}

/// What is wrong with the files of `table` that a run wrote to `dir`, going by the
/// `tables` of its manifest. Only the format that `RunResult` lists is looked at:
/// Parquet if it was written, otherwise CSV. [FR-IO-026]
#[pyfunction]
fn table_problems(dir: PathBuf, tables_json: &str, table: &str) -> PyResult<Vec<String>> {
    let mut tables: std::collections::BTreeMap<String, bj_sim::manifest::ManifestTable> =
        serde_json::from_str(tables_json).map_err(|e| PyValueError::new_err(e.to_string()))?;
    tables.retain(|name, _| name == table);
    for t in tables.values_mut().filter(|t| t.parquet.is_some()) {
        t.csv = None;
    }
    Ok(bj_io::tables::table_problems(&dir, &tables)?)
}

/// `(name, role)` of each column of `"hands"`, `"decisions"` or `"bets"`. [FR-IO-020]
#[pyfunction]
fn column_roles(table: &str) -> PyResult<Vec<(&'static str, &'static str)>> {
    let roles = bj_io::schema::column_roles(table)
        .ok_or_else(|| PyValueError::new_err(format!("no table {table:?}; use \"hands\", \"decisions\" or \"bets\"")))?;
    Ok(roles.into_iter().map(|(name, role)| (name, role.name())).collect())
}

/// `(total, soft, pair, dealer_up, [hit, stand, double, split, surrender])`.
type ChartCell = (u8, bool, bool, u8, [Option<f64>; 5]);

/// The EVs of each cell of the computed basic strategy chart. [FR-STRAT-011]
#[pyfunction]
fn chart_evs(rules_json: &str) -> PyResult<Vec<ChartCell>> {
    let rules = parse_rules(rules_json)?;
    rules.validate().map_err(|e| PyValueError::new_err(e.to_string()))?;
    let cells = bj_strategy::computed::compute_cell_evs(&rules);
    Ok(cells
        .into_iter()
        .map(|c| {
            let evs = [Some(c.evs.hit), Some(c.evs.stand), c.evs.double, c.split, c.evs.surrender];
            (c.total, c.soft, c.pair, c.dealer_up, evs)
        })
        .collect())
}

fn toml_to_json(v: &toml::Value) -> serde_json::Value {
    serde_json::to_value(v).unwrap_or(serde_json::Value::Null)
}

fn value_error(e: bj_sim::SimError) -> PyErr {
    PyValueError::new_err(e.to_string())
}

/// `(obs or None, reward, done, info)` as returned by `Env.step`.
type StepTuple<'py> = (Option<Bound<'py, PyDict>>, f64, bool, Bound<'py, PyDict>);

/// Native environment behind `bjsim.Env`. [FR-RUN-013]
#[pyclass(unsendable, module = "bjsim._bjsim")]
struct NativeEnv {
    inner: AgentEnv,
    /// [FR-STRAT-022] [FR-STRAT-023]
    #[pyo3(get)]
    warnings: Vec<String>,
}

#[pymethods]
impl NativeEnv {
    /// `rules_json`: object of `Rules` fields (missing ones default).
    /// `seats_json`: array of `{"strategy": ..., "params": {...}}`, params
    /// may also be given flat beside `strategy`.
    /// `betting_json`: object with the `[betting]` and `[bankroll]` tables of an
    /// experiment file, both optional. [FR-BET-001] [FR-BET-006]
    #[new]
    #[pyo3(signature = (rules_json, seats_json, betting_json, seed, asks_insurance=false, asks_bets=false))]
    fn new(
        rules_json: &str,
        seats_json: &str,
        betting_json: &str,
        seed: u64,
        asks_insurance: bool,
        asks_bets: bool,
    ) -> PyResult<Self> {
        let rules = parse_rules(rules_json)?;
        let seats = parse_seats(seats_json)?;
        let warnings = bj_sim::resolve::chart_warnings(&seats, &rules).map_err(value_error)?;
        let betting = BettingConfig::from_json(betting_json).map_err(value_error)?;
        let mut inner = AgentEnv::with_betting(rules, seats.clone(), betting, seed).map_err(value_error)?;
        if asks_insurance {
            inner = inner.asking_insurance();
        }
        if asks_bets {
            inner = inner.asking_bets(&seats).map_err(value_error)?;
        }
        Ok(NativeEnv { inner, warnings })
    }

    fn reset<'py>(&mut self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let obs = self.inner.reset().map_err(value_error)?;
        obs_to_dict(py, &obs)
    }

    /// Returns `(obs or None, reward, done, info)`.
    fn step<'py>(
        &mut self,
        py: Python<'py>,
        action: &Bound<'py, PyAny>,
    ) -> PyResult<StepTuple<'py>> {
        let step = self.inner.step(parse_action(action)?);
        self.step_tuple(py, step, obs_to_dict)
    }

    /// Like `reset`, but the observation is the features of the decisions table.
    /// [FR-RUN-017]
    fn reset_features<'py>(&mut self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let obs = self.inner.reset().map_err(value_error)?;
        features_to_dict(py, &obs)
    }

    /// Like `step`, by the action codes of the decisions table. [FR-RUN-017]
    fn answer<'py>(&mut self, py: Python<'py>, code: u8) -> PyResult<StepTuple<'py>> {
        let step = self.inner.answer(code);
        self.step_tuple(py, step, features_to_dict)
    }

    /// Start a session. Returns what is known before its first bet. [FR-RUN-021]
    fn start_session<'py>(&mut self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let offer = self.inner.start_session().map_err(value_error)?;
        offer_to_dict(py, &offer)
    }

    /// The same before the next bet, or `None` if the session is over. [FR-RUN-021]
    fn next_bet<'py>(&mut self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyDict>>> {
        let offer = self.inner.next_bet().map_err(value_error)?;
        offer.map(|o| offer_to_dict(py, &o)).transpose()
    }

    /// Bet this many units. Returns what `answer` does. [FR-RUN-021]
    fn bet<'py>(&mut self, py: Python<'py>, units: u32) -> PyResult<StepTuple<'py>> {
        let step = self.inner.bet(units);
        self.step_tuple(py, step, features_to_dict)
    }

    #[getter]
    fn bankroll(&self) -> f64 {
        self.inner.bankroll()
    }

    /// `(min_bet, max_bet)`
    #[getter]
    fn limits(&self) -> (u32, u32) {
        let limits = self.inner.limits();
        (limits.min, limits.max)
    }

    #[getter]
    fn agent_seat(&self) -> usize {
        self.inner.agent_seat()
    }

    #[getter]
    fn skipped_rounds(&self) -> u64 {
        self.inner.skipped_rounds
    }

    #[getter]
    fn skipped_net(&self) -> f64 {
        self.inner.skipped_net
    }

    #[getter]
    fn skipped_return(&self) -> f64 {
        self.inner.skipped_return
    }

    /// [FR-RUN-022]
    #[getter]
    fn sat_out_rounds(&self) -> u64 {
        self.inner.sat_out_rounds
    }

    #[getter]
    fn allows_sitting_out(&self) -> bool {
        self.inner.allows_sitting_out()
    }
}

/// Turns an observation into the dict that Python gets.
type ObsToDict = for<'py> fn(Python<'py>, &AgentObs) -> PyResult<Bound<'py, PyDict>>;

impl NativeEnv {
    fn step_tuple<'py>(
        &self,
        py: Python<'py>,
        step: Result<EnvStep, bj_sim::SimError>,
        to_dict: ObsToDict,
    ) -> PyResult<StepTuple<'py>> {
        let info = PyDict::new(py);
        match step.map_err(value_error)? {
            EnvStep::Decision(obs) => Ok((Some(to_dict(py, &obs)?), 0.0, false, info)),
            EnvStep::Done { reward, result } => {
                let seat = &result.seats[self.inner.agent_seat()];
                let hands = PyList::empty(py);
                for h in &seat.hands {
                    let d = PyDict::new(py);
                    d.set_item("cards", h.cards.iter().map(|c| c.value()).collect::<Vec<u8>>())?;
                    d.set_item("outcome", format!("{:?}", h.outcome))?;
                    d.set_item("net", h.net)?;
                    d.set_item("bet", h.bet)?;
                    hands.append(d)?;
                }
                info.set_item("hands", hands)?;
                info.set_item("insurance_net", seat.insurance_net)?;
                info.set_item("dealer_cards", result.dealer_cards.iter().map(|c| c.value()).collect::<Vec<u8>>())?;
                info.set_item("dealer_total", result.dealer_total)?;
                info.set_item("dealer_blackjack", result.dealer_blackjack)?;
                Ok((None, reward, true, info))
            }
        }
    }
}

fn obs_to_dict<'py>(py: Python<'py>, o: &AgentObs) -> PyResult<Bound<'py, PyDict>> {
    let f = &o.features;
    let d = PyDict::new(py);
    d.set_item("decision_kind", f.decision_kind.name())?;
    d.set_item("hand_idx", f.hand_idx)?;
    d.set_item("cards", f.p_cards.clone())?;
    d.set_item("total", f.p_total)?;
    d.set_item("is_soft", f.p_soft)?;
    d.set_item("is_pair", f.p_pair)?;
    d.set_item("is_split_hand", f.is_split_hand)?;
    d.set_item("split_depth", f.split_depth)?;
    d.set_item("dealer_up", f.dealer_up)?;
    d.set_item("allowed_mask", o.plays.bits())?;
    let allowed: Vec<String> = ACTION_LETTERS
        .iter()
        .enumerate()
        .filter(|(i, _)| o.plays.bits() & (1 << i) != 0)
        .map(|(_, c)| c.to_string())
        .collect();
    d.set_item("allowed", allowed)?;
    d.set_item("running_count", f.rc)?;
    d.set_item("true_count", f.tc)?;
    d.set_item("cards_remaining", f.cards_remaining)?;
    d.set_item("remaining_by_rank", f.remaining_by_rank.to_vec())?;
    Ok(d)
}

/// The decisions table's feature columns, by name. [FR-RUN-017]
fn features_to_dict<'py>(py: Python<'py>, o: &AgentObs) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    for (name, value) in bj_io::schema::decision_features(&o.features) {
        match value {
            FeatureValue::Number(x) => d.set_item(name, x)?,
            FeatureValue::Text(x) => d.set_item(name, x)?,
            FeatureValue::List(x) => d.set_item(name, x)?,
        }
    }
    Ok(d)
}

/// What is known before a bet, under the names it has at a play. [FR-RUN-021]
fn offer_to_dict<'py>(py: Python<'py>, o: &BetOffer) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("bankroll_start", o.view.bankroll)?;
    d.set_item("rc", o.view.running_count)?;
    d.set_item("tc", o.view.true_count)?;
    d.set_item("cards_remaining", o.view.cards_remaining)?;
    d.set_item("remaining_by_rank", remaining_by_value_to_rank(&o.view.remaining_by_value).to_vec())?;
    d.set_item("rounds_left", o.rounds_left)?;
    d.set_item("highest", o.highest)?;
    d.set_item("may_sit_out", o.may_sit_out)?;
    Ok(d)
}

/// Accept an action as its letter ("H", "S", "D", "P", "R") or code (0–4).
fn parse_action(obj: &Bound<'_, PyAny>) -> PyResult<Action> {
    let idx = if let Ok(s) = obj.extract::<String>() {
        let up = s.trim().to_ascii_uppercase();
        ACTION_LETTERS
            .iter()
            .position(|c| up.len() == 1 && up.starts_with(*c))
            .ok_or_else(|| PyValueError::new_err(format!("unknown action {s:?}; use H, S, D, P or R")))?
    } else {
        let n: i64 = obj.extract()?;
        usize::try_from(n)
            .ok()
            .filter(|&i| i < ACTION_LETTERS.len())
            .ok_or_else(|| PyValueError::new_err(format!("action code {n} out of range 0..=4")))?
    };
    Ok(Action::ALL[idx])
}

fn parse_rules(json: &str) -> PyResult<Rules> {
    let overlay: serde_json::Value =
        serde_json::from_str(json).map_err(|e| PyValueError::new_err(format!("rules: {e}")))?;
    let mut base = serde_json::to_value(Rules::default()).expect("Rules serializes");
    let (Some(base_map), Some(overlay_map)) = (base.as_object_mut(), overlay.as_object()) else {
        return Err(PyValueError::new_err("rules must be a dict"));
    };
    for (k, v) in overlay_map {
        if k == "seats" {
            return Err(PyValueError::new_err("rules.seats is set by the length of seats"));
        }
        if !base_map.contains_key(k) {
            return Err(PyValueError::new_err(format!("unknown rules field {k:?}")));
        }
        base_map.insert(k.clone(), v.clone());
    }
    serde_json::from_value(base).map_err(|e| PyValueError::new_err(format!("rules: {e}")))
}

fn parse_seats(json: &str) -> PyResult<Vec<SeatConfig>> {
    let seats: Vec<serde_json::Map<String, serde_json::Value>> =
        serde_json::from_str(json).map_err(|e| PyValueError::new_err(format!("seats: {e}")))?;
    seats
        .into_iter()
        .map(|mut s| {
            let strategy = match s.remove("strategy") {
                Some(serde_json::Value::String(name)) => name,
                _ => return Err(PyValueError::new_err("each seat needs a \"strategy\" string")),
            };
            if s.get("params").is_some_and(|p| p.is_null()) {
                s.remove("params");
            }
            let mut params = HashMap::new();
            for (k, v) in s {
                let tv = toml::Value::try_from(&v)
                    .map_err(|e| PyValueError::new_err(format!("seat param {k:?}: {e}")))?;
                params.insert(k, tv);
            }
            let params =
                flatten_seat_params(params).map_err(|e| PyValueError::new_err(e.to_string()))?;
            Ok(SeatConfig { strategy, params })
        })
        .collect()
}

#[pymodule]
fn _bjsim(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(run_json, m)?)?;
    m.add_function(wrap_pyfunction!(table_problems, m)?)?;
    m.add_function(wrap_pyfunction!(column_roles, m)?)?;
    m.add_function(wrap_pyfunction!(chart_evs, m)?)?;
    m.add_class::<NativeEnv>()?;
    Ok(())
}
