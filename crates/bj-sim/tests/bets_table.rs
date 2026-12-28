//! The bets table: what each seat knew when it bet. [FR-IO-030]

use std::collections::BTreeMap;

use bj_sim::chunk::run_chunk;
use bj_sim::resolve::resolve_seats;
use bj_sim::{BetRow, Betting, ExperimentConfig, ReferenceCharts, RoundCollector};

const SEATS: &str = "[[seats]]\nstrategy = 'noisy'\nbase = 'book_card'\nerror_rate = 0.3\nbettor = 'spread'\ninsurance = 'always'\n\
                     [[seats]]\nstrategy = 'dealer_mimic'\nbettor = { type = 'flat', units = 4 }\n";

fn config(tables: &str, output: &str) -> Result<ExperimentConfig, String> {
    ExperimentConfig::from_toml(&format!(
        "[experiment]\nname = 'bets'\nrounds = 4000\nseed = 8\nchunk_rounds = 4000\n{tables}\n[output]\n{output}\n{SEATS}"
    ))
    .map_err(|e| e.to_string())
}

fn collect(config: &ExperimentConfig, sample_every: u64, prepare: impl FnOnce(RoundCollector) -> RoundCollector) -> RoundCollector {
    let refs = ReferenceCharts::for_rules(&config.rules);
    let mut collector = prepare(RoundCollector::new(0, refs, config.rules.shoe_size()));
    let (seats, betting) = (resolve_seats(config).unwrap(), Betting::from_config(config).unwrap());
    run_chunk(
        &config.rules, &seats, &betting, config.seed, 0, config.rounds, Some(&mut collector), sample_every, None, None,
    );
    collector
}

fn text(rows: &[BetRow]) -> String {
    format!("{rows:?}")
}

#[test]
fn each_bet_has_one_row_that_agrees_with_its_hands() {
    let bankroll = "[betting]\nmin_bet = 2\nmax_bet = 9\n[bankroll]\nunits = 60\nsession_rounds = 100";
    for tables in [bankroll, ""] {
        let config = config(tables, "").unwrap();
        let rows = collect(&config, 1, |c| c.with_bets(None));
        let mut hands: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for h in &rows.hand_rows {
            hands.entry((h.round_in_chunk, h.seat)).or_default().push(h);
        }
        // Rounds a ruined seat sat out are missing from both.
        let keys: Vec<_> = rows.bet_rows.iter().map(|b| (b.round_in_chunk, b.seat)).collect();
        assert_eq!(keys, hands.keys().copied().collect::<Vec<_>>());
        let decided = rows.decision_rows.iter().map(|d| (d.round_in_chunk, d.seat)).collect::<std::collections::BTreeSet<_>>();
        assert!(decided.len() < keys.len(), "rounds without a decision have a row too");

        let mut ruined = 0;
        for (b, hands) in rows.bet_rows.iter().zip(hands.values()) {
            let h = hands[0];
            assert_eq!(
                (b.shoe_id, b.session_in_chunk, b.round_in_session, b.fold, &b.strategy_id, b.initial_bet, b.bankroll_start),
                (h.shoe_id, h.session_in_chunk, h.round_in_session, h.fold, &h.strategy_id, h.initial_bet, h.bankroll_start)
            );
            assert_eq!(
                (b.rc_start, b.tc_start, b.cards_remaining_start, b.penetration_start, b.seats_active),
                (h.rc_start, h.tc_start, h.cards_remaining_start, h.penetration_start, h.seats_active)
            );
            let net: f32 = hands.iter().map(|h| h.net + h.insurance_net).sum();
            assert!((b.net - net).abs() < 1e-3);
            assert_eq!(b.rounds_left, b.round_in_session.map(|r| 100 - r));
            assert_eq!((b.min_bet, b.max_bet), if tables.is_empty() { (1, 12) } else { (2, 9) });
            // The burned card was not seen, though it is not in the shoe either.
            let unseen: u16 = b.remaining_by_rank.iter().sum();
            assert_eq!(unseen, b.cards_remaining_start + 1);
            assert_eq!(b.round_ev, None);
            ruined += b.bankroll_start.is_some_and(|money| money + (net as f64) < 2.0) as u32;
        }
        assert_eq!(ruined > 10, !tables.is_empty(), "{ruined}");
    }
}

