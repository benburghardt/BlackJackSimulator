// [FR-STRAT-017]

use bj_core::action::Action;
use bj_core::event::GameEvent;
use bj_core::view::{DecisionView, InsuranceView};
use rand::Rng;

use crate::chart::CompiledChart;
use crate::strategy::{OracleContext, Privileges, RoundMoney, SeatRng, Strategy};
use crate::trained::TrainedModel;

/// A seat's own answer to insurance, whatever its strategy would say.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum InsuranceSetting {
    Never,
    Always,
    /// Taken with this probability, drawn from the seat's random stream.
    Probability(f64),
}

/// A strategy whose insurance answer is replaced by the seat's setting.
/// Everything else, even money included, is still the strategy's.
#[derive(Clone)]
pub struct WithInsurance {
    inner: Box<dyn Strategy>,
    setting: InsuranceSetting,
}

impl WithInsurance {
    pub fn new(inner: Box<dyn Strategy>, setting: InsuranceSetting) -> Self {
        Self { inner, setting }
    }
}

impl Strategy for WithInsurance {
    /// The wrapped strategy's: the setting does not make it another strategy.
    fn id(&self) -> &str {
        self.inner.id()
    }

    fn decide(&mut self, view: &DecisionView, rng: &mut SeatRng) -> Action {
        self.inner.decide(view, rng)
    }

    fn insurance(&mut self, _view: &InsuranceView, rng: &mut SeatRng) -> bool {
        match self.setting {
            InsuranceSetting::Never => false,
            InsuranceSetting::Always => true,
            InsuranceSetting::Probability(p) => rng.gen_bool(p),
        }
    }

    fn even_money(&mut self, view: &InsuranceView, rng: &mut SeatRng) -> bool {
        self.inner.even_money(view, rng)
    }

    // [FR-IO-020]
    fn action_probability(&mut self, view: &DecisionView, action: Action) -> f64 {
        self.inner.action_probability(view, action)
    }

    fn insurance_probability(&mut self, _view: &InsuranceView) -> f64 {
        match self.setting {
            InsuranceSetting::Never => 0.0,
            InsuranceSetting::Always => 1.0,
            InsuranceSetting::Probability(p) => p,
        }
    }

    fn even_money_probability(&mut self, view: &InsuranceView) -> f64 {
        self.inner.even_money_probability(view)
    }

    fn privileges(&self) -> Privileges {
        self.inner.privileges()
    }

    // Only a probability is drawn at random. [FR-STRAT-025]
    fn is_predictable(&self) -> bool {
        !matches!(self.setting, InsuranceSetting::Probability(_)) && self.inner.is_predictable()
    }

    // [FR-STRAT-025]
    fn needs_predictable_table(&self) -> bool {
        self.inner.needs_predictable_table()
    }

    // [FR-VIZ-008]
    fn chart(&self) -> Option<&CompiledChart> {
        self.inner.chart()
    }

    // [FR-BET-011]
    fn chooses_insurance(&self) -> bool {
        false
    }

    // [FR-BET-011]
    fn plan_round(&mut self, ctx: OracleContext, money: &RoundMoney) -> Option<u32> {
        self.inner.plan_round(ctx, money)
    }

    // [FR-STRAT-030]
    fn model(&self) -> Option<&TrainedModel> {
        self.inner.model()
    }

    fn on_event(&mut self, event: &GameEvent) {
        self.inner.on_event(event);
    }

    fn set_oracle_context(&mut self, ctx: OracleContext) {
        self.inner.set_oracle_context(ctx);
    }
}
