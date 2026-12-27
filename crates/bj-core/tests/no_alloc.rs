//! Allocation test: playing rounds allocates nothing on the heap.
//! [NFR-ENGINE-001]
//!
//! Counts the allocations of this thread only, so the test harness does not
//! disturb it. The file holds one test because the allocator is global.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use bj_core::action::{Action, Decision};
use bj_core::card::{Card, ACE, SEVEN, TEN, TWO};
use bj_core::rules::{Rules, SurrenderRule};
use bj_core::shoe::Shoe;
use bj_core::table::{Step, Table};

use rand::{Rng, SeedableRng};
use rand_xoshiro::Xoshiro256PlusPlus;

struct CountingAlloc;

thread_local! {
    static ALLOCS: Cell<u64> = const { Cell::new(0) };
}

// SAFETY: defers to `System`; the counter is a const-initialized `Cell`, which
// does not allocate. The default `realloc` and `alloc_zeroed` go through `alloc`.
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.with(|n| n.set(n.get() + 1));
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOC: CountingAlloc = CountingAlloc;

/// What was played, so the test can show it covered every kind of play.
#[derive(Default, Debug)]
struct Played {
    actions: [u64; 5],
    insurance: u64,
    even_money: u64,
    most_hands: usize,
}

/// Plays rounds of uniformly random legal actions, shuffles included.
fn play(table: &mut Table, rng: &mut Xoshiro256PlusPlus, rounds: u32) -> Played {
    let mut played = Played::default();
    for _ in 0..rounds {
        if table.needs_shuffle() {
            table.shuffle_and_burn(rng, &mut ());
        }
        let mut step = table.begin_round(&mut ());
        loop {
            let decision = match &step {
                Step::RoundComplete(result) => {
                    let hands = result.seats.iter().map(|s| s.hands.len()).max().unwrap();
                    played.most_hands = played.most_hands.max(hands);
                    break;
                }
                Step::NeedDecision { view, .. } => {
                    let action = loop {
                        let a = Action::ALL[rng.gen_range(0..5)];
                        if view.allowed.is_allowed(a) {
                            break a;
                        }
                    };
                    played.actions[action as usize] += 1;
                    Decision::Play(action)
                }
                Step::NeedInsurance { .. } => {
                    played.insurance += 1;
                    Decision::Insurance(rng.gen())
                }
                Step::NeedEvenMoney { .. } => {
                    played.even_money += 1;
                    Decision::EvenMoney(rng.gen())
                }
            };
            step = table.apply(decision, &mut ());
        }
    }
    played
}

#[test]
fn rounds_allocate_nothing() {
    let mut rng = Xoshiro256PlusPlus::seed_from_u64(42);
    for seats in [1, 7] {
        let rules = Rules {
            seats,
            surrender: SurrenderRule::Late,
            even_money_offered: true,
            resplit_aces: true,
            hit_split_aces: true,
            ..Rules::default()
        };
        let mut table = Table::new(rules);
        table.shuffle_and_burn(&mut rng, &mut ());

        let rounds = 20_000;
        let before = ALLOCS.get();
        let played = play(&mut table, &mut rng, rounds);
        let allocs = ALLOCS.get() - before;

        println!("{seats} seats: {allocs} allocations in {rounds} rounds; {played:?}");
        assert!(played.actions.iter().all(|&n| n > 100), "{played:?}");
        assert!(played.insurance > 100 && played.even_money > 10, "{played:?}");
        assert_eq!(played.most_hands, 4);
        assert_eq!(allocs, 0, "{seats} seats, {rounds} rounds");
    }

    // The longest hand possible, which no random play finds: ten aces, a two and
    // eight aces make 20 and a last ace 21.
    let mut order = vec![ACE, TEN, ACE, SEVEN];
    order.extend([ACE; 8]);
    order.push(TWO);
    order.extend([ACE; 9]);
    let shoe = Shoe::from_order(order.into_iter().map(Card::new).collect());
    let mut table = Table::with_shoe(Rules::default(), shoe);
    let before = ALLOCS.get();
    let mut step = table.begin_round(&mut ());
    let cards = loop {
        match step {
            Step::RoundComplete(result) => break result.seats[0].hands[0].cards.len(),
            _ => step = table.apply(Decision::Play(Action::Hit), &mut ()),
        }
    };
    assert_eq!((cards, ALLOCS.get() - before), (20, 0));
}
