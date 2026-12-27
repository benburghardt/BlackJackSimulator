// [FR-STRAT-001] [NFR-STRAT-001]

use bj_core::action::Action;
use bj_core::card::Card;
use bj_core::event::GameEvent;
use bj_core::view::{DecisionView, InsuranceView};
use bj_core::Table;
use rand_xoshiro::Xoshiro256PlusPlus;

use crate::chart::CompiledChart;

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

/// Context provided to oracle_shoe before each decide()/insurance()/even_money() call. [NFR-STRAT-003]
#[derive(Clone)]
pub struct OracleContext {
    pub table: Table,
    pub strategies: Vec<Box<dyn Strategy>>,
    pub seat_rngs: Vec<SeatRng>,
    pub my_seat: usize,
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

    fn on_event(&mut self, _event: &GameEvent) {}

    /// Called by the driver before decide()/insurance()/even_money() for
    /// strategies with `SHOE_ORDER` privilege. Default is a no-op.
    fn set_oracle_context(&mut self, _ctx: OracleContext) {}
}
