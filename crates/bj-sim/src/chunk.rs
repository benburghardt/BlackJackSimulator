
use std::cell::Cell;

use bj_core::{Action, Card, Decision, Rules, Step, Table};
use bj_core::event::Outcome;
use bj_core::rules::MAX_SEATS;
use bj_strategy::{catch_look_ahead, check_play, visible_hole_card, OracleContext, Privileges, SeatRng, Strategy};

use crate::aggregator::SeatAccumulator;
use crate::betting::Betting;
use crate::collector::{RoundCollector, RoundStart};
use crate::error::SimError;
use crate::progress::ChunkProgress;
use crate::reference::ReferenceCharts;
use crate::excel_aggregator::{ExcelAccumulator, start_class_index, dealer_up_col, tc_bucket, DECLINED, NUM_ACTIONS};
use crate::rows::compute_start_class;
use crate::seed::{chunk_rngs, derive_chunk_seed};

/// Result of running a single chunk of rounds. [FR-RUN-004]
#[derive(Debug, Clone)]
pub struct ChunkResult {
    /// Rounds dealt. A seat that sat some out has played fewer.
    pub rounds: u64,
    pub seat_accumulators: Vec<SeatAccumulator>,
    /// Per-seat Excel accumulators, present when `excel_summary` was true. [FR-IO-008]
    pub excel_accumulators: Option<Vec<ExcelAccumulator>>,
}

/// Give a seat what its privileges allow before it decides: the dealer's hole
/// card, and for an oracle the table and every seat to look ahead with.
/// [NFR-STRAT-003]
pub(crate) fn wire_privileges(
    table: &Table,
    strats: &mut [Box<dyn Strategy>],
    seat_rngs: &[SeatRng],
    seat: usize,
    hole_card: &mut Option<Card>,
) {
    *hole_card = visible_hole_card(&*strats[seat], table);
    if strats[seat].privileges().contains(Privileges::SHOE_ORDER) {
        let ctx = OracleContext {
            table: table.clone(),
            strategies: strats.to_vec(),
            seat_rngs: seat_rngs.to_vec(),
            my_seat: seat,
        };
        strats[seat].set_oracle_context(ctx);
    }
}

/// The chance a seat had of answering as it did. Only strategies that draw their
/// answers are asked: the others were certain of them. [FR-IO-020]
fn chance(
    table: &Table,
    strats: &mut [Box<dyn Strategy>],
    seat_rngs: &[SeatRng],
    seat: usize,
    ask: impl FnOnce(&mut dyn Strategy) -> f64,
) -> f64 {
    if strats[seat].is_predictable() {
        return 1.0;
    }
    if strats[seat].privileges().contains(Privileges::SHOE_ORDER) {
        // Deciding used up the oracle's context.
        wire_privileges(table, strats, seat_rngs, seat, &mut None);
    }
    ask(&mut *strats[seat])
}

/// Add one sample of (net, initial bets) per seat to every pair of seats.
fn push_pairs(ea: &mut [ExcelAccumulator], samples: impl Iterator<Item = (f64, f64)>) {
    let mut seats = [(0.0, 0.0); MAX_SEATS];
    let mut n = 0;
    for sample in samples {
        seats[n] = sample;
        n += 1;
    }
    for (a, ea) in ea.iter_mut().enumerate() {
        ea.pairs.resize_with(n - a - 1, Default::default);
        for (pair, other) in ea.pairs.iter_mut().zip(&seats[a + 1..n]) {
            pair.push(seats[a], *other);
        }
    }
}

