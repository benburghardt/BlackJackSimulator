//! The charts every seat's plays are compared with. [FR-IO-007] [FR-IO-017]

use std::sync::Arc;

use bj_core::{Action, DecisionView, Rules};
use bj_strategy::chart::allowed_on_two_cards;
use bj_strategy::{book_card, CompiledChart};

use crate::resolve::computed_chart;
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
}

impl FirstPlays {
    /// The last is the chart the seat's own base strategy plays from, if any.
    pub const CHARTS: [&'static str; 3] = ["Book Card", "Basic Computed", "Base Chart"];

    pub fn new(rules: &Rules, refs: &ReferenceCharts, base: Option<&CompiledChart>) -> Self {
        let base = base.map(|chart| Arc::new(chart.clone()));
        Self { rules: rules.clone(), charts: [Some(refs.book.clone()), Some(refs.basic.clone()), base] }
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
