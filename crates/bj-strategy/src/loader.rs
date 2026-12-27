// [FR-STRAT-002] [FR-STRAT-004]

use std::collections::HashMap;
use std::str::FromStr;

use bj_core::Rules;
use serde::Deserialize;
use thiserror::Error;

use crate::cell::CellCode;
use crate::chart::CompiledChart;

#[derive(Debug, Error)]
pub enum ChartLoadError {
    #[error("TOML parse error: {0}")]
    Toml(#[from] toml::de::Error),
    #[error("cannot read chart file {}: {source}", path.display())]
    Read { path: std::path::PathBuf, source: std::io::Error },
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid cell code in {section} row {row}: {source}")]
    CellCode {
        section: String,
        row: String,
        source: crate::cell::ParseCellCodeError,
    },
    #[error("{section} row {row}: expected 10 columns (2–T,A), got {got}")]
    WrongColumnCount {
        section: String,
        row: String,
        got: usize,
    },
    #[error("invalid row key in {section}: {key}")]
    InvalidRowKey { section: String, key: String },
}

/// Raw TOML structure for a chart file.
#[derive(Debug, Deserialize)]
struct RawChart {
    meta: Option<Meta>,
    /// Also accepted here, outside `[meta]`.
    #[serde(default)]
    applies_to: toml::Table,
    hard: Option<HashMap<String, Vec<String>>>,
    soft: Option<HashMap<String, Vec<String>>>,
    pairs: Option<HashMap<String, Vec<String>>>,
}

#[derive(Debug, Deserialize)]
struct Meta {
    id: Option<String>,
    name: Option<String>,
    #[serde(default)]
    applies_to: toml::Table,
}

/// A chart file: its chart, and what a user should be told about using it.
#[derive(Debug, Clone)]
pub struct ChartFile {
    pub chart: CompiledChart,
    /// The rules the file says it is for, by `Rules` field name. [FR-STRAT-022]
    pub applies_to: toml::Table,
    /// Rows the file leaves out, such as `hard 17`. [FR-STRAT-023]
    pub defaulted_rows: Vec<String>,
}

impl ChartFile {
    /// When `rules` are known, one message per rule the chart is not for and per
    /// play they never allow it; and one naming the rows filled in by default.
    /// [FR-STRAT-022] [FR-STRAT-023]
    pub fn warnings(&self, rules: Option<&Rules>) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(rules) = rules {
            let active = toml::Table::try_from(rules).expect("Rules serializes");
            for (rule, wanted) in &self.applies_to {
                match active.get(rule) {
                    None => out.push(format!("applies_to names {rule}, which is not a rule")),
                    Some(value) if !same_value(wanted, value) => out.push(format!(
                        "made for {rule} = {wanted}, but the rules have {rule} = {value}"
                    )),
                    Some(_) => {}
                }
            }
        }
        if !self.defaulted_rows.is_empty() {
            out.push(format!(
                "rows filled in by default: {} (stand on hard 17+ and soft 19+, hit otherwise; \
                 a pair is played by its total)",
                self.defaulted_rows.join(", ")
            ));
        }
        if let Some(rules) = rules {
            out.extend(self.chart.unplayable_cells(rules));
        }
        out
    }
}

/// Equal as rule values: `1` in a chart file matches a payout of `1.0`.
fn same_value(a: &toml::Value, b: &toml::Value) -> bool {
    let number = |v: &toml::Value| v.as_float().or(v.as_integer().map(|i| i as f64));
    match (number(a), number(b)) {
        (Some(a), Some(b)) => a == b,
        _ => a == b,
    }
}