#[test]
fn the_other_tables_do_not_change_it_and_it_changes_nothing() {
    let config = config("[rules]\nsurrender = 'late'", "").unwrap();
    let without = collect(&config, 1, |c| c);
    let with = collect(&config, 1, |c| c.with_bets(None));
    assert!(without.bet_rows.is_empty());
    assert_eq!(format!("{:?}", without.decision_rows), format!("{:?}", with.decision_rows));
    assert_eq!(format!("{:?}", without.hand_rows), format!("{:?}", with.hand_rows));
    let alone = collect(&config, 1, |c| c.with_bets(None).without_decisions());
    assert_eq!(text(&alone.bet_rows), text(&with.bet_rows));
    assert!(alone.decision_rows.is_empty() && alone.hand_rows.is_empty());

    // Valued rounds are the same rounds, and every seat has the same value.
    let valued = collect(&config, 1000, |c| c.with_bets(Some(&config.rules)).without_decisions());
    assert_eq!(valued.bet_rows.len(), 8);
    for pair in valued.bet_rows.chunks(2) {
        assert_eq!(pair[0].round_ev, pair[1].round_ev);
        assert!(pair[0].round_ev.unwrap().abs() < 0.2);
    }
    let blank: Vec<_> = valued.bet_rows.into_iter().map(|b| BetRow { round_ev: None, ..b }).collect();
    let every: Vec<_> = with.bet_rows.into_iter().filter(|b| b.round_in_chunk % 1000 == 0).collect();
    assert_eq!(text(&blank), text(&every));
}

/// The messages name the setting and the rule in its way. [FR-IO-030]
#[test]
fn round_values_need_the_table_and_rules_that_allow_them() {
    for (tables, output, why) in [
        ("", "round_ev = true", "needs `bets`"),
        ("[rules]\nhole_card = 'enhc'", "bets = 'csv'\nround_ev = true",
         "output: round_ev needs hole_card = \"us_peek\", but the rules have hole_card = \"enhc\""),
        ("[rules]\nsurrender = 'early_all'", "bets = 'csv'\nround_ev = true",
         "output: round_ev cannot be used with surrender = \"early_all\"; use \"late\" or \"none\""),
        ("[rules]\nsurrender = 'early_except_ace'", "bets = 'csv'\nround_ev = true",
         "output: round_ev cannot be used with surrender = \"early_except_ace\"; use \"late\" or \"none\""),
        ("", "bets = 'yes'", "expected parquet/csv/both/none"),
    ] {
        let error = config(tables, output).unwrap_err();
        assert!(error.contains(why), "{error}");
    }
    assert!(config("[rules]\nhole_card = 'enhc'", "bets = 'csv'").unwrap().output.wants_output());
}

/// The value is what the round is worth to a player that plays nearly as well as
/// the perfect counter: their mean results agree. Slow.
#[test]
#[ignore]
fn values_agree_with_results() {
    let model = concat!(env!("CARGO_MANIFEST_DIR"), "/../../strategies/trained_6d_s17.json");
    // Every round starts from the same shoe, rich or poor in high cards.
    use bj_core::{Shoe, Table};
    use rand::{seq::SliceRandom, SeedableRng};
    let rules = bj_core::Rules { surrender: bj_core::rules::SurrenderRule::Late, ..Default::default() };
    let seat = bj_sim::config::SeatConfig { strategy: model.into(), params: Default::default() };
    for (seed, missing) in [(1, 1..=6u8), (2, 9..=10u8)] {
        let mut cards: Vec<_> = (0..13u8).flat_map(|rank| {
            let card = bj_core::Card::new(rank);
            std::iter::repeat_n(card, if missing.contains(&card.value()) { 4 } else { 12 })
        }).collect();
        let mut unseen = [0; 11];
        cards.iter().for_each(|c| unseen[c.value() as usize] += 1);
        let value = bj_strategy::RoundEv::new(&rules).unwrap().value(&unseen);

        let mut rng = bj_strategy::SeatRng::seed_from_u64(seed);
        let mut player = bj_sim::resolve::resolve_strategy(&seat, &rules).unwrap();
        let mut net = bj_sim::aggregator::WelfordAccumulator::new();
        for _ in 0..4_000_000 {
            cards.shuffle(&mut rng);
            let mut table = Table::with_shoe(rules.clone(), Shoe::from_order(cards.clone()));
            let mut step = table.begin_round(&mut ());
            let result = loop {
                step = match step {
                    bj_core::Step::NeedDecision { ref view, .. } => {
                        let action = player.decide(view, &mut rng);
                        table.apply(bj_core::Decision::Play(action), &mut ())
                    }
                    bj_core::Step::NeedInsurance { ref view, .. } => {
                        let take = player.insurance(view, &mut rng);
                        table.apply(bj_core::Decision::Insurance(take), &mut ())
                    }
                    bj_core::Step::NeedEvenMoney { .. } => unreachable!(),
                    bj_core::Step::RoundComplete(result) => break result,
                };
            };
            net.push(result.seats[0].total_net);
        }
        let error = net.std_dev() / (net.count as f64).sqrt();
        println!("value {value:.5}, results {:.5} ± {error:.5}", net.mean);
        assert!((net.mean - value).abs() < 4.0 * error + 0.0005, "value {value}, results {} ± {error}", net.mean);
    }
}
