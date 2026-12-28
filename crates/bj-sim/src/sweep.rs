//! Sweep expansion: turn one experiment file into one resolved config per
//! sweep point. [FR-RUN-009]
//!
//! Expansion works on the TOML value, not on `ExperimentConfig`, so each
//! point carries complete TOML text of its own. That text goes into the
//! point's manifest, which keeps `bjsim replay` working for every point.

use crate::config::ExperimentConfig;
use crate::error::SimError;

/// Upper bound on sweep points, to catch a mistyped cartesian product early.
pub const MAX_SWEEP_POINTS: usize = 100_000;

/// Overrides applied to every point before expansion (CLI flags, Python kwargs).
#[derive(Debug, Clone, Default)]
pub struct RunOverrides {
    pub rounds: Option<u64>,
    pub seed: Option<u64>,
    pub threads: Option<usize>,
    pub out_dir: Option<String>,
    /// Rounds to write to `events.jsonl` (`FR-IO-016`).
    pub events_jsonl_rounds: Option<u64>,
}

/// One point of a sweep (or the single point of a run without one).
#[derive(Debug, Clone)]
pub struct SweepPoint {
    pub config_id: u32,
    /// The varied keys and their values at this point, in sweep key order.
    /// Empty for a run without a sweep.
    pub params: Vec<(String, toml::Value)>,
    /// Complete TOML for this point: overrides applied, `[sweep]` removed.
    pub config_toml: String,
    pub config: ExperimentConfig,
}

/// Result of expanding an experiment file.
#[derive(Debug, Clone)]
pub struct Expansion {
    /// True when the file had a `[sweep]` section.
    pub is_sweep: bool,
    /// Sweep keys in enumeration order (first varies slowest).
    pub keys: Vec<String>,
    pub points: Vec<SweepPoint>,
}

/// A parsed sweep key.
enum SweepKey {
    Rule(String),
    SeatParam { seat: usize, param: String },
    /// A field of `[betting]` or `[bankroll]`.
    Money { section: &'static str, field: String },
}

/// Expand an experiment file into its sweep points. [FR-RUN-009]
///
/// Keys are enumerated in lexicographic order with the last key varying
/// fastest; `config_id` is the point's position in that enumeration.
pub fn expand_sweep(text: &str, overrides: &RunOverrides) -> Result<Expansion, SimError> {
    let mut root: toml::Value = toml::from_str(text)?;
    apply_overrides(&mut root, overrides)?;

    let table = root
        .as_table_mut()
        .ok_or_else(|| SimError::Config("experiment file must be a TOML table".into()))?;
    let sweep = table.remove("sweep");

    let Some(sweep) = sweep else {
        let config_toml = toml_to_string(&root)?;
        let config = ExperimentConfig::from_toml(&config_toml)?;
        return Ok(Expansion {
            is_sweep: false,
            keys: Vec::new(),
            points: vec![SweepPoint { config_id: 0, params: Vec::new(), config_toml, config }],
        });
    };

    let sweep = match sweep {
        toml::Value::Table(t) => t,
        _ => return Err(SimError::Config("[sweep] must be a table".into())),
    };
    if sweep.is_empty() {
        return Err(SimError::Config("[sweep] has no keys".into()));
    }

    let num_seats = root
        .get("seats")
        .and_then(|s| s.as_array())
        .map(|a| a.len())
        .unwrap_or(0);
    let rule_fields = default_rule_fields()?;

    let mut entries: Vec<(String, SweepKey, Vec<toml::Value>)> = Vec::new();
    for (key, values) in sweep {
        let parsed = parse_key(&key, num_seats, &rule_fields)?;
        let values = match values {
            toml::Value::Array(a) if !a.is_empty() => a,
            _ => {
                return Err(SimError::Config(format!(
                    "sweep key {key:?} must be a non-empty array of values"
                )))
            }
        };
        entries.push((key, parsed, values));
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));

    let total = entries
        .iter()
        .try_fold(1usize, |acc, (_, _, v)| acc.checked_mul(v.len()))
        .filter(|&n| n <= MAX_SWEEP_POINTS)
        .ok_or_else(|| {
            SimError::Config(format!("sweep expands to more than {MAX_SWEEP_POINTS} points"))
        })?;

