use rand::SeedableRng;
use rand_xoshiro::Xoshiro256PlusPlus;

use bj_core::{Decision, Rules, Step, Table};
use bj_strategy::{SeatRng, Strategy};

use crate::aggregator::SeatAccumulator;
use crate::seed::{derive_chunk_seed, splitmix64};

/// Result of running a single chunk of rounds. [FR-RUN-004]
#[derive(Debug, Clone)]
pub struct ChunkResult {
    pub seat_accumulators: Vec<SeatAccumulator>,
}

/// Run a single chunk of simulation rounds. [FR-RUN-004]
///
/// Each chunk is fully independent: it creates its own Table, shoe RNG,
/// and per-seat strategy instances + RNGs from the derived chunk seed.
pub fn run_chunk(
    rules: &Rules,
    strategies: &[Box<dyn Strategy>],
    master_seed: u64,
    chunk_idx: u64,
    chunk_rounds: u64,
) -> ChunkResult {
    let num_seats = strategies.len();
    let chunk_seed = derive_chunk_seed(master_seed, chunk_idx);

    // Create shoe RNG from chunk seed.
    let mut shoe_rng = Xoshiro256PlusPlus::seed_from_u64(chunk_seed);

    // Create per-seat RNGs from deterministic derivations.
    let mut seat_rngs: Vec<SeatRng> = (0..num_seats)
        .map(|seat_idx| {
            let seat_seed = splitmix64(chunk_seed.wrapping_add(seat_idx as u64 + 1));
            Xoshiro256PlusPlus::seed_from_u64(seat_seed)
        })
        .collect();

    // Clone strategies for this chunk (each chunk gets independent instances).
    let mut strats: Vec<Box<dyn Strategy>> = strategies.to_vec();

    // Create accumulators.
    let mut accumulators: Vec<SeatAccumulator> =
        (0..num_seats).map(|_| SeatAccumulator::new()).collect();

    // Create table and do initial shuffle.
    let mut table = Table::new(rules.clone());
    table.shuffle_and_burn(&mut shoe_rng, &mut ());

    for _ in 0..chunk_rounds {
        // Check if we need to reshuffle.
        if table.needs_shuffle() {
            table.shuffle_and_burn(&mut shoe_rng, &mut ());
        }

        // Begin round.
        let mut step = table.begin_round(&mut ());

        // Drive the state machine to completion.
        loop {
            match step {
                Step::NeedDecision { seat, view, .. } => {
                    let action = strats[seat].decide(&view, &mut seat_rngs[seat]);
                    step = table.apply(Decision::Play(action), &mut ());
                }
                Step::NeedInsurance { seat, view } => {
                    let take = strats[seat].insurance(&view, &mut seat_rngs[seat]);
                    step = table.apply(Decision::Insurance(take), &mut ());
                }
                Step::NeedEvenMoney { seat, view } => {
                    let take = strats[seat].even_money(&view, &mut seat_rngs[seat]);
                    step = table.apply(Decision::EvenMoney(take), &mut ());
                }
                Step::RoundComplete(result) => {
                    // Accumulate per-seat results.
                    for (seat_idx, seat_result) in result.seats.iter().enumerate() {
                        let acc = &mut accumulators[seat_idx];
                        acc.net.push(seat_result.total_net);
                        acc.total_rounds += 1;
                        acc.total_hands += seat_result.hands.len() as u64;
                        acc.total_wagered += seat_result
                            .hands
                            .iter()
                            .map(|h| h.bet)
                            .sum::<f64>();
                    }
                    break;
                }
            }
        }
    }

    ChunkResult {
        seat_accumulators: accumulators,
    }
}