/// Parse a row of 10 cell code strings.
fn parse_row(
    codes: &[String],
    section: &str,
    row_key: &str,
) -> Result<[CellCode; 10], ChartLoadError> {
    if codes.len() != 10 {
        return Err(ChartLoadError::WrongColumnCount {
            section: section.to_string(),
            row: row_key.to_string(),
            got: codes.len(),
        });
    }
    let mut result = [CellCode::H; 10];
    for (i, code_str) in codes.iter().enumerate() {
        result[i] = CellCode::from_str(code_str).map_err(|e| ChartLoadError::CellCode {
            section: section.to_string(),
            row: row_key.to_string(),
            source: e,
        })?;
    }
    Ok(result)
}

/// Load a chart from TOML text.
pub fn load_chart(toml_text: &str) -> Result<CompiledChart, ChartLoadError> {
    parse_chart_file(toml_text).map(|file| file.chart)
}

/// Load a chart and what its file says about itself.
fn parse_chart_file(toml_text: &str) -> Result<ChartFile, ChartLoadError> {
    let raw: RawChart = toml::from_str(toml_text)?;
    let mut chart = CompiledChart::default();
    let mut applies_to = raw.applies_to;
    // `true` where the file gives the row, indexed as in the chart.
    let (mut hard, mut soft, mut pairs) = ([false; 18], [false; 10], [false; 10]);

    if let Some(meta) = &raw.meta {
        applies_to.extend(meta.applies_to.clone());
        if let Some(id) = &meta.id {
            chart.id = id.clone();
        }
        if let Some(name) = &meta.name {
            chart.name = name.clone();
        }
    }

    // Parse hard rows.
    if let Some(hard_map) = &raw.hard {
        for (key, codes) in hard_map {
            let total: u8 = key
                .parse()
                .map_err(|_| ChartLoadError::InvalidRowKey {
                    section: "hard".to_string(),
                    key: key.clone(),
                })?;
            if !(4..=21).contains(&total) {
                return Err(ChartLoadError::InvalidRowKey {
                    section: "hard".to_string(),
                    key: key.clone(),
                });
            }
            let idx = (total - 4) as usize;
            chart.hard[idx] = parse_row(codes, "hard", key)?;
            hard[idx] = true;
        }
    }

    // Parse soft rows.
    if let Some(soft_map) = &raw.soft {
        for (key, codes) in soft_map {
            let total: u8 = key
                .parse()
                .map_err(|_| ChartLoadError::InvalidRowKey {
                    section: "soft".to_string(),
                    key: key.clone(),
                })?;
            if !(12..=21).contains(&total) {
                return Err(ChartLoadError::InvalidRowKey {
                    section: "soft".to_string(),
                    key: key.clone(),
                });
            }
            let idx = (total - 12) as usize;
            chart.soft[idx] = parse_row(codes, "soft", key)?;
            soft[idx] = true;
        }
    }

    // Parse pairs rows.
    if let Some(pairs_map) = &raw.pairs {
        for (key, codes) in pairs_map {
            let value: u8 = if key == "A" {
                1
            } else {
                key.parse().map_err(|_| ChartLoadError::InvalidRowKey {
                    section: "pairs".to_string(),
                    key: key.clone(),
                })?
            };
            if !(1..=10).contains(&value) {
                return Err(ChartLoadError::InvalidRowKey {
                    section: "pairs".to_string(),
                    key: key.clone(),
                });
            }
            let idx = (value - 1) as usize;
            chart.pairs[idx] = parse_row(codes, "pairs", key)?;
            pairs[idx] = true;
        }
    }

    let missing = |section: &str, given: &[bool], first: usize| -> Vec<String> {
        let rows = given.iter().enumerate().filter(|(_, &given)| !given);
        rows.map(|(i, _)| match (section, i + first) {
            ("pairs", 1) => "pairs A".into(),
            (_, row) => format!("{section} {row}"),
        })
        .collect()
    };
    let defaulted_rows =
        [missing("hard", &hard, 4), missing("soft", &soft, 12), missing("pairs", &pairs, 1)].concat();
    Ok(ChartFile { chart, applies_to, defaulted_rows })
}

/// The embedded book_card.toml chart text.
const BOOK_CARD_TOML: &str = include_str!("../../../strategies/book_card.toml");

