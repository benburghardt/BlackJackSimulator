//! The charts every seat's plays are compared with. [FR-IO-007] [FR-IO-017]

use std::sync::Arc;

use bj_core::{Action, DecisionView, Rules};
use bj_strategy::{book_card, CompiledChart};

use crate::resolve::computed_chart;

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
