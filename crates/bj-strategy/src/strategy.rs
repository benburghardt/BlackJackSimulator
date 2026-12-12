// [FR-STRAT-001] [NFR-STRAT-001]

use bj_core::action::Action;
use bj_core::event::GameEvent;
use bj_core::view::{DecisionView, InsuranceView};
use rand_xoshiro::Xoshiro256PlusPlus;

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

    fn on_event(&mut self, _event: &GameEvent) {}
}
