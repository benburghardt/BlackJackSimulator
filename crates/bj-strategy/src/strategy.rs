// [FR-STRAT-001] [NFR-STRAT-001]

use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};

use bj_core::action::{Action, AllowedActions};
use bj_core::card::Card;
use bj_core::event::GameEvent;
use bj_core::view::{DecisionView, InsuranceView};
use bj_core::Table;
use rand::SeedableRng;
use rand_xoshiro::Xoshiro256PlusPlus;

use crate::bettor::BetLimits;
use crate::chart::CompiledChart;
use crate::trained::TrainedModel;

/// Per-seat RNG, seeded from chunk seed + seat index.
pub type SeatRng = Xoshiro256PlusPlus;

/// Privilege flags a strategy can request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Privileges(u8);

impl Privileges {
    pub const NONE: Self = Privileges(0);
    pub const HOLE_CARD: Self = Privileges(1 << 0);
    pub const SHOE_ORDER: Self = Privileges(1 << 1);

    #[inline]
    pub fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    #[inline]
    pub fn union(self, other: Self) -> Self {
        Privileges(self.0 | other.0)
    }
}

/// Enables cloning `Box<dyn Strategy>`.
pub trait CloneStrategy {
    fn clone_box(&self) -> Box<dyn Strategy>;
}

impl<T: Strategy + Clone + 'static> CloneStrategy for T {
    fn clone_box(&self) -> Box<dyn Strategy> {
        Box::new(self.clone())
    }
}

impl Clone for Box<dyn Strategy> {
    fn clone(&self) -> Self {
        self.clone_box()
    }
}

/// The hole card, for a strategy whose privileges let it see one. Play and
/// oracle look-ahead both use this, so a seat gets the same view in either.
/// [NFR-STRAT-003] [FR-STRAT-025]
pub fn visible_hole_card(strategy: &dyn Strategy, table: &Table) -> Option<Card> {
    let privs = strategy.privileges();
    if privs.contains(Privileges::HOLE_CARD) || privs.contains(Privileges::SHOE_ORDER) {
        table.dealer_hole_card()
    } else {
        None
    }
}

/// A play that a strategy chose and the table does not allow. That is a fault in
/// the strategy, so nobody plays on after one. [FR-ENGINE-012]
#[derive(Debug, Clone, PartialEq)]
pub struct IllegalPlay {
    pub strategy: String,
    pub seat: usize,
    pub hand_idx: usize,
    pub action: Action,
    /// Card values, ace 1.
    pub cards: Vec<u8>,
    pub dealer_up: u8,
    pub allowed: AllowedActions,
    /// Asked about early surrender, before the hand is played.
    pub early_surrender: bool,
    /// Found while an oracle looked ahead, perhaps to a later round.
    pub look_ahead: bool,
}

impl std::fmt::Display for IllegalPlay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let cards: Vec<String> = self.cards.iter().map(u8::to_string).collect();
        write!(
            f,
            "the strategy {} at seat {} is faulty: it chose {:?}, which is not allowed, for hand {} ({}) \
             against a dealer {}{}{}; allowed: {}",
            self.strategy,
            self.seat,
            self.action,
            self.hand_idx,
            cards.join(", "),
            self.dealer_up,
            if self.early_surrender { " when offered early surrender" } else { "" },
            if self.look_ahead { " in an oracle's look-ahead" } else { "" },
            self.allowed,
        )
    }
}

impl std::error::Error for IllegalPlay {}

/// Check what `strategy` answered to `view`. Everything that applies a strategy's
/// play calls this first. Insurance and even money are answered yes or no, which
/// are both legal. [FR-ENGINE-012]
#[inline]
pub fn check_play(
    strategy: &dyn Strategy,
    table: &Table,
    seat: usize,
    hand_idx: usize,
    view: &DecisionView,
    action: Action,
) -> Result<(), Box<IllegalPlay>> {
    if view.allowed.is_allowed(action) {
        return Ok(());
    }
    Err(illegal_play(strategy, table, seat, hand_idx, view, action))
}

#[cold]
#[inline(never)]
fn illegal_play(
    strategy: &dyn Strategy,
    table: &Table,
    seat: usize,
    hand_idx: usize,
    view: &DecisionView,
    action: Action,
) -> Box<IllegalPlay> {
    Box::new(IllegalPlay {
        strategy: strategy.id().to_string(),
        seat,
        hand_idx,
        action,
        cards: view.cards.iter().map(|c| c.value()).collect(),
        dealer_up: view.dealer_up.value(),
        allowed: view.allowed,
        early_surrender: table.is_early_surrender_offer(),
        look_ahead: false,
    })
}

/// Another seat's play in an oracle's look-ahead. `decide` has no way to report an
/// error, so an illegal play unwinds to [`catch_look_ahead`]. [FR-ENGINE-012]
pub(crate) fn look_ahead_play(
    strategy: &mut dyn Strategy,
    table: &Table,
    seat: usize,
    hand_idx: usize,
    view: &DecisionView,
    rng: &mut SeatRng,
) -> Action {
    let action = strategy.decide(view, rng);
    if let Err(mut fault) = check_play(strategy, table, seat, hand_idx, view, action) {
        fault.look_ahead = true;
        resume_unwind(fault);
    }
    action
}

