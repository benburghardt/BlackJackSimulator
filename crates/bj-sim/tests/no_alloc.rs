//! Allocation test: with output off, simulating more rounds allocates no more
//! memory. [NFR-ENGINE-001]
//!
//! The file holds one test because the allocator is global.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use bj_sim::{Betting, chunk::run_chunk, resolve::resolve_seats, ExperimentConfig};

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

#[test]
fn rounds_with_output_off_allocate_nothing() {
    let tables = [
        ("late surrender", config("late", "")),
        ("early surrender", config("early_all", "")),
        ("a bankroll", config("late", "[bankroll]\nunits = 20")),
        ("a trained model", trained_player()),
        ("seats that sit out", sitting_out()), // [FR-BET-015]
    ];
    for (table, config) in tables {
        let strategies = resolve_seats(&config).unwrap();
        let betting = Betting::from_config(&config).unwrap();
        let allocs = |rounds| {
            let before = ALLOCS.get();
            run_chunk(&config.rules, &strategies, &betting, 1, 0, rounds, None, 1, None, None);
            ALLOCS.get() - before
        };
        let setup = allocs(0);
        assert_eq!(allocs(20_000) - setup, 0, "{table}: beyond the {setup} that set up a chunk");
    }
}

fn sitting_out() -> ExperimentConfig {
    let mut config = config("late", "[betting]\nsit_out = true\n[bankroll]\nunits = 50");
    let bettor = "type = 'spread'\nunits = 0\nsteps = [[1, 1], [2, 4]]";
    let bettor = toml::Value::Table(toml::from_str(bettor).unwrap());
    for seat in &mut config.seats[1..4] {
        seat.params.insert("bettor".into(), bettor.clone());
    }
    config
}

/// Its rules leave it no place at the table below. [FR-STRAT-029] [FR-BET-013]
fn trained_player() -> ExperimentConfig {
    let model = concat!(env!("CARGO_MANIFEST_DIR"), "/../../strategies/trained_6d_s17.json");
    ExperimentConfig::from_toml(&format!(
        "[experiment]\nname = 'no_alloc'\nrounds = 500\nseed = 1\n[rules]\nsurrender = 'late'\n\
         [bankroll]\nunits = 1000\nsession_rounds = 100\n[[seats]]\nstrategy = '{model}'\n\
         bettor = {{ type = 'trained', model = '{bets}' }}\n[[seats]]\nstrategy = 'noisy'\nbase = '{model}'\nerror_rate = 0.1\n",
        bets = model.replace(".json", "_bets.json")
    ))
    .unwrap()
}

fn config(surrender: &str, bankroll: &str) -> ExperimentConfig {
    let text = r#"
[experiment]
name = "no_alloc"
rounds = 500
chunk_rounds = 500
seed = 1

[rules]
surrender = "SURRENDER"
resplit_aces = true
even_money_offered = true

[[seats]]
strategy = "book_card"

[[seats]]
strategy = "basic_computed"

[[seats]]
strategy = "explore"
base = "basic_computed"

[[seats]]
strategy = "illustrious_18"
insurance = { p = 0.5 }

[[seats]]
strategy = "explore"
base = "noisy"
base_params = { base = "dealer_mimic", error_rate = 0.1 }
scope = "all"

[[seats]]
strategy = "random"
"#;
    ExperimentConfig::from_toml(&(text.replace("SURRENDER", surrender) + bankroll)).unwrap()
}
