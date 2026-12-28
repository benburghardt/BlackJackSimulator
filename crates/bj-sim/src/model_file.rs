//! Reading trained models, of plays and of bets, from their files. [FR-STRAT-028]

use std::sync::Arc;

use bj_strategy::trained::{ModelError, ModelHeader};
use bj_strategy::trained_bettor;
use bj_strategy::{trained, BetModel, TrainedModel};
use serde::de::DeserializeOwned;

use crate::error::SimError;

/// Whether a strategy name is the path of a model file.
pub(crate) fn is_model_path(strategy: &str) -> bool {
    strategy.ends_with(".json")
}

/// Read and check a model file.
pub fn load_model(file: &str) -> Result<Arc<TrainedModel>, SimError> {
    load(file, trained::FORMAT, TrainedModel::new)
}

/// The same for a bettor's model. [FR-BET-013]
pub fn load_bet_model(file: &str) -> Result<Arc<BetModel>, SimError> {
    load(file, trained_bettor::FORMAT, BetModel::new)
}

fn load<F: DeserializeOwned, M>(
    file: &str,
    format: &str,
    check: fn(F) -> Result<M, ModelError>,
) -> Result<Arc<M>, SimError> {
    let fail = |why: String| SimError::Model { file: file.into(), why };
    // A run finds the files to record by this. [FR-IO-025]
    if !file.ends_with(".json") {
        return Err(fail("its name must end in .json".into()));
    }
    let bytes = std::fs::read(file).map_err(|e| fail(format!("cannot read it: {e}")))?;
    let header: ModelHeader =
        serde_json::from_slice(&bytes).map_err(|e| fail(format!("not a trained model: {e}")))?;
    header.check(format).map_err(|e| fail(e.to_string()))?;
    let model: F = serde_json::from_slice(&bytes).map_err(|e| fail(e.to_string()))?;
    let model = check(model).map_err(|e| fail(e.to_string()))?;
    Ok(Arc::new(model))
}