/// Load the book card chart (embedded at compile time).
pub fn book_card() -> CompiledChart {
    load_chart(BOOK_CARD_TOML).expect("embedded book_card.toml is invalid")
}

/// Load a chart from a file path.
pub fn load_chart_file(path: &std::path::Path) -> Result<CompiledChart, ChartLoadError> {
    read_chart_file(path).map(|file| file.chart)
}

/// Load a chart file together with what to tell its user. [FR-STRAT-022] [FR-STRAT-023]
pub fn read_chart_file(path: &std::path::Path) -> Result<ChartFile, ChartLoadError> {
    let text = std::fs::read_to_string(path)
        .map_err(|source| ChartLoadError::Read { path: path.to_path_buf(), source })?;
    parse_chart_file(&text)
}

/// Serialize a compiled chart to deterministic TOML text.
pub fn chart_to_toml(chart: &CompiledChart) -> String {
    use std::fmt::Write;
    let mut out = String::new();

    // Meta section
    writeln!(out, "[meta]").unwrap();
    writeln!(out, "id = {:?}", chart.id).unwrap();
    writeln!(out, "name = {:?}", chart.name).unwrap();
    writeln!(out).unwrap();

    // Hard section: rows 4–21
    writeln!(out, "[hard]").unwrap();
    for total in 4u8..=21 {
        let idx = (total - 4) as usize;
        let row: Vec<String> = chart.hard[idx].iter().map(|c| format!("{c}")).collect();
        writeln!(out, "\"{}\" = [{}]", total, row.iter().map(|s| format!("\"{s}\"")).collect::<Vec<_>>().join(", ")).unwrap();
    }
    writeln!(out).unwrap();

    // Soft section: rows 12–21
    writeln!(out, "[soft]").unwrap();
    for total in 12u8..=21 {
        let idx = (total - 12) as usize;
        let row: Vec<String> = chart.soft[idx].iter().map(|c| format!("{c}")).collect();
        writeln!(out, "\"{}\" = [{}]", total, row.iter().map(|s| format!("\"{s}\"")).collect::<Vec<_>>().join(", ")).unwrap();
    }
    writeln!(out).unwrap();

    // Pairs section: rows A, 2–10
    writeln!(out, "[pairs]").unwrap();
    // A first, then 2–10
    {
        let row: Vec<String> = chart.pairs[0].iter().map(|c| format!("{c}")).collect();
        writeln!(out, "\"A\" = [{}]", row.iter().map(|s| format!("\"{s}\"")).collect::<Vec<_>>().join(", ")).unwrap();
    }
    for value in 2u8..=10 {
        let idx = (value - 1) as usize;
        let row: Vec<String> = chart.pairs[idx].iter().map(|c| format!("{c}")).collect();
        writeln!(out, "\"{}\" = [{}]", value, row.iter().map(|s| format!("\"{s}\"")).collect::<Vec<_>>().join(", ")).unwrap();
    }

    out
}