    let mut points = Vec::with_capacity(total);
    for config_id in 0..total {
        // Mixed-radix decode: last key varies fastest.
        let mut rem = config_id;
        let mut picks = vec![0usize; entries.len()];
        for (i, (_, _, values)) in entries.iter().enumerate().rev() {
            picks[i] = rem % values.len();
            rem /= values.len();
        }

        let mut point_root = root.clone();
        let mut params = Vec::with_capacity(entries.len());
        for ((key, parsed, values), &pick) in entries.iter().zip(&picks) {
            let value = values[pick].clone();
            set_key(&mut point_root, parsed, value.clone())?;
            params.push((key.clone(), value));
        }

        let config_toml = toml_to_string(&point_root)?;
        let mut config = ExperimentConfig::from_toml(&config_toml).map_err(|e| {
            SimError::Config(format!("sweep point {config_id} ({}): {e}", describe(&params)))
        })?;
        config.config_id = config_id as u32;
        points.push(SweepPoint { config_id: config_id as u32, params, config_toml, config });
    }

    Ok(Expansion {
        is_sweep: true,
        keys: entries.into_iter().map(|(k, _, _)| k).collect(),
        points,
    })
}

/// Render sweep params as `key=value, ...` for messages and labels.
pub fn describe(params: &[(String, toml::Value)]) -> String {
    params
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn apply_overrides(root: &mut toml::Value, o: &RunOverrides) -> Result<(), SimError> {
    let table = root
        .as_table_mut()
        .ok_or_else(|| SimError::Config("experiment file must be a TOML table".into()))?;

    let to_int = |name: &str, v: u64| {
        i64::try_from(v)
            .map(toml::Value::Integer)
            .map_err(|_| SimError::Config(format!("{name} override {v} exceeds i64::MAX")))
    };

    if let Some(exp) = table.get_mut("experiment").and_then(|e| e.as_table_mut()) {
        if let Some(r) = o.rounds {
            exp.insert("rounds".into(), to_int("rounds", r)?);
        }
        if let Some(s) = o.seed {
            exp.insert("seed".into(), to_int("seed", s)?);
        }
        if let Some(t) = o.threads {
            exp.insert("threads".into(), to_int("threads", t as u64)?);
        }
    }
    let mut output = toml::Table::new();
    if let Some(dir) = &o.out_dir {
        output.insert("dir".into(), toml::Value::String(dir.clone()));
    }
    if let Some(n) = o.events_jsonl_rounds {
        output.insert("events_jsonl_rounds".into(), to_int("events", n)?);
    }
    if !output.is_empty() {
        let section = table
            .entry("output")
            .or_insert_with(|| toml::Value::Table(toml::Table::new()));
        if let Some(out) = section.as_table_mut() {
            out.extend(output);
        }
    }
    Ok(())
}

fn default_rule_fields() -> Result<Vec<String>, SimError> {
    let v = toml::Value::try_from(bj_core::Rules::default())
        .map_err(|e| SimError::Config(format!("internal default serialization: {e}")))?;
    Ok(v.as_table().map(|t| t.keys().cloned().collect()).unwrap_or_default())
}

fn parse_key(key: &str, num_seats: usize, rule_fields: &[String]) -> Result<SweepKey, SimError> {
    let bad = |why: &str| {
        SimError::Config(format!(
            "sweep key {key:?}: {why} (expected rules.<field>, betting.<field>, bankroll.<field> or seats[<i>].params.<name>)"
        ))
    };

    if let Some(field) = key.strip_prefix("rules.") {
        if field == "seats" {
            return Err(bad("rules.seats is set by the number of [[seats]] entries"));
        }
        if !rule_fields.iter().any(|f| f == field) {
            return Err(bad("unknown rules field"));
        }
        return Ok(SweepKey::Rule(field.to_string()));
    }

    for (section, fields) in [
        ("betting", &["min_bet", "max_bet", "dollars_per_unit", "sit_out"][..]),
        ("bankroll", &["units", "session_rounds"][..]),
    ] {
        if let Some(field) = key.strip_prefix(section).and_then(|k| k.strip_prefix('.')) {
            if !fields.contains(&field) {
                return Err(bad(&format!("unknown {section} field")));
            }
            return Ok(SweepKey::Money { section, field: field.to_string() });
        }
    }

    if let Some(rest) = key.strip_prefix("seats[") {
        let (idx, rest) = rest.split_once(']').ok_or_else(|| bad("missing ']'"))?;
        let seat: usize = idx.parse().map_err(|_| bad("seat index is not a number"))?;
        if seat >= num_seats {
            return Err(bad(&format!("seat index {seat} out of range ({num_seats} seats)")));
        }
        let param = rest.strip_prefix(".params.").ok_or_else(|| bad("only params can be swept"))?;
        if param.is_empty() {
            return Err(bad("empty param name"));
        }
        // Beside `strategy`, where flat params go, these mean something else.
        if matches!(param, "strategy" | "params") {
            return Err(bad(&format!("{param} is not a param")));
        }
        return Ok(SweepKey::SeatParam { seat, param: param.to_string() });
    }

    Err(bad("unsupported key"))
}

fn set_key(root: &mut toml::Value, key: &SweepKey, value: toml::Value) -> Result<(), SimError> {
    let table = root.as_table_mut().expect("root checked to be a table");
    match key {
        SweepKey::Rule(field) => set_field(table, "rules", field, value)?,
        SweepKey::Money { section, field } => set_field(table, section, field, value)?,
        SweepKey::SeatParam { seat, param } => {
            let seat_tbl = table
                .get_mut("seats")
                .and_then(|s| s.as_array_mut())
                .and_then(|a| a.get_mut(*seat))
                .and_then(|s| s.as_table_mut())
                .ok_or_else(|| SimError::Config(format!("seats[{seat}] is not a table")))?;
            // Write where the seat keeps its params: an inline `params` table
            // if it has one, otherwise flat beside `strategy`.
            match seat_tbl.get_mut("params").and_then(|p| p.as_table_mut()) {
                Some(params) => {
                    params.insert(param.clone(), value);
                }
                None => {
                    seat_tbl.insert(param.clone(), value);
                }
            }
        }
    }
    Ok(())
}

fn set_field(root: &mut toml::Table, section: &str, field: &str, value: toml::Value) -> Result<(), SimError> {
    root.entry(section)
        .or_insert_with(|| toml::Value::Table(toml::Table::new()))
        .as_table_mut()
        .ok_or_else(|| SimError::Config(format!("[{section}] must be a table")))?
        .insert(field.to_string(), value);
    Ok(())
}

fn toml_to_string(v: &toml::Value) -> Result<String, SimError> {
    toml::to_string(v).map_err(|e| SimError::Config(format!("serializing point config: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = r#"
[experiment]
name = "sweep_test"
rounds = 1000
seed = 7

[rules]
decks = 6

[[seats]]
strategy = "book_card"

[[seats]]
strategy = "noisy"
params = { base = "book_card", error_rate = 0.0 }
"#;

    fn with_sweep(sweep: &str) -> String {
        format!("{BASE}\n[sweep]\n{sweep}")
    }

    #[test]
    fn no_sweep_is_single_point_zero() {
        let e = expand_sweep(BASE, &RunOverrides::default()).unwrap();
        assert!(!e.is_sweep);
        assert_eq!(e.points.len(), 1);
        assert_eq!(e.points[0].config_id, 0);
        assert!(e.points[0].params.is_empty());
    }

    #[test]
    fn cartesian_product_last_key_fastest() {
        let text = with_sweep(
            r#""rules.decks" = [1, 2]
"rules.dealer_hits_soft_17" = [false, true, false]"#,
        );
        let e = expand_sweep(&text, &RunOverrides::default()).unwrap();
        assert!(e.is_sweep);
        assert_eq!(e.points.len(), 6);
        // Lexicographic: dealer_hits_soft_17 < decks, so decks varies fastest.
        assert_eq!(e.keys, vec!["rules.dealer_hits_soft_17", "rules.decks"]);
        let decks: Vec<u8> = e.points.iter().map(|p| p.config.rules.decks).collect();
        assert_eq!(decks, vec![1, 2, 1, 2, 1, 2]);
        let h17: Vec<bool> = e.points.iter().map(|p| p.config.rules.dealer_hits_soft_17).collect();
        assert_eq!(h17, vec![false, false, true, true, false, false]);
        for (i, p) in e.points.iter().enumerate() {
            assert_eq!(p.config_id, i as u32);
            assert_eq!(p.config.config_id, i as u32);
        }
    }

    #[test]
    fn seat_param_inline_table() {
        let text = with_sweep(r#""seats[1].params.error_rate" = [0.01, 0.2]"#);
        let e = expand_sweep(&text, &RunOverrides::default()).unwrap();
        let rates: Vec<f64> = e
            .points
            .iter()
            .map(|p| p.config.seats[1].params["error_rate"].as_float().unwrap())
            .collect();
        assert_eq!(rates, vec![0.01, 0.2]);
    }

    #[test]
    fn seat_param_flat_form() {
        let text = r#"
[experiment]
name = "t"
rounds = 10
seed = 1

[[seats]]
strategy = "noisy"
base = "book_card"
error_rate = 0.0

[sweep]
"seats[0].params.error_rate" = [0.5]
"#;
        let e = expand_sweep(text, &RunOverrides::default()).unwrap();
        assert_eq!(e.points[0].config.seats[0].params["error_rate"].as_float(), Some(0.5));
    }

    #[test]
    fn point_toml_has_no_sweep_and_reparses() {
        let text = with_sweep(r#""rules.decks" = [2]"#);
        let e = expand_sweep(&text, &RunOverrides::default()).unwrap();
        let p = &e.points[0];
        assert!(!p.config_toml.contains("[sweep]"));
        let again = ExperimentConfig::from_toml(&p.config_toml).unwrap();
        assert_eq!(again.rules.decks, 2);
    }

    #[test]
    fn overrides_land_in_point_toml() {
        let o = RunOverrides {
            rounds: Some(55),
            seed: Some(99),
            threads: Some(3),
            out_dir: Some("x/y".into()),
            ..Default::default()
        };
        let e = expand_sweep(BASE, &o).unwrap();
        let c = ExperimentConfig::from_toml(&e.points[0].config_toml).unwrap();
        assert_eq!((c.rounds, c.seed, c.threads), (55, 99, 3));
        assert_eq!(c.output.dir.as_deref(), Some("x/y"));
    }

    #[test]
    fn rejects_bad_keys() {
        for key in [
            r#""rules.nope" = [1]"#,
            r#""rules.seats" = [2]"#,
            r#""seats[5].params.error_rate" = [0.1]"#,
            r#""seats[0].strategy" = ["random"]"#,
            r#""experiment.rounds" = [1]"#,
            r#""rules.decks" = []"#,
            r#""rules.decks" = 6"#,
        ] {
            let text = with_sweep(key);
            assert!(expand_sweep(&text, &RunOverrides::default()).is_err(), "accepted {key}");
        }
    }

    #[test]
    fn bets_and_bankrolls_can_be_swept() {
        let text = with_sweep(
            r#""bankroll.units" = [100, 200]
"betting.max_bet" = [4, 8]
"seats[0].params.bettor" = ["flat", { type = "spread", units = 2 }]"#,
        );
        let e = expand_sweep(&text, &RunOverrides { rounds: Some(1_000), ..Default::default() }).unwrap();
        assert_eq!(e.points.len(), 8);
        let last = &e.points[7];
        assert_eq!(last.config.betting.bankroll.unwrap().units, 200);
        assert_eq!(last.config.betting.limits.max, 8);
        assert_eq!(last.config.seats[0].params["bettor"]["units"].as_integer(), Some(2));
        assert_eq!(ExperimentConfig::from_toml(&last.config_toml).unwrap().betting, last.config.betting);

        for key in [r#""bankroll.unit" = [1]"#, r#""betting.bankroll" = [1]"#, r#""bankroll" = [1]"#] {
            assert!(expand_sweep(&with_sweep(key), &RunOverrides::default()).is_err(), "accepted {key}");
        }
    }

    #[test]
    fn invalid_point_names_the_point() {
        let text = with_sweep(r#""rules.decks" = [6, 99]"#);
        let err = expand_sweep(&text, &RunOverrides::default()).unwrap_err().to_string();
        assert!(err.contains("sweep point 1"), "{err}");
        assert!(err.contains("rules.decks=99"), "{err}");
    }
}
