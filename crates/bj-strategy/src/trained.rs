//! A player whose action values were learned outside the simulator. The file and
//! the terms are explained in SPEC §6.7. [FR-STRAT-028] [FR-STRAT-029]

use std::sync::Arc;

use bj_core::action::{Action, AllowedActions};
use bj_core::card::NUM_VALUES;
use bj_core::rules::{Rules, SurrenderRule};
use bj_core::view::{DecisionView, InsuranceView};
use serde::de::IgnoredAny;
use serde::{Deserialize, Deserializer};
use thiserror::Error;

use crate::chart::{ChartStrategy, CompiledChart};
use crate::strategy::{SeatRng, Strategy};

pub const FORMAT: &str = "bjsim-player";
pub const FORMAT_VERSION: u32 = 1;
pub const FEATURE_VERSION: u32 = 1;

const INPUTS: usize = 10;
/// 1, the inputs, and the products of every two of them.
pub const TERMS: usize = 1 + INPUTS + INPUTS * (INPUTS + 1) / 2;
pub(crate) type Terms = [f64; TERMS];

/// Larger weights than this could overflow, and no fit gives them.
const MAX_WEIGHT: f64 = 1e6;

const HARD_TOTALS: std::ops::RangeInclusive<u8> = 4..=21;
const SOFT_TOTALS: std::ops::RangeInclusive<u8> = 12..=21;
const HAND_CELLS: usize = (18 + 10) * 10;
const SPLIT_CELLS: usize = 10 * 10;

#[derive(Debug, Error)]
#[error("{0}")]
pub struct ModelError(String);

pub(crate) fn fail<T>(why: String) -> Result<T, ModelError> {
    Err(ModelError(why))
}

/// What says whether the rest of a file can be read. Parsed first, so that a file
/// of another version is not reported as a misspelled one.
#[derive(Debug, Deserialize)]
pub struct ModelHeader {
    format: String,
    format_version: u32,
    feature_version: u32,
}

impl ModelHeader {
    pub fn check(&self, format: &str) -> Result<(), ModelError> {
        if self.format != format {
            return fail(format!("format is {:?}, expected {format:?}", self.format));
        }
        for (what, version, known) in [
            ("format_version", self.format_version, FORMAT_VERSION),
            ("feature_version", self.feature_version, FEATURE_VERSION),
        ] {
            if version != known {
                return fail(format!("{what} is {version}, but this version of bjsim reads only {known}"));
            }
        }
        Ok(())
    }
}

