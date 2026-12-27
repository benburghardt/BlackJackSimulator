//! The charts every seat's plays are compared with. [FR-IO-007] [FR-IO-017]

use std::sync::Arc;

use bj_core::{Action, DecisionView, Rules};
use bj_strategy::chart::allowed_on_two_cards;
use bj_strategy::{book_card, CompiledChart, Strategy};

use crate::config::SeatConfig;
use crate::error::SimError;
use crate::resolve::{computed_chart, unranked_reason};
use crate::rows::action_to_u8;

/// `book_card`, and `basic_computed` for the rules in play. Cheap to clone.
#[derive(Debug, Clone)]
pub struct ReferenceCharts {
    book: Arc<CompiledChart>,
    basic: Arc<CompiledChart>,
    das: bool,
}

impl ReferenceCharts {
    /// Computes the basic strategy chart the first time a rule set is seen.
    pub fn for_rules(rules: &Rules) -> Self {
        Self {
            book: Arc::new(book_card()),
            basic: Arc::new(computed_chart(rules)),
            das: rules.double_after_split,
        }
    }

    /// What `book_card` would do. [FR-IO-007]
    pub fn book_action(&self, view: &DecisionView) -> Action {
        self.book.action(view, self.das)
    }

    /// What `basic_computed` would do. [FR-IO-017]
    pub fn basic_action(&self, view: &DecisionView) -> Action {
        self.basic.action(view, self.das)
    }
}

/// What the rules allow, and what charts play, first on two cards. The results of
/// an explore seat are compared with these. [FR-IO-012]
#[derive(Debug, Clone)]
pub struct FirstPlays {
    rules: Rules,
    charts: [Option<Arc<CompiledChart>>; Self::CHARTS.len()],
    unranked: Option<String>,
}

impl FirstPlays {
    /// The last is the chart the seat's own base strategy plays from, if any.
    pub const CHARTS: [&'static str; 3] = ["Book Card", "Basic Computed", "Base Chart"];

    pub fn new(
        seat: &SeatConfig,
        strategy: &dyn Strategy,
        rules: &Rules,
        refs: &ReferenceCharts,
    ) -> Result<Self, SimError> {
        let base = strategy.chart().map(|chart| Arc::new(chart.clone()));
        let unranked = match seat.strategy.as_str() {
            "explore" => unranked_reason(seat, strategy, &refs.basic)?,
            _ => None,
        };
        let charts = [Some(refs.book.clone()), Some(refs.basic.clone()), base];
        Ok(Self { rules: rules.clone(), charts, unranked })
    }

    /// Why the results do not show which first play is best, if they do not.
    pub fn unranked(&self) -> Option<&str> {
        self.unranked.as_deref()
    }

    /// Bitmask by action code. `up` is a column of the workbook's grids.
    pub fn legal(&self, cards: [u8; 2], up: usize) -> u8 {
        allowed_on_two_cards(&cards, up, &self.rules).bits()
    }

    /// The action code each of `CHARTS` plays.
    pub fn plays(&self, cards: [u8; 2], up: usize) -> [Option<usize>; Self::CHARTS.len()] {
        self.charts.each_ref().map(|chart| {
            chart.as_ref().map(|c| action_to_u8(c.first_play(cards, up, &self.rules)) as usize)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolve::resolve_strategy;

    // [FR-IO-012]
    #[test]
    fn only_a_first_play_before_good_ones_is_ranked() {
        let rules = Rules::default();
        let refs = ReferenceCharts::for_rules(&rules);
        let first_plays = |options: &[(&str, &str)]| {
            let params = options.iter().map(|&(k, v)| (k.to_string(), v.into())).collect();
            let seat = SeatConfig { strategy: "explore".into(), params };
            let strategy = resolve_strategy(&seat, &rules).unwrap();
            FirstPlays::new(&seat, strategy.as_ref(), &rules, &refs).unwrap()
        };
        for base in ["book_card", "basic_computed", "illustrious_18", "perfect_counter"] {
            assert_eq!(first_plays(&[("base", base)]).unranked(), None, "{base}");
            assert!(first_plays(&[("base", base), ("scope", "all")]).unranked().unwrap().contains("scope"));
        }
        for base in ["random", "dealer_mimic", "oracle_hole", "oracle_shoe"] {
            assert!(first_plays(&[("base", base)]).unranked().unwrap().contains(base));
        }
        // A chart file counts if it hits and stands as basic strategy does.
        let dir = std::env::temp_dir();
        let mut chart = refs.basic.as_ref().clone();
        chart.hard[6] = [bj_strategy::CellCode::H; 10]; // hard 10, never doubled
        for (name, is_ranked) in [("good", true), ("poor", false)] {
            let path = dir.join(format!("bjsim-{name}-{}.toml", std::process::id()));
            bj_strategy::loader::write_chart_file(&path, &chart).unwrap();
            let plays = first_plays(&[("base", path.to_str().unwrap())]);
            assert_eq!(plays.unranked().is_none(), is_ranked, "{name}");
            assert!(plays.plays([10, 10], 4)[2].is_some());
            std::fs::remove_file(path).unwrap();
            chart.hard[12] = [bj_strategy::CellCode::S; 10]; // hard 16
        }
        // [10, 6] against a ten: surrender is not offered here.
        assert_eq!(first_plays(&[("base", "perfect_counter")]).plays([10, 6], 8), [Some(0), Some(0), None]);
        assert_eq!(first_plays(&[("base", "book_card")]).legal([10, 6], 8), 0b111);
    }
}