/// Run `play`, in which strategies are asked, and return the illegal play that an
/// oracle's look-ahead came upon. What `play` was working on is half done then.
/// Any other panic goes on. [FR-ENGINE-012]
pub fn catch_look_ahead<T>(play: impl FnOnce() -> T) -> Result<T, Box<IllegalPlay>> {
    catch_unwind(AssertUnwindSafe(play)).map_err(|payload| match payload.downcast::<IllegalPlay>() {
        Ok(fault) => fault,
        Err(other) => resume_unwind(other),
    })
}

/// Context provided to oracle_shoe before each decide()/insurance()/even_money() call. [NFR-STRAT-003]
#[derive(Clone)]
pub struct OracleContext {
    pub table: Table,
    pub strategies: Vec<Box<dyn Strategy>>,
    pub seat_rngs: Vec<SeatRng>,
    pub my_seat: usize,
}

/// For strategies that take an RNG and never draw from it.
fn unused_rng() -> SeatRng {
    SeatRng::seed_from_u64(0)
}

/// The money side of the round about to be dealt, for a strategy that plans
/// rounds ahead. [FR-BET-011]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RoundMoney {
    pub limits: BetLimits,
    /// What the seat has, in units; infinite without a bankroll.
    pub bankroll: f64,
    /// What the seat's bettor asks for, before the bankroll limits it.
    pub bettor_units: u32,
    /// Rounds left in the session, this one included; `u64::MAX` without one.
    pub rounds_left: u64,
}

/// A playing strategy. Implementations must be `Send + Clone`.
pub trait Strategy: Send + CloneStrategy {
    fn id(&self) -> &str;

    fn decide(&mut self, view: &DecisionView, rng: &mut SeatRng) -> Action;

    fn insurance(&mut self, _view: &InsuranceView, _rng: &mut SeatRng) -> bool {
        false
    }

    fn even_money(&mut self, _view: &InsuranceView, _rng: &mut SeatRng) -> bool {
        false
    }

    /// The chance that `decide` picks this action in this state. A recorded
    /// decision carries it, so that a model can correct for how often each action
    /// was tried. [FR-IO-020]
    ///
    /// The default asks again, which is right for a strategy that never draws from
    /// its RNG; one that does must override it, and a wrapper must ask its base.
    /// A strategy with `SHOE_ORDER` needs its context set first, as for `decide`.
    fn action_probability(&mut self, view: &DecisionView, action: Action) -> f64 {
        f64::from(self.decide(view, &mut unused_rng()) == action)
    }

    /// The chance that `insurance` takes it. See `action_probability`.
    fn insurance_probability(&mut self, view: &InsuranceView) -> f64 {
        f64::from(self.insurance(view, &mut unused_rng()))
    }

    /// The chance that `even_money` takes it. See `action_probability`.
    fn even_money_probability(&mut self, view: &InsuranceView) -> f64 {
        f64::from(self.even_money(view, &mut unused_rng()))
    }

    fn privileges(&self) -> Privileges {
        Privileges::NONE
    }

    /// Whether every answer follows from the view alone. A strategy that draws
    /// from its RNG or remembers earlier rounds must return false: a whole-shoe
    /// oracle plans around the table's future answers. A wrapper is predictable
    /// only if what it wraps is. [FR-STRAT-025]
    fn is_predictable(&self) -> bool {
        true
    }

    /// Whether it plans rounds ahead, and so can only play where every seat is
    /// predictable, its own included. Wrappers must forward this.
    /// [FR-STRAT-025]
    fn needs_predictable_table(&self) -> bool {
        false
    }

    /// The chart it plays from, if it has one. It may depart from it. Wrappers
    /// must forward this. [FR-VIZ-008]
    fn chart(&self) -> Option<&CompiledChart> {
        None
    }

    /// The trained model it plays, if any. Wrappers must forward this.
    /// [FR-STRAT-030]
    fn model(&self) -> Option<&TrainedModel> {
        None
    }

    /// Whether the seat insures as this strategy answers, so that an oracle can
    /// plan the answer. A wrapper that answers for it must return false.
    /// [FR-BET-011]
    fn chooses_insurance(&self) -> bool {
        true
    }

    /// Called between rounds, before every deal, for strategies that need a
    /// predictable table. Returns the seat's bet if the strategy chooses it, and
    /// `None` to leave it to the seat's bettor. The context gives away the card
    /// order, which a `Bettor` never sees. Wrappers must forward this.
    /// [FR-BET-011]
    fn plan_round(&mut self, _ctx: OracleContext, _money: &RoundMoney) -> Option<u32> {
        None
    }

    fn on_event(&mut self, _event: &GameEvent) {}

    /// Called by the driver before decide()/insurance()/even_money() for
    /// strategies with `SHOE_ORDER` privilege. Default is a no-op.
    fn set_oracle_context(&mut self, _ctx: OracleContext) {}
}
