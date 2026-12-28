//! A bettor whose view of the next round was learned outside the simulator. The file
//! is explained in SPEC §6.8. [FR-BET-012] [FR-BET-013]

use std::sync::Arc;

use bj_core::card::NUM_VALUES;
use bj_core::rules::Rules;
use serde::de::IgnoredAny;
use serde::Deserialize;

use crate::bettor::{BetView, Bettor};
use crate::trained::{check_name_and_rules, check_rules, checked_weights, dot, fail, fresh_shoe, terms, ModelError, Terms};

pub const FORMAT: &str = "bjsim-bettor";

/// The file as it is written, before it is checked.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BetModelFile {
    #[serde(rename = "format")]
    _format: IgnoredAny,
    #[serde(rename = "format_version")]
    _format_version: IgnoredAny,
    #[serde(rename = "feature_version")]
    _feature_version: IgnoredAny,
    #[serde(rename = "training")]
    _training: IgnoredAny,
    name: String,
    rules: Rules,
    min_unseen: u32,
    edge: Vec<f64>,
    variance: Vec<f64>,
}

/// A checked model.
#[derive(Debug)]
pub struct BetModel {
    pub name: String,
    pub rules: Rules,
    min_unseen: u32,
    edge: Terms,
    variance: Terms,
}

/// What to expect of a round, per unit of the initial bet.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Prediction {
    pub edge: f64,
    pub variance: f64,
}

impl BetModel {
    /// Check a file whose header was found to be good. [FR-STRAT-028]
    pub fn new(model: BetModelFile) -> Result<Self, ModelError> {
        check_name_and_rules(&model.name, &model.rules, model.min_unseen)?;
        let variance = checked_weights(&model.variance, "variance")?;
        // It would bet the minimum from the first round on, whatever the edge.
        let fresh = dot(&variance, &terms(&fresh_shoe(&model.rules)).0);
        if fresh <= 0.0 {
            return fail(format!("variance: {fresh:.6} for a full shoe, but it must be above 0"));
        }
        Ok(BetModel {
            edge: checked_weights(&model.edge, "edge")?,
            variance,
            name: model.name,
            rules: model.rules,
            min_unseen: model.min_unseen,
        })
    }

    /// Refuse a table the model was not trained for. [FR-BET-013]
    pub fn check_rules(&self, rules: &Rules) -> Result<(), ModelError> {
        check_rules(&self.rules, rules)
    }

    /// `None` with fewer unseen cards than in training.
    pub fn predict(&self, unseen: &[u16; NUM_VALUES]) -> Option<Prediction> {
        let (terms, count) = terms(unseen);
        (count >= self.min_unseen)
            .then(|| Prediction { edge: dot(&self.edge, &terms), variance: dot(&self.variance, &terms) })
    }
}

/// Bets a fraction of the Kelly bet for the predicted edge and the money it has.
/// [FR-BET-013]
#[derive(Debug, Clone)]
pub struct TrainedBettor {
    model: Arc<BetModel>,
    fraction: f64,
}

impl TrainedBettor {
    pub fn new(model: Arc<BetModel>, fraction: f64) -> Self {
        Self { model, fraction }
    }
}

impl Bettor for TrainedBettor {
    fn bet(&mut self, view: &BetView) -> u32 {
        match self.model.predict(&view.remaining_by_value) {
            Some(p) if p.edge > 0.0 && p.variance > 0.0 => {
                // Whole units, rounded down as `KellyBettor` does.
                ((self.fraction * view.bankroll * p.edge / p.variance + 1e-9).floor() as u32).max(1)
            }
            _ => 0, // the driver sits the round out, or raises it to the minimum
        }
    }

    fn may_sit_out(&self) -> bool {
        true
    }
}