/// Run a single chunk of simulation rounds. [FR-RUN-004]
///
/// Each chunk is fully independent: it creates its own Table, shoe RNG,
/// and per-seat strategy instances + RNGs from the derived chunk seed.
///
/// `betting` is copied, so every chunk starts with the bettors and bankrolls it
/// was given. With a bankroll, sessions that end early make the chunk play fewer
/// than `chunk_rounds` rounds. [NFR-BET-001]
///
/// When `collector` is `Some`, per-hand and per-decision data is recorded
/// for rounds matching the `sample_every` gate. Recording never changes what is
/// played. [FR-IO-004] [NFR-IO-001]
///
/// Panics if a strategy chooses an illegal play. [FR-ENGINE-012]
#[allow(clippy::too_many_arguments)]
pub fn run_chunk(
    rules: &Rules,
    strategies: &[Box<dyn Strategy>],
    betting: &Betting,
    master_seed: u64,
    chunk_idx: u64,
    chunk_rounds: u64,
    collector: Option<&mut RoundCollector>,
    sample_every: u64,
    excel_accumulators: Option<&mut Vec<ExcelAccumulator>>,
    refs: Option<&ReferenceCharts>,
) -> ChunkResult {
    try_run_chunk(
        rules, strategies, betting, master_seed, chunk_idx, chunk_rounds, collector, sample_every,
        excel_accumulators, refs, None,
    )
    .unwrap_or_else(|e| panic!("{e}"))
}

/// [`run_chunk`], stopping with an error at an illegal play. [FR-ENGINE-012]
#[allow(clippy::too_many_arguments)]
pub(crate) fn try_run_chunk(
    rules: &Rules,
    strategies: &[Box<dyn Strategy>],
    betting: &Betting,
    master_seed: u64,
    chunk_idx: u64,
    chunk_rounds: u64,
    collector: Option<&mut RoundCollector>,
    sample_every: u64,
    excel_accumulators: Option<&mut Vec<ExcelAccumulator>>,
    refs: Option<&ReferenceCharts>,
    progress: Option<ChunkProgress>,
) -> Result<ChunkResult, SimError> {
    let round = Cell::new(0);
    let play = || {
        play_chunk(
            rules, strategies, betting, master_seed, chunk_idx, chunk_rounds, collector, sample_every,
            excel_accumulators, refs, progress, &round,
        )
    };
    catch_look_ahead(play).unwrap_or_else(|fault| Err(SimError::illegal_play(fault, chunk_idx, round.get())))
}

