// [FR-STRAT-009]

use crate::chart::CompiledChart;
use std::fmt::Write;

/// Format a compiled chart as a terminal grid.
pub fn format_chart(chart: &CompiledChart) -> String {
    let mut out = String::new();
    let header = "       2    3    4    5    6    7    8    9    T    A";

    // Title
    if !chart.name.is_empty() {
        writeln!(out, "{} ({})", chart.name, chart.id).unwrap();
    } else if !chart.id.is_empty() {
        writeln!(out, "{}", chart.id).unwrap();
    }
    writeln!(out).unwrap();

    // Hard hands
    writeln!(out, "Hard").unwrap();
    writeln!(out, "{header}").unwrap();
    for total in 4u8..=21 {
        let idx = (total - 4) as usize;
        write!(out, "{total:>4}  ").unwrap();
        for cell in &chart.hard[idx] {
            write!(out, " {cell:<4}").unwrap();
        }
        writeln!(out).unwrap();
    }
    writeln!(out).unwrap();

    // Soft hands
    writeln!(out, "Soft").unwrap();
    writeln!(out, "{header}").unwrap();
    for total in 12u8..=21 {
        let idx = (total - 12) as usize;
        let label = if total == 12 {
            "A,A*".to_string()
        } else {
            format!("A,{}", total - 11)
        };
        write!(out, "{label:>4}  ").unwrap();
        for cell in &chart.soft[idx] {
            write!(out, " {cell:<4}").unwrap();
        }
        writeln!(out).unwrap();
    }
    writeln!(out).unwrap();

    // Pairs
    writeln!(out, "Pairs").unwrap();
    writeln!(out, "{header}").unwrap();
    // Display order: 2-2 through T-T, then A-A
    for &value in &[2u8, 3, 4, 5, 6, 7, 8, 9, 10, 1] {
        let idx = (value - 1) as usize;
        let label = match value {
            1 => "A,A".to_string(),
            10 => "T,T".to_string(),
            v => format!("{v},{v}"),
        };
        write!(out, "{label:>4}  ").unwrap();
        for cell in &chart.pairs[idx] {
            write!(out, " {cell:<4}").unwrap();
        }
        writeln!(out).unwrap();
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loader::book_card;

    #[test]
    fn format_book_card_contains_sections() {
        let chart = book_card();
        let output = format_chart(&chart);
        assert!(output.contains("Hard"));
        assert!(output.contains("Soft"));
        assert!(output.contains("Pairs"));
        assert!(output.contains("Book Card"));
    }

    #[test]
    fn format_book_card_contains_expected_cells() {
        let chart = book_card();
        let output = format_chart(&chart);
        // Hard 11 should be all Dh
        assert!(output.contains("  11"));
        // A-A should be all P
        assert!(output.contains("A,A"));
    }

    /// [FR-STRAT-009]
    #[test]
    fn cells_stand_under_their_up_card() {
        let output = format_chart(&book_card());
        let header = output.lines().find(|l| l.trim_start().starts_with("2 ")).unwrap();
        let columns: Vec<usize> = header.char_indices().filter(|(_, c)| *c != ' ').map(|(i, _)| i).collect();
        assert_eq!(columns.len(), 10);
        let mut rows = 0;
        for line in output.lines().filter(|l| l.contains(' ') && !l.contains('(') && *l != header) {
            let starts: Vec<usize> = line
                .match_indices(' ')
                .map(|(i, _)| i + 1)
                .filter(|&i| i >= columns[0] && line[i..].starts_with(|c| c != ' '))
                .collect();
            assert_eq!(starts, columns, "{line}");
            rows += 1;
        }
        assert_eq!(rows, 18 + 10 + 10);
    }
}
