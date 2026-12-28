//! No built-in strategy chooses a play that the table does not allow, whatever the
//! rules; a run would stop there. [FR-ENGINE-012]

use bj_sim::resolve::STRATEGIES;
use bj_sim::{run_experiment, ExperimentConfig};
use rand::rngs::StdRng;
use rand::seq::SliceRandom;
use rand::SeedableRng;

/// Rules drawn at random, as an experiment file has them.
fn rules(rng: &mut StdRng) -> String {
    let mut any = |key: &str, values: &[&str]| format!("{key} = {}\n", values.choose(rng).unwrap());
    let mut text = [
        any("decks", &["1", "2", "6"]),
        any("hole_card", &["'us_peek'", "'enhc'"]),
        any("surrender", &["'none'", "'late'", "'early_except_ace'", "'early_all'"]),
        any("double_on", &["'any_two'", "'nine_to_eleven'", "'ten_eleven'"]),
        any("max_split_hands", &["1", "2", "4"]),
    ]
    .concat();
    for key in [
        "dealer_hits_soft_17",
        "even_money_offered",
        "double_after_split",
        "resplit_aces",
        "hit_split_aces",
    ] {
        text += &any(key, &["true", "false"]);
    }
    text
}

#[test]
fn built_in_strategies_only_choose_legal_plays() {
    let mut rng = StdRng::seed_from_u64(12);
    for seed in 0..25 {
        let rules = rules(&mut rng);
        let seat = |(strategy, _): &(&str, _)| {
            let options = match *strategy {
                "noisy" => "base = 'book_card'\nerror_rate = 0.5\n",
                "explore" => "base = 'book_card'\nscope = 'all'\n",
                _ => "",
            };
            format!("[[seats]]\nstrategy = '{strategy}'\n{options}")
        };
        let seats: Vec<String> = STRATEGIES.iter().map(seat).collect();
        // The slow ones sit apart and play a few rounds.
        let is_slow = |seat: &str| seat.contains("oracle") || seat.contains("perfect");
        for (slow, rounds) in [(true, 40), (false, 10_000)] {
            for seats in seats.iter().filter(|s| is_slow(s) == slow).collect::<Vec<_>>().chunks(6) {
                let seats: String = seats.iter().map(|s| s.as_str()).collect();
                let text = format!(
                    "[experiment]\nname = 'legal'\nrounds = {rounds}\nseed = {seed}\n[rules]\n{rules}{seats}"
                );
                let config = ExperimentConfig::from_toml(&text).unwrap_or_else(|e| panic!("{e}\n{text}"));
                if let Err(e) = run_experiment(&config, None) {
                    panic!("{e}\n{text}");
                }
            }
        }
    }
}

/// Under the rules it was trained for, with money that runs short in the middle of a
/// hand, at full tables, and inside wrappers. [FR-STRAT-029] [FR-BET-007]
#[test]
fn a_trained_player_only_chooses_legal_plays() {
    let strategies = concat!(env!("CARGO_MANIFEST_DIR"), "/../../strategies/");
    let player = format!("strategy = '{strategies}trained_6d_s17.json'\n");
    let base = format!("base = '{strategies}trained_6d_s17.json'\n");
    let bets = |fraction| {
        format!("bettor = {{ type = 'trained', model = '{strategies}trained_6d_s17_bets.json', fraction = {fraction} }}\n")
    };
    let seats = [
        player.clone() + &bets("0.5"),
        player.clone() + &bets("20.0"),
        player.clone() + "bettor = 'martingale'\n",
        player.clone() + "bettor = 'spread'\ninsurance = 'always'\n",
        format!("strategy = 'noisy'\n{base}error_rate = 0.3\n"),
        format!("strategy = 'explore'\n{base}scope = 'all'\n"),
        player,
    ];
    for (seed, units) in [1000, 200, 40, 6, 2, 1].into_iter().enumerate() {
        for table in [&seats[..], &seats[..1], &seats[1..2]] {
            let seats: String = table.iter().map(|s| format!("[[seats]]\n{s}")).collect();
            let text = format!(
                "[experiment]\nname = 'legal'\nrounds = 50_000\nseed = {seed}\nchunk_rounds = 5000\n\
                 [rules]\nsurrender = 'late'\n[bankroll]\nunits = {units}\nsession_rounds = 100\n{seats}"
            );
            let config = ExperimentConfig::from_toml(&text).unwrap_or_else(|e| panic!("{e}\n{text}"));
            if let Err(e) = run_experiment(&config, None) {
                panic!("{e}\n{text}");
            }
        }
    }
}