/// Write a chart to a TOML file.
pub fn write_chart_file(path: &std::path::Path, chart: &CompiledChart) -> Result<(), ChartLoadError> {
    let toml = chart_to_toml(chart);
    std::fs::write(path, toml).map_err(ChartLoadError::Io)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_minimal_chart() {
        let toml = r#"
[meta]
id = "test"
name = "Test Chart"

[hard]
"17" = ["S","S","S","S","S","S","S","S","S","S"]

[soft]
"19" = ["S","S","S","S","S","S","S","S","S","S"]

[pairs]
"8" = ["P","P","P","P","P","P","P","P","P","P"]
"#;
        let chart = load_chart(toml).unwrap();
        assert_eq!(chart.id, "test");
        assert_eq!(chart.hard[13], [CellCode::S; 10]); // hard 17 = index 13
        assert_eq!(chart.soft[7], [CellCode::S; 10]); // soft 19 = index 7
        assert_eq!(chart.pairs[7], [CellCode::P; 10]); // pair 8 = index 7
    }

    #[test]
    fn wrong_column_count() {
        let toml = r#"
[hard]
"17" = ["S","S","S"]
"#;
        assert!(load_chart(toml).is_err());
    }

    #[test]
    fn invalid_cell_code() {
        let toml = r#"
[hard]
"17" = ["S","S","S","S","S","S","S","S","S","X"]
"#;
        assert!(load_chart(toml).is_err());
    }

    #[test]
    fn chart_to_toml_round_trip() {
        let original = book_card();
        let toml_text = chart_to_toml(&original);
        let reloaded = load_chart(&toml_text).unwrap();
        assert_eq!(original.id, reloaded.id);
        assert_eq!(original.name, reloaded.name);
        assert_eq!(original.hard, reloaded.hard);
        assert_eq!(original.soft, reloaded.soft);
        assert_eq!(original.pairs, reloaded.pairs);
    }

    // [FR-STRAT-022]
    #[test]
    fn chart_file_warns_of_each_rule_it_is_not_for() {
        let rules = Rules { dealer_hits_soft_17: true, blackjack_payout: 1.0, ..Rules::default() };
        let full = chart_to_toml(&book_card());
        let in_meta = full.replacen(
            "[meta]",
            "[meta]\napplies_to = { dealer_hits_soft_17 = false, blackjack_payout = 1, surrender = \"late\", decks = 6 }",
            1,
        );
        let at_top = "applies_to = { dealer_hits_soft_17 = false, surrender = \"late\" }\n".to_string() + &full;
        for text in [in_meta, at_top] {
            let file = parse_chart_file(&text).unwrap();
            assert_eq!(
                file.warnings(Some(&rules)),
                [
                    "made for dealer_hits_soft_17 = false, but the rules have dealer_hits_soft_17 = true",
                    "made for surrender = \"late\", but the rules have surrender = \"none\"",
                ]
            );
            assert!(file.warnings(None).is_empty());
        }
        let typo = "applies_to = { hits_soft_17 = false }\n".to_string() + &full;
        let warnings = parse_chart_file(&typo).unwrap().warnings(Some(&rules));
        assert!(warnings.len() == 1 && warnings[0].contains("hits_soft_17"), "{warnings:?}");
    }

    // [FR-STRAT-023]
    #[test]
    fn chart_file_reports_rows_filled_in_by_default() {
        let full = chart_to_toml(&book_card());
        assert!(parse_chart_file(&full).unwrap().warnings(None).is_empty());
        let dropped = ["\"4\" = [", "\"17\" = [", "\"A\" = [", "\"10\" = ["];
        let text: Vec<&str> =
            full.lines().filter(|l| !dropped.iter().any(|d| l.starts_with(d))).collect();
        let file = parse_chart_file(&text.join("\n")).unwrap();
        let rows = ["hard 4", "hard 10", "hard 17", "soft 17", "pairs A", "pairs 4", "pairs 10"];
        assert_eq!(file.defaulted_rows, rows);
        let warnings = file.warnings(None);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains(&rows.join(", ")), "{warnings:?}");
        assert_eq!(parse_chart_file("").unwrap().defaulted_rows.len(), 38);
    }

    #[test]
    fn defaults_for_missing_rows() {
        // Empty chart should use defaults
        let toml = r#"
[meta]
id = "empty"
"#;
        let chart = load_chart(toml).unwrap();
        // Hard 16 (index 12) should be H (default)
        assert_eq!(chart.hard[12][0], CellCode::H);
        // Hard 17 (index 13) should be S (default)
        assert_eq!(chart.hard[13][0], CellCode::S);
        // Soft 18 (index 6) should be H (default, below 19)
        assert_eq!(chart.soft[6][0], CellCode::H);
        // Soft 19 (index 7) should be S (default)
        assert_eq!(chart.soft[7][0], CellCode::S);
    }
}
