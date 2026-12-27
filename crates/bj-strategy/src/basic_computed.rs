// [FR-STRAT-012]

use bj_core::action::Action;
use bj_core::event::GameEvent;
use bj_core::rules::Rules;
use bj_core::view::{DecisionView, InsuranceView};

use crate::chart::{ChartStrategy, CompiledChart};
use crate::computed::compute_basic_chart;
use crate::strategy::{Privileges, SeatRng, Strategy};

/// A strategy that computes the optimal basic strategy chart from the rules,
/// then delegates all decisions to the inner `ChartStrategy`.
#[derive(Debug, Clone)]
pub struct BasicComputedStrategy {
    inner: ChartStrategy,
}

impl BasicComputedStrategy {
    /// Compute the optimal basic strategy for the given rules.
    pub fn new(rules: &Rules) -> Self {
        let chart = compute_basic_chart(rules);
        let inner = ChartStrategy::new(chart, rules.double_after_split);
        Self { inner }
    }
}

impl Strategy for BasicComputedStrategy {
    fn id(&self) -> &str {
        "basic_computed"
    }

    fn decide(&mut self, view: &DecisionView, rng: &mut SeatRng) -> Action {
        self.inner.decide(view, rng)
    }

    fn insurance(&mut self, view: &InsuranceView, rng: &mut SeatRng) -> bool {
        self.inner.insurance(view, rng)
    }

    fn even_money(&mut self, view: &InsuranceView, rng: &mut SeatRng) -> bool {
        self.inner.even_money(view, rng)
    }

    fn privileges(&self) -> Privileges {
        self.inner.privileges()
    }

    // [FR-VIZ-008]
    fn chart(&self) -> Option<&CompiledChart> {
        Some(self.inner.chart())
    }

    fn on_event(&mut self, event: &GameEvent) {
        self.inner.on_event(event)
    }
}
