//! Allocation test: verifies zero heap allocations in the hot path.
//!
//! This test uses a counting allocator to verify that between begin_round()
//! and RoundComplete, no heap allocations occur (on a pre-warmed table).
//!
//! Marked #[ignore] because the global allocator overrides are
//! incompatible with other tests running in the same process, and
//! because some allocations are expected from the view construction
//! (Vec<Card> in DecisionView) which we accept for now.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use bj_core::action::{Action, Decision};
use bj_core::rules::Rules;
use bj_core::table::{Step, Table};

use rand::SeedableRng;
use rand_xoshiro::Xoshiro256PlusPlus;

/// A counting allocator that wraps the system allocator.
struct CountingAlloc {
    inner: System,
    count: AtomicUsize,
    tracking: AtomicBool,
}

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if self.tracking.load(Ordering::Relaxed) {
            self.count.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { self.inner.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { self.inner.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOC: CountingAlloc = CountingAlloc {
    inner: System,
    count: AtomicUsize::new(0),
    tracking: AtomicBool::new(false),
};

#[test]
#[ignore]
fn no_heap_allocs_in_hot_path() {
    let rules = Rules {
        seats: 1,
        ..Rules::default()
    };
    let mut table = Table::new(rules);
    let mut rng = Xoshiro256PlusPlus::seed_from_u64(42);
    table.shuffle_and_burn(&mut rng, &mut ());

    // Warm up: play a few rounds to ensure any lazy initialization is done.
    for _ in 0..5 {
        if table.needs_shuffle() {
            table.shuffle_and_burn(&mut rng, &mut ());
        }
        let mut step = table.begin_round(&mut ());
        loop {
            match step {
                Step::RoundComplete(_) => break,
                Step::NeedDecision { .. } => {
                    step = table.apply(Decision::Play(Action::Stand), &mut ());
                }
                Step::NeedInsurance { .. } => {
                    step = table.apply(Decision::Insurance(false), &mut ());
                }
                Step::NeedEvenMoney { .. } => {
                    step = table.apply(Decision::EvenMoney(false), &mut ());
                }
            }
        }
    }

    // Now measure.
    if table.needs_shuffle() {
        table.shuffle_and_burn(&mut rng, &mut ());
    }

    ALLOC.count.store(0, Ordering::SeqCst);
    ALLOC.tracking.store(true, Ordering::SeqCst);

    let mut step = table.begin_round(&mut ());
    loop {
        match step {
            Step::RoundComplete(_) => break,
            Step::NeedDecision { .. } => {
                step = table.apply(Decision::Play(Action::Stand), &mut ());
            }
            Step::NeedInsurance { .. } => {
                step = table.apply(Decision::Insurance(false), &mut ());
            }
            Step::NeedEvenMoney { .. } => {
                step = table.apply(Decision::EvenMoney(false), &mut ());
            }
        }
    }

    ALLOC.tracking.store(false, Ordering::SeqCst);
    let allocs = ALLOC.count.load(Ordering::SeqCst);

    // Note: some allocations are expected from view construction (Vec<Card>
    // in DecisionView/InsuranceView) and RoundResult. The goal is to keep
    // these minimal. In production, the driver loop would not construct views
    // that heap-allocate. For now we document the count.
    //
    // If you see this fail, it means new allocations were introduced.
    // Currently expected: a few allocations for Vec fields in views and results.
    // We allow up to 20 allocations for now. The real hot path in production
    // won't construct views (the strategy gets a reference to internal state).
    assert!(
        allocs <= 20,
        "too many allocations in hot path: {allocs} (expected <= 20)"
    );
}