/// The file as it is written, before it is checked.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelFile {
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
    insurance: Vec<f64>,
    hands: Vec<HandEntry>,
    splits: Vec<SplitEntry>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct HandEntry {
    total: u8,
    soft: bool,
    up: u8,
    #[serde(deserialize_with = "null_or_weights")]
    hit: Option<Vec<f64>>,
    #[serde(deserialize_with = "null_or_weights")]
    stand: Option<Vec<f64>>,
    #[serde(deserialize_with = "null_or_weights")]
    double: Option<Vec<f64>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct SplitEntry {
    pair: u8,
    up: u8,
    #[serde(deserialize_with = "null_or_weights")]
    split: Option<Vec<f64>>,
}

/// Unlike a plain `Option`, this does not take a missing field for `null`.
fn null_or_weights<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<f64>>, D::Error> {
    Option::deserialize(d)
}

/// A checked model.
#[derive(Debug)]
pub struct TrainedModel {
    pub name: String,
    pub rules: Rules,
    min_unseen: u32,
    insurance: Terms,
    weights: Vec<Terms>,
    /// Indices into `weights` of hit, stand and double, by `hand_cell`.
    hands: Vec<[Option<u16>; 3]>,
    /// The same of splitting, by `split_cell`.
    splits: Vec<Option<u16>>,
}

fn hand_cell(total: u8, soft: bool, up: u8) -> usize {
    let row = if soft { 18 + total - SOFT_TOTALS.start() } else { total - HARD_TOTALS.start() };
    row as usize * 10 + up as usize - 1
}

fn split_cell(pair: u8, up: u8) -> usize {
    (pair as usize - 1) * 10 + up as usize - 1
}

/// The terms of the unseen cards, and how many there are.
pub(crate) fn terms(counts: &[u16; NUM_VALUES]) -> (Terms, u32) {
    let unseen: u32 = counts[1..].iter().map(|&n| n as u32).sum();
    let n = unseen as f64;
    let mut x = [52.0 / n; INPUTS];
    for (x, &count) in x.iter_mut().zip(&counts[1..INPUTS]) {
        *x = 10.0 * (count as f64 / n - 1.0 / 13.0);
    }
    let mut terms = [1.0; TERMS];
    terms[1..=INPUTS].copy_from_slice(&x);
    let mut at = 1 + INPUTS;
    for i in 0..INPUTS {
        for j in i..INPUTS {
            terms[at] = x[i] * x[j];
            at += 1;
        }
    }
    (terms, unseen)
}

pub(crate) fn dot(weights: &Terms, terms: &Terms) -> f64 {
    // Several sums side by side, which the compiler can turn into vector code.
    const LANES: usize = 6;
    let mut sums = [0.0; LANES];
    for (w, t) in weights.as_chunks::<LANES>().0.iter().zip(terms.as_chunks::<LANES>().0) {
        for lane in 0..LANES {
            sums[lane] += w[lane] * t[lane];
        }
    }
    sums.iter().sum()
}

impl TrainedModel {
    /// Check a file whose header was found to be good. [FR-STRAT-028]
    pub fn new(model: ModelFile) -> Result<Self, ModelError> {
        check_name_and_rules(&model.name, &model.rules, model.min_unseen)?;

        let mut weights = Vec::new();
        let mut add = |given: Option<Vec<f64>>, what: &str| match given {
            Some(given) => {
                weights.push(checked_weights(&given, what)?);
                Ok(Some(weights.len() as u16 - 1))
            }
            None => Ok(None),
        };
        let mut hands = vec![None; HAND_CELLS];
        for entry in model.hands {
            let HandEntry { total, soft, up, hit, stand, double } = entry;
            let what = format!("{} {total} against {up}", if soft { "soft" } else { "hard" });
            let totals = if soft { SOFT_TOTALS } else { HARD_TOTALS };
            if !totals.contains(&total) || !(1..=10).contains(&up) {
                return fail(format!("hands: there is no {what}"));
            }
            let cell = &mut hands[hand_cell(total, soft, up)];
            if cell.is_some() {
                return fail(format!("hands: {what} is given twice"));
            }
            *cell = Some([
                add(hit, &format!("{what}, hit"))?,
                add(stand, &format!("{what}, stand"))?,
                add(double, &format!("{what}, double"))?,
            ]);
        }
        let mut splits = vec![None; SPLIT_CELLS];
        for SplitEntry { pair, up, split } in model.splits {
            let what = format!("pair of {pair} against {up}");
            if !(1..=10).contains(&pair) || !(1..=10).contains(&up) {
                return fail(format!("splits: there is no {what}"));
            }
            let cell = &mut splits[split_cell(pair, up)];
            if cell.is_some() {
                return fail(format!("splits: {what} is given twice"));
            }
            *cell = Some(add(split, &what)?);
        }
        let missing = |found: usize, all: usize, what: &str| match found == all {
            true => Ok(()),
            false => fail(format!("{what}: {} of the {all} entries are missing", all - found)),
        };
        missing(hands.iter().flatten().count(), HAND_CELLS, "hands")?;
        missing(splits.iter().flatten().count(), SPLIT_CELLS, "splits")?;

        Ok(TrainedModel {
            name: model.name,
            rules: model.rules,
            min_unseen: model.min_unseen,
            insurance: checked_weights(&model.insurance, "insurance")?,
            weights,
            hands: hands.into_iter().flatten().collect(),
            splits: splits.into_iter().flatten().collect(),
        })
    }

    /// Refuse a table the model was not trained for. [FR-STRAT-029]
    pub fn check_rules(&self, rules: &Rules) -> Result<(), ModelError> {
        check_rules(&self.rules, rules)
    }

    /// The value of a play in a hand, if there was data to learn it from.
    fn value(&self, action: Action, view: &DecisionView, terms: &Terms) -> Option<f64> {
        let up = view.dealer_up.value();
        let hand = || &self.hands[hand_cell(view.best_total, view.is_soft, up)];
        let weights = match action {
            Action::Surrender => return Some(-0.5),
            Action::Split => self.splits[split_cell(view.cards[0].value(), up)],
            Action::Hit => hand()[0],
            Action::Stand => hand()[1],
            Action::Double => hand()[2],
        }?;
        Some(dot(&self.weights[weights as usize], terms))
    }

    /// The legal action worth most, or `None` where the model does not know.
    fn best(&self, view: &DecisionView) -> Option<Action> {
        const ORDER: [Action; 5] =
            [Action::Stand, Action::Hit, Action::Double, Action::Split, Action::Surrender];
        let (terms, unseen) = terms(&view.remaining_by_value);
        if unseen < self.min_unseen {
            return None;
        }
        let mut best = (Action::Stand, f64::NEG_INFINITY);
        for action in ORDER {
            if view.allowed.is_allowed(action) {
                let value = self.value(action, view, &terms)?;
                if value > best.1 {
                    best = (action, value);
                }
            }
        }
        Some(best.0)
    }

    /// The value of taking insurance, per initial bet.
    fn insurance_value(&self, counts: &[u16; NUM_VALUES]) -> Option<f64> {
        let (terms, unseen) = terms(counts);
        (unseen >= self.min_unseen).then(|| dot(&self.insurance, &terms))
    }

    /// Whether, on a fresh shoe, it hits and stands on the same totals as `chart`,
    /// but for plays that are nearly equal. [FR-IO-012]
    pub fn hits_and_stands_like(&self, chart: &CompiledChart) -> bool {
        const NEARLY_EQUAL: f64 = 0.02;
        let mut counts = [4 * self.rules.decks as u16; NUM_VALUES];
        counts[0] = 0;
        counts[10] *= 4;
        let (terms, _) = terms(&counts);
        let allowed = AllowedActions::new(AllowedActions::HIT | AllowedActions::STAND);
        let hard = HARD_TOTALS.map(|total| (total, false));
        hard.chain(SOFT_TOTALS.map(|total| (total, true))).all(|(total, soft)| {
            (1..=10u8).all(|up| {
                let [Some(hit), Some(stand), _] = self.hands[hand_cell(total, soft, up)] else {
                    return true; // played by basic strategy
                };
                let gain = dot(&self.weights[hit as usize], &terms) - dot(&self.weights[stand as usize], &terms);
                let col = if up == 1 { 9 } else { up as usize - 2 };
                let row = if soft { &chart.soft[total as usize - 12] } else { &chart.hard[total as usize - 4] };
                let chart_hits = row[col].resolve(allowed, true) == Action::Hit;
                chart_hits == (gain > 0.0) || gain.abs() < NEARLY_EQUAL
            })
        })
    }
}

/// The cards of a full shoe by value.
pub(crate) fn fresh_shoe(rules: &Rules) -> [u16; NUM_VALUES] {
    let mut counts = [4 * u16::from(rules.decks); NUM_VALUES];
    (counts[0], counts[10]) = (0, 16 * u16::from(rules.decks));
    counts
}

/// What every model file must have right, whatever it predicts. [FR-STRAT-028]
pub(crate) fn check_name_and_rules(name: &str, rules: &Rules, min_unseen: u32) -> Result<(), ModelError> {
    let name_ok = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-';
    if name.is_empty() || name.len() > 40 || !name.chars().all(name_ok) {
        return fail(format!("name must be 1 to 40 lower-case letters, digits, '_' or '-', got {name:?}"));
    }
    rules.validate().map_err(|e| ModelError(format!("rules: {e}")))?;
    if matches!(rules.surrender, SurrenderRule::EarlyAll | SurrenderRule::EarlyExceptAce) {
        return fail(format!("format version {FORMAT_VERSION} has no values for early surrender"));
    }
    if min_unseen == 0 {
        return fail("min_unseen must be at least 1".into());
    }
    // The model would never be asked.
    let most = u32::from(fresh_shoe(rules).iter().sum::<u16>());
    if min_unseen > most {
        return fail(format!("min_unseen is {min_unseen}, but a full shoe has {most} cards"));
    }
    Ok(())
}

/// Every rule but the number of seats must be the one trained for.
pub(crate) fn check_rules(trained: &Rules, active: &Rules) -> Result<(), ModelError> {
    let table = |rules: &Rules| toml::Table::try_from(rules).expect("Rules serializes");
    let (own, active) = (table(trained), table(active));
    let differ: Vec<String> = own
        .iter()
        .filter(|(rule, value)| *rule != "seats" && active.get(*rule) != Some(value))
        .map(|(rule, value)| format!("{rule} = {value}, not {}", active[rule]))
        .collect();
    if differ.is_empty() {
        return Ok(());
    }
    fail(format!("it was trained for other rules than this table's: {}", differ.join("; ")))
}

pub(crate) fn checked_weights(given: &[f64], what: &str) -> Result<Terms, ModelError> {
    let weights: Terms = given
        .try_into()
        .map_err(|_| ModelError(format!("{what}: expected {TERMS} weights, got {}", given.len())))?;
    match weights.iter().find(|w| w.is_nan() || w.abs() > MAX_WEIGHT) {
        Some(w) => fail(format!("{what}: {w} is not a usable weight")),
        None => Ok(weights),
    }
}

/// Plays a trained model, and basic strategy where the model has no answer.
#[derive(Clone)]
pub struct TrainedStrategy {
    model: Arc<TrainedModel>,
    basic: ChartStrategy,
}

impl TrainedStrategy {
    /// `basic` is the `basic_computed` chart for `rules`.
    pub fn new(model: Arc<TrainedModel>, rules: &Rules, basic: CompiledChart) -> Result<Self, ModelError> {
        model.check_rules(rules)?;
        Ok(Self { model, basic: ChartStrategy::new(basic, rules.double_after_split) })
    }
}

impl Strategy for TrainedStrategy {
    fn id(&self) -> &str {
        &self.model.name
    }

    fn decide(&mut self, view: &DecisionView, rng: &mut SeatRng) -> Action {
        match self.model.best(view) {
            Some(action) => action,
            None => self.basic.decide(view, rng),
        }
    }

    fn insurance(&mut self, view: &InsuranceView, _rng: &mut SeatRng) -> bool {
        self.model.insurance_value(&view.remaining_by_value).is_some_and(|value| value > 0.0)
    }

    fn even_money(&mut self, view: &InsuranceView, _rng: &mut SeatRng) -> bool {
        self.model.insurance_value(&view.remaining_by_value).is_some_and(|value| {
            // Insurance is worth 1.5 p - 0.5 when p is the chance of a blackjack.
            let blackjack = (value + 0.5) / 1.5;
            (1.0 - blackjack) * self.model.rules.blackjack_payout < 1.0
        })
    }

    // [FR-STRAT-030]
    fn model(&self) -> Option<&TrainedModel> {
        Some(&self.model)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terms_follow_the_documented_order() {
        let mut counts = [0u16; NUM_VALUES];
        counts[1..].copy_from_slice(&[24, 23, 22, 24, 20, 24, 24, 18, 24, 90]);
        let (t, n) = terms(&counts);
        assert_eq!((n, TERMS), (293, 66));
        let x = |i: usize| match i {
            10 => 52.0 / 293.0,
            _ => 10.0 * (counts[i] as f64 / 293.0 - 1.0 / 13.0),
        };
        assert_eq!(t[0], 1.0);
        for i in 1..=10 {
            assert_eq!(t[i], x(i));
        }
        assert_eq!((t[11], t[12], t[20]), (x(1) * x(1), x(1) * x(2), x(1) * x(10)));
        assert_eq!((t[21], t[65]), (x(2) * x(2), x(10) * x(10)));
        assert_eq!(dot(&std::array::from_fn(|i| i as f64), &[1.0; TERMS]), (65 * 66 / 2) as f64);
    }
}
