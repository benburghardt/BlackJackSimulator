//! Basic strategy with the 18 most valuable Hi-Lo deviations. [FR-STRAT-024]

use bj_core::action::Action;
use bj_core::rules::{HoleCardRule, Rules};
use bj_core::view::{DecisionView, InsuranceView};

use crate::chart::{ChartStrategy, CompiledChart};
use crate::strategy::{SeatRng, Strategy};

/// Insurance is taken from this true count up.
const INSURANCE_INDEX: i8 = 3;

/// The player's hand in a deviation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum On {
    Hard(u8),
    Tens,
}

/// The side of its index on which a play departs from basic strategy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum When {
    /// At the index or above it.
    From,
    Below,
}

struct Deviation {
    on: On,
    /// Dealer up-card value, 1 for an ace.
    up: u8,
    index: i8,
    when: When,
    play: Action,
}

const fn deviation(on: On, up: u8, index: i8, when: When, play: Action) -> Deviation {
    Deviation { on, up, index, when, play }
}

/// The Illustrious 18 in the order of the source; the first, insurance, is
/// `INSURANCE_INDEX`.
///
/// Source: Don Schlesinger, *Blackjack Attack*, 3rd ed. (2004), p. 62, for a
/// dealer who stands on soft 17, as reprinted with permission at
/// <https://wizardofodds.com/games/blackjack/card-counting/high-low/>. The same
/// 18 numbers are given from his 1986 article "Attacking the Shoe" at
/// <https://blackjackfan.blogspot.com/2007/09/illustrious-18-indices.html>.
///
/// The source has the player stand, double or split when the true count equals
/// or exceeds the index, so the exact true count and the floored one give the
/// same play. Truncating or rounding it would not.
const DEVIATIONS: [Deviation; 17] = [
    deviation(On::Hard(16), 10, 0, When::From, Action::Stand),
    deviation(On::Hard(15), 10, 4, When::From, Action::Stand),
    deviation(On::Tens, 5, 5, When::From, Action::Split),
    deviation(On::Tens, 6, 4, When::From, Action::Split),
    deviation(On::Hard(10), 10, 4, When::From, Action::Double),
    deviation(On::Hard(12), 3, 2, When::From, Action::Stand),
    deviation(On::Hard(12), 2, 3, When::From, Action::Stand),
    deviation(On::Hard(11), 1, 1, When::From, Action::Double),
    deviation(On::Hard(9), 2, 1, When::From, Action::Double),
    deviation(On::Hard(10), 1, 4, When::From, Action::Double),
    deviation(On::Hard(9), 7, 3, When::From, Action::Double),
    deviation(On::Hard(16), 9, 5, When::From, Action::Stand),
    deviation(On::Hard(13), 2, -1, When::Below, Action::Hit),
    deviation(On::Hard(12), 4, 0, When::Below, Action::Hit),
    deviation(On::Hard(12), 5, -2, When::Below, Action::Hit),
    deviation(On::Hard(12), 6, -1, When::Below, Action::Hit),
    deviation(On::Hard(13), 3, -2, When::Below, Action::Hit),
];

impl Deviation {
    fn applies(&self, view: &DecisionView) -> bool {
        let hand = match self.on {
            On::Hard(total) => !view.is_soft && view.hard_total == total,
            On::Tens => view.is_pair && view.cards[0].value() == 10,
        };
        let count = match self.when {
            When::From => view.true_count >= f32::from(self.index),
            When::Below => view.true_count < f32::from(self.index),
        };
        hand && count && view.dealer_up.value() == self.up && view.allowed.is_allowed(self.play)
    }
}

/// Plays a basic strategy chart, except where the Hi-Lo true count calls for one
/// of the 18 deviations.
#[derive(Debug, Clone)]
pub struct IllustriousStrategy {
    basic: ChartStrategy,
}

impl IllustriousStrategy {
    /// `basic` is the basic strategy for the rules in play.
    pub fn new(basic: CompiledChart, das: bool) -> Self {
        Self { basic: ChartStrategy::new(basic, das) }
    }

    /// One message per rule the published indices do not cover.
    pub fn warnings(rules: &Rules) -> Vec<String> {
        let mut uncovered = Vec::new();
        if !(4..=6).contains(&rules.decks) {
            uncovered.push(("4 or 6 decks", format!("decks = {}", rules.decks)));
        }
        if rules.dealer_hits_soft_17 {
            uncovered.push(("dealer_hits_soft_17 = false", "dealer_hits_soft_17 = true".into()));
        }
        if !rules.double_after_split {
            uncovered.push(("double_after_split = true", "double_after_split = false".into()));
        }
        if rules.hole_card == HoleCardRule::Enhc {
            uncovered.push(("hole_card = \"us_peek\"", "hole_card = \"enhc\"".into()));
        }
        if rules.even_money_offered && rules.blackjack_payout != 1.5 {
            uncovered.push((
                "even money at blackjack_payout = 1.5",
                format!("blackjack_payout = {:?}", rules.blackjack_payout),
            ));
        }
        uncovered
            .into_iter()
            .map(|(published, active)| {
                format!("the indices are published for {published}, but the rules have {active}")
            })
            .collect()
    }
}

impl Strategy for IllustriousStrategy {
    fn id(&self) -> &str {
        "illustrious_18"
    }

    fn decide(&mut self, view: &DecisionView, rng: &mut SeatRng) -> Action {
        let basic = self.basic.decide(view, rng);
        // The indices choose between hitting, standing and doubling a total (or
        // splitting tens). They say nothing about a hand worth giving up or a
        // pair worth splitting.
        if matches!(basic, Action::Surrender | Action::Split) {
            return basic;
        }
        DEVIATIONS.iter().find(|d| d.applies(view)).map_or(basic, |d| d.play)
    }

    /// The basic strategy chart, so that each deviation is a departure from it.
    /// [FR-VIZ-008]
    fn chart(&self) -> Option<&CompiledChart> {
        Some(self.basic.chart())
    }

    fn insurance(&mut self, view: &InsuranceView, _rng: &mut SeatRng) -> bool {
        view.true_count >= f32::from(INSURANCE_INDEX)
    }

    /// At a 3:2 payout, even money is a blackjack with insurance.
    fn even_money(&mut self, view: &InsuranceView, rng: &mut SeatRng) -> bool {
        self.insurance(view, rng)
    }
}
