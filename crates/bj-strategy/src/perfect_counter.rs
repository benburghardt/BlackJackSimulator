// [FR-STRAT-026]

use bj_core::action::Action;
use bj_core::rules::Rules;
use bj_core::view::{DecisionView, InsuranceView};

use crate::counter_ev::{even_money_pays, insurance_pays, ActionValues, CounterEv};
use crate::insurance::InsuranceSetting;
use crate::strategy::{SeatRng, Strategy};

/// Plays each decision for the highest EV given exactly which cards are unseen.
/// It asks for no privileges: the hole card is just another unseen card.
#[derive(Clone)]
pub struct PerfectCounterStrategy {
    ev: CounterEv,
    blackjack_payout: f64,
}

impl PerfectCounterStrategy {
    pub fn new(rules: &Rules) -> Self {
        Self::with_insurance(rules, None)
    }

    /// For a seat with an insurance setting. The setting is applied by
    /// `WithInsurance`; here it only counts toward the value of declining early
    /// surrender. [FR-STRAT-017]
    pub fn with_insurance(rules: &Rules, setting: Option<InsuranceSetting>) -> Self {
        Self {
            ev: CounterEv::with_insurance(rules, setting),
            blackjack_payout: rules.blackjack_payout,
        }
    }

    /// EV of each legal action, as `decide` compares them.
    pub fn action_values(&mut self, view: &DecisionView) -> ActionValues {
        self.ev.action_values(view)
    }
}

impl Strategy for PerfectCounterStrategy {
    fn id(&self) -> &str {
        "perfect_counter"
    }

    fn decide(&mut self, view: &DecisionView, _rng: &mut SeatRng) -> Action {
        self.action_values(view).best().map_or(Action::Stand, |(action, _)| action)
    }

    fn insurance(&mut self, view: &InsuranceView, _rng: &mut SeatRng) -> bool {
        insurance_pays(&view.remaining_by_value)
    }

    fn even_money(&mut self, view: &InsuranceView, _rng: &mut SeatRng) -> bool {
        even_money_pays(&view.remaining_by_value, self.blackjack_payout)
    }
}