/// `round` is the one being played.
#[allow(clippy::too_many_arguments)]
fn play_chunk(
    rules: &Rules,
    strategies: &[Box<dyn Strategy>],
    betting: &Betting,
    master_seed: u64,
    chunk_idx: u64,
    chunk_rounds: u64,
    mut collector: Option<&mut RoundCollector>,
    sample_every: u64,
    mut excel_accumulators: Option<&mut Vec<ExcelAccumulator>>,
    refs: Option<&ReferenceCharts>,
    progress: Option<ChunkProgress>,
    round: &Cell<u64>,
) -> Result<ChunkResult, SimError> {
    let num_seats = strategies.len();
    let chunk_seed = derive_chunk_seed(master_seed, chunk_idx);

    let (mut shoe_rng, mut seat_rngs) = chunk_rngs(chunk_seed, num_seats);

    // Clone strategies for this chunk (each chunk gets independent instances).
    let mut strats: Vec<Box<dyn Strategy>> = strategies.to_vec();

    let mut betting = betting.clone();

    if let Some(ref mut coll) = collector {
        let ids: Vec<String> = strats.iter().map(|s| s.id().to_string()).collect();
        coll.begin_chunk(chunk_seed, &ids, strats.iter().any(|s| s.privileges() != Privileges::NONE));
    }

    // Create accumulators.
    let mut accumulators: Vec<SeatAccumulator> =
        (0..num_seats).map(|_| SeatAccumulator::new()).collect();

    // Create table and do initial shuffle.
    let mut table = Table::new(rules.clone());
    table.shuffle_and_burn(&mut shoe_rng, &mut ());

    let mut shoe_id: u32 = 0;
    let mut shoe_net = vec![0.0; num_seats]; // this shoe so far, per seat

    // Track first-action per (seat, hand) for chart agreement. [FR-IO-009] [FR-IO-018]
    // Only when excel accumulators are active.
    let has_excel = excel_accumulators.is_some();
    let mut first_actions: Vec<Vec<Option<u8>>> = Vec::new(); // [seat][hand_idx]
    let mut book_first_actions: Vec<Vec<Option<u8>>> = Vec::new();
    let mut basic_first_actions: Vec<Vec<Option<u8>>> = Vec::new();
    // Seats that declined early surrender this round. [FR-IO-012]
    let mut declined = [false; MAX_SEATS];

    let mut rounds = 0;
    while betting.scheduled_rounds() < chunk_rounds {
        let round_idx = rounds;
        round.set(round_idx);
        rounds += 1;

        if betting.shuffle_if_due(&mut table, &mut shoe_rng, &mut ()) {
            shoe_id += 1;
        }

        // Capture TC at round start for count_buckets. [FR-IO-013]
        let tc_at_start = if has_excel {
            table.counter().true_count(table.shoe().cards_remaining())
        } else {
            0.0
        };

        // Determine if we're collecting this round. [FR-IO-004]
        let collecting = collector.is_some() && (sample_every <= 1 || round_idx % sample_every == 0);
        if let Some(ref mut coll) = collector {
            if collecting {
                coll.begin_round(RoundStart {
                    round_in_chunk: round_idx as u32,
                    shoe_id,
                    running_count: table.counter().running_count(),
                    true_count: table.counter().true_count(table.shoe().cards_remaining()),
                    cards_remaining: table.shoe().cards_remaining(),
                    session: betting.session_position(),
                    remaining_by_value: *table.shoe().remaining_by_value(),
                    limits: betting.limits(),
                    session_rounds: betting.session_rounds(),
                });
            } else {
                coll.skip_round();
            }
        }

        // Reset per-round first-action tracking for excel.
        if has_excel {
            first_actions.clear();
            first_actions.resize(num_seats, Vec::new());
            book_first_actions.clear();
            book_first_actions.resize(num_seats, Vec::new());
            basic_first_actions.clear();
            basic_first_actions.resize(num_seats, Vec::new());
            declined = [false; MAX_SEATS];
        }

        // Begin round.
        betting.plan_round(&table, &mut strats, &seat_rngs);
        let mut step = betting.begin_round(&mut table, &mut ());
        if collecting {
            if let Some(ref mut coll) = collector {
                coll.set_stakes(betting.stakes());
            }
        }

        // Drive the state machine to completion.
        loop {
            match step {
                Step::NeedDecision { seat, hand_idx, mut view } => {
                    wire_privileges(&table, &mut strats, &seat_rngs, seat, &mut view.hole_card);

                    let action = strats[seat].decide(&view, &mut seat_rngs[seat]);
                    check_play(&*strats[seat], &table, seat, hand_idx, &view, action)
                        .map_err(|play| SimError::illegal_play(play, chunk_idx, round_idx))?;
                    // Declining early surrender plays nothing. [FR-IO-001] [FR-IO-002]
                    let early_offer = table.is_early_surrender_offer();
                    let is_play = action == Action::Surrender || !early_offer;

                    if collecting {
                        if let Some(ref mut coll) = collector {
                            let probability = chance(&table, &mut strats, &seat_rngs, seat, |s| {
                                let p = |s: &mut dyn Strategy, a| s.action_probability(&view, a);
                                match early_offer && action != Action::Surrender {
                                    true => 1.0 - p(s, Action::Surrender),
                                    false => p(s, action),
                                }
                            });
                            coll.record_decision(seat, hand_idx, &view, action, probability, early_offer);
                        }
                    }
                    if has_excel && !is_play {
                        declined[seat] = true;
                    }

                    // Track first action per hand for chart agreement. [FR-IO-009] [FR-IO-018]
                    if has_excel && is_play {
                        while first_actions[seat].len() <= hand_idx {
                            first_actions[seat].push(None);
                            book_first_actions[seat].push(None);
                            basic_first_actions[seat].push(None);
                        }
                        if first_actions[seat][hand_idx].is_none() {
                            let action_code = crate::rows::action_to_u8(action);
                            first_actions[seat][hand_idx] = Some(action_code);

                            if let Some(refs) = refs {
                                book_first_actions[seat][hand_idx] =
                                    Some(crate::rows::action_to_u8(refs.book_action(&view)));
                                basic_first_actions[seat][hand_idx] =
                                    Some(crate::rows::action_to_u8(refs.basic_action(&view)));
                            }
                        }
                    }

                    step = table.apply(Decision::Play(action), &mut ());
                }
                Step::NeedInsurance { seat, mut view } => {
                    wire_privileges(&table, &mut strats, &seat_rngs, seat, &mut view.hole_card);

                    let take = strats[seat].insurance(&view, &mut seat_rngs[seat]);

                    // Track insurance for excel accumulators. [FR-IO-009]
                    if has_excel && take {
                        accumulators[seat].insurance_taken += 1;
                    }

                    if collecting {
                        if let Some(ref mut coll) = collector {
                            let yes = chance(&table, &mut strats, &seat_rngs, seat, |s| {
                                if take { s.insurance_probability(&view) } else { 1.0 - s.insurance_probability(&view) }
                            });
                            coll.record_insurance_decision(seat, &view, take, false, yes);
                        }
                    }

                    step = table.apply(Decision::Insurance(take), &mut ());
                }
                Step::NeedEvenMoney { seat, mut view } => {
                    wire_privileges(&table, &mut strats, &seat_rngs, seat, &mut view.hole_card);

                    let take = strats[seat].even_money(&view, &mut seat_rngs[seat]);

                    if collecting {
                        if let Some(ref mut coll) = collector {
                            let yes = chance(&table, &mut strats, &seat_rngs, seat, |s| {
                                if take { s.even_money_probability(&view) } else { 1.0 - s.even_money_probability(&view) }
                            });
                            coll.record_insurance_decision(seat, &view, take, true, yes);
                        }
                    }

                    step = table.apply(Decision::EvenMoney(take), &mut ());
                }
                Step::RoundComplete(result) => {
                    let session_ended = betting.round_ended(&result);

                    // Record to collector before accumulating.
                    if collecting {
                        if let Some(ref mut coll) = collector {
                            coll.finish_round(&result);
                        }
                    }

                    let dealer_up_value = result.dealer_cards[0].value();
                    let tc_bucket = tc_bucket(tc_at_start);

                    // Which rounds the seats of a pair won together decides how
                    // sure their difference is. [FR-IO-010]
                    if let Some(ref mut ea) = excel_accumulators {
                        if !betting.has_bankroll() {
                            push_pairs(ea, result.seats.iter().map(|s| (s.total_net, s.bet)));
                        } else if session_ended {
                            push_pairs(ea, betting.session_totals());
                        }
                    }

                    // Accumulate per-seat results.
                    for (seat_idx, seat_result) in result.seats.iter().enumerate() {
                        if seat_result.hands.is_empty() {
                            // Out by choice, not ruined. [FR-BET-016]
                            if betting.allows_sitting_out() && betting.stakes()[seat_idx].sits_out_by_choice() {
                                accumulators[seat_idx].rounds_sat_out += 1;
                                if let Some(ref mut ea) = excel_accumulators {
                                    *ea[seat_idx].count_sat_out.entry(tc_bucket).or_default() += 1;
                                }
                            }
                            continue;
                        }
                        let acc = &mut accumulators[seat_idx];
                        acc.net.push(seat_result.total_net);
                        acc.per_bet.push(seat_result.total_net, seat_result.bet);
                        shoe_net[seat_idx] += seat_result.total_net;
                        acc.total_rounds += 1;
                        acc.total_hands += seat_result.hands.len() as u64;
                        acc.total_wagered += seat_result
                            .hands
                            .iter()
                            .map(|h| h.bet)
                            .sum::<f64>();

                        // Excel-gated accumulation. [FR-IO-008] [NFR-IO-002]
                        if let Some(ref mut ea) = excel_accumulators {
                            let d_col = dealer_up_col(dealer_up_value);

                            // Insurance win tracking.
                            if seat_result.insured && seat_result.insurance_net > 0.0 {
                                acc.insurance_won += 1;
                            }

                            // Count bucket accumulation. [FR-IO-013]
                            ea[seat_idx]
                                .count_buckets
                                .entry(tc_bucket)
                                .or_insert_with(crate::aggregator::WelfordAccumulator::new)
                                .push(seat_result.total_net / seat_result.bet);
                            ea[seat_idx].count_bets.entry(tc_bucket).or_default().push(seat_result.bet);

                            for (h, hand_result) in seat_result.hands.iter().enumerate() {
                                // Outcome counters. [FR-IO-009]
                                match hand_result.outcome {
                                    Outcome::Win => acc.wins += 1,
                                    Outcome::Loss => acc.losses += 1,
                                    Outcome::Push => acc.pushes += 1,
                                    Outcome::BlackjackWin => acc.blackjacks += 1,
                                    Outcome::Bust => acc.busts += 1,
                                    Outcome::Surrender => acc.surrenders += 1,
                                    Outcome::DealerBlackjackLoss => acc.dealer_bj_losses += 1,
                                }

                                if hand_result.doubled {
                                    acc.doubles += 1;
                                }
                                if hand_result.is_split_hand {
                                    acc.splits += 1;
                                }

                                // Book agreement tracking. [FR-IO-009]
                                if let Some(fa) = first_actions.get(seat_idx).and_then(|v| v.get(h)).copied().flatten() {
                                    if let Some(ba) = book_first_actions.get(seat_idx).and_then(|v| v.get(h)).copied().flatten() {
                                        acc.book_comparisons += 1;
                                        if fa == ba {
                                            acc.book_agreements += 1;
                                        }
                                    }
                                    // [FR-IO-018]
                                    if let Some(ba) = basic_first_actions.get(seat_idx).and_then(|v| v.get(h)).copied().flatten() {
                                        acc.basic_comparisons += 1;
                                        if fa == ba {
                                            acc.basic_agreements += 1;
                                        }
                                    }
                                }

                                // Situation accumulation (start_class × dealer_up). [FR-IO-011]
                                // One sample per seat and round, on the original hand: a
                                // split's result is the total of the hands it made.
                                if h > 0 {
                                    continue;
                                }
                                let situation_net =
                                    seat_result.hands.iter().map(|h| h.net).sum::<f64>() / seat_result.bet;
                                let p_cards: Vec<u8> = hand_result.cards.iter().map(|c| c.value()).collect();
                                let p_card1 = p_cards.first().copied().unwrap_or(0);
                                let p_card2 = if p_cards.len() >= 2 { p_cards[1] } else { 0 };

                                let (sc_best, sc_soft, sc_pair) = if p_cards.len() >= 2 {
                                    let ht: u8 = p_card1 + p_card2;
                                    let sc_has_ace = p_card1 == 1 || p_card2 == 1;
                                    let sc_best = if sc_has_ace && ht + 10 <= 21 { ht + 10 } else { ht };
                                    let sc_soft = sc_has_ace && ht + 10 <= 21;
                                    let sc_pair = p_card1 == p_card2;
                                    (sc_best, sc_soft, sc_pair)
                                } else {
                                    (p_card1, false, false)
                                };

                                let start_class = compute_start_class(
                                    p_card1,
                                    p_card2,
                                    sc_best,
                                    sc_soft,
                                    sc_pair,
                                    hand_result.is_blackjack,
                                    hand_result.is_split_hand,
                                );

                                if let Some(class_idx) = start_class_index(&start_class) {
                                    ea[seat_idx].situation_net[class_idx][d_col]
                                        .push(situation_net);

                                    // The action EVs of explore seats. [FR-IO-012]
                                    if let Some(ref mut aev) = ea[seat_idx].action_ev {
                                        if declined[seat_idx] {
                                            aev[class_idx][d_col][DECLINED].push(situation_net);
                                        }
                                        if let Some(fa) = first_actions
                                            .get(seat_idx)
                                            .and_then(|v| v.get(h))
                                            .copied()
                                            .flatten()
                                        {
                                            if (fa as usize) < NUM_ACTIONS {
                                                aev[class_idx][d_col][fa as usize]
                                                    .push(situation_net);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if session_ended {
                        betting.record_session(&mut accumulators);
                    }
                    break;
                }
            }
        }

        // With a bankroll only seats that were not ruined finish a shoe, so the
        // finished ones would show a gain in a losing game. [FR-STRAT-025]
        if table.needs_shuffle() && !betting.has_bankroll() {
            for (acc, net) in accumulators.iter_mut().zip(&mut shoe_net) {
                acc.shoe_net.push(std::mem::take(net));
            }
        }

        // [FR-RUN-020]
        if let Some(progress) = progress {
            progress.set(betting.scheduled_rounds());
        }
    }

    Ok(ChunkResult {
        rounds,
        seat_accumulators: accumulators,
        excel_accumulators: None, // Accumulators are owned by the caller (runner)
    })
}
