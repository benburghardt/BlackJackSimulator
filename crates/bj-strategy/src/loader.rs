// [FR-STRAT-002] [FR-STRAT-004]

use std::collections::HashMap;
use std::str::FromStr;

use serde::Deserialize;
use thiserror::Error;

use crate::cell::CellCode;
use crate::chart::CompiledChart;

#[derive(Debug, Error)]
pub enum ChartLoadError {
    #[error("TOML parse error: {0}")]
    Toml(#[from] toml::de::Error),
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
    hard: Option<HashMap<String, Vec<String>>>,
    soft: Option<HashMap<String, Vec<String>>>,
    pairs: Option<HashMap<String, Vec<String>>>,
}

#[derive(Debug, Deserialize)]
struct Meta {
    id: Option<String>,
    name: Option<String>,
    #[allow(dead_code)]
    applies_to: Option<HashMap<String, toml::Value>>,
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
    let raw: RawChart = toml::from_str(toml_text)?;
    let mut chart = CompiledChart::default();

    if let Some(meta) = &raw.meta {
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
        }
    }

    Ok(chart)
}

/// The embedded book_card.toml chart text.
const BOOK_CARD_TOML: &str = include_str!("../../../strategies/book_card.toml");

/// Load the book card chart (embedded at compile time).
pub fn book_card() -> CompiledChart {
    load_chart(BOOK_CARD_TOML).expect("embedded book_card.toml is invalid")
}

/// Load a chart from a file path.
pub fn load_chart_file(path: &std::path::Path) -> Result<CompiledChart, ChartLoadError> {
    let text = std::fs::read_to_string(path)
        .map_err(ChartLoadError::Io)?;
    load_chart(&text)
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
