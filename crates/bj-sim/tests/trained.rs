//! Trained model files: loading, playing and recording them. [FR-STRAT-028]
//! [FR-STRAT-029] [FR-STRAT-030]

use std::path::{Path, PathBuf};

use bj_core::{Card, DecisionView, Hand, InsuranceView, Rules};
use bj_core::action::{Action, AllowedActions};
use bj_sim::model_file::load_model;
use bj_sim::resolve::resolve_strategy;
use bj_sim::resolved::strategy_files;
use bj_sim::{run_experiment, ExperimentConfig, Manifest, Player, RunReplay};
use bj_strategy::{SeatRng, Strategy};
use rand::SeedableRng;
use serde_json::{json, Value};

const SHIPPED: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../strategies/trained_6d_s17.json");

/// A folder of its own for each test, removed at the end.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("bjsim-trained-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Folder(dir)
    }

    fn write(&self, name: &str, model: &Value) -> String {
        self.write_text(name, &model.to_string())
    }

    fn write_text(&self, name: &str, text: &str) -> String {
        let path = self.0.join(name);
        std::fs::write(&path, text).unwrap();
        path.to_str().unwrap().replace('\\', "/")
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Weights of a value that is the same whatever is unseen, plus `per_ace` times
/// the first input: ten times the share of aces above a fresh shoe's.
fn weights(constant: f64, per_ace: f64) -> Value {
    let mut w = vec![0.0; 66];
    (w[0], w[1]) = (constant, per_ace);
    json!(w)
}

/// A model that hits below 17, doubles 11, splits eights and insures when aces are
/// scarce.
fn model() -> Value {
    let mut hands = Vec::new();
    for (soft, totals) in [(false, 4..=21), (true, 12..=21)] {
        for total in totals {
            for up in 1..=10 {
                let stand = if total >= 17 { 0.5 } else { -0.4 };
                let double = if total == 11 { 0.3 } else { -1.0 };
                hands.push(json!({
                    "total": total, "soft": soft, "up": up,
                    "hit": weights(0.0, 0.0), "stand": weights(stand, 0.0), "double": weights(double, 0.0),
                }));
            }
        }
    }
    let splits: Vec<Value> = (1..=10)
        .flat_map(|pair| (1..=10).map(move |up| (pair, up)))
        .map(|(pair, up)| json!({ "pair": pair, "up": up, "split": weights(if pair == 8 { 1.0 } else { -1.0 }, 0.0) }))
        .collect();
    json!({
        "format": "bjsim-player", "format_version": 1, "feature_version": 1,
        "name": "toy", "rules": Rules::default(), "min_unseen": 60,
        "insurance": weights(0.0, -1.0), "hands": hands, "splits": splits, "training": {},
    })
}

fn config(strategy: &str, extra: &str) -> ExperimentConfig {
    ExperimentConfig::from_toml(&experiment(strategy, extra)).unwrap()
}

fn experiment(strategy: &str, extra: &str) -> String {
    format!(
        "[experiment]\nname = 't'\nrounds = 400\nseed = 5\nchunk_rounds = 50\n{extra}\n[[seats]]\nstrategy = '{strategy}'\n"
    )
}

fn load(strategy: &str, extra: &str) -> Result<Box<dyn Strategy>, String> {
    let config = config(strategy, extra);
    resolve_strategy(&config.seats[0], &config.rules).map_err(|e| e.to_string())
}

/// A fresh shoe less the cards shown.
fn unseen(cards: &[u8]) -> [u16; 11] {
    let mut counts = [24; 11];
    (counts[0], counts[10]) = (0, 96);
    cards.iter().for_each(|&c| counts[c as usize] -= 1);
    counts
}

fn view(cards: &[u8], up: u8, allowed: u8, remaining_by_value: [u16; 11]) -> DecisionView {
    let mut hand = Hand::new();
    cards.iter().for_each(|&c| hand.push(Card::new(c - 1)));
    DecisionView {
        cards: cards.iter().map(|&c| Card::new(c - 1)).collect(),
        best_total: hand.best_total(),
        hard_total: hand.hard_total(),
        is_soft: hand.is_soft(),
        is_pair: hand.is_pair(),
        num_cards: cards.len(),
        is_split_hand: false,
        split_depth: 0,
        num_hands: 1,
        extra_bets: f64::INFINITY,
        dealer_up: Card::new(up - 1),
        allowed: AllowedActions::new(allowed),
        cards_remaining: remaining_by_value.iter().map(|&n| n as usize).sum(),
        remaining_by_value,
        running_count: 0,
        true_count: 0.0,
        hole_card: None,
    }
}

const ANY_TWO: u8 = AllowedActions::HIT | AllowedActions::STAND | AllowedActions::DOUBLE;
const PAIR: u8 = ANY_TWO | AllowedActions::SPLIT;

fn play(strategy: &mut dyn Strategy, cards: &[u8], up: u8, allowed: u8) -> Action {
    let shown = [cards, &[up]].concat();
    strategy.decide(&view(cards, up, allowed, unseen(&shown)), &mut SeatRng::seed_from_u64(0))
}

#[test]
fn plays_the_legal_action_with_the_highest_value() {
    let dir = Folder::new("plays");
    let mut toy = load(&dir.write("toy.json", &model()), "").unwrap();
    assert_eq!(toy.id(), "toy");
    assert_eq!(play(&mut *toy, &[10, 6], 5, ANY_TWO), Action::Hit); // basic strategy stands
    assert_eq!(play(&mut *toy, &[10, 7], 5, ANY_TWO), Action::Stand);
    assert_eq!(play(&mut *toy, &[5, 6], 5, ANY_TWO), Action::Double);
    assert_eq!(play(&mut *toy, &[5, 6], 5, AllowedActions::HIT | AllowedActions::STAND), Action::Hit);
    assert_eq!(play(&mut *toy, &[8, 8], 5, PAIR), Action::Split);
    assert_eq!(play(&mut *toy, &[8, 8], 5, ANY_TWO), Action::Hit);
    // Giving up half a bet beats nothing the model has below that.
    let mut poor = model();
    for hand in poor["hands"].as_array_mut().unwrap() {
        for action in ["hit", "stand", "double"] {
            hand[action] = weights(-0.6, 0.0);
        }
    }
    let mut poor = load(&dir.write("poor.json", &poor), "[rules]\nsurrender = 'none'").unwrap();
    assert_eq!(play(&mut *poor, &[10, 6], 5, ANY_TWO | AllowedActions::SURRENDER), Action::Surrender);
    // Ties: standing first.
    assert_eq!(play(&mut *poor, &[10, 6], 5, ANY_TWO), Action::Stand);
}

#[test]
fn insures_when_the_model_values_it_and_the_seat_leaves_it_the_choice() {
    let dir = Folder::new("insurance");
    let file = dir.write("toy.json", &model());
    let offer = |aces: u16| {
        let mut remaining_by_value = unseen(&[10, 5, 1]);
        remaining_by_value[1] = aces;
        InsuranceView {
            cards: [Card::new(9), Card::new(4)].into_iter().collect(),
            best_total: 15,
            is_blackjack: false,
            dealer_up: Card::new(0),
            cards_remaining: 309,
            remaining_by_value,
            running_count: 0,
            true_count: 0.0,
            hole_card: None,
        }
    };
    let rng = &mut SeatRng::seed_from_u64(0);
    let mut toy = load(&file, "").unwrap();
    assert!(toy.insurance(&offer(10), rng) && !toy.insurance(&offer(40), rng));
    // At 3:2, insuring a blackjack and taking even money are the same bet.
    assert!(toy.even_money(&offer(10), rng) && !toy.even_money(&offer(40), rng));
    // At 6:5 even money is worth it from a chance of 1 in 6 on: insurance at -0.25.
    let mut short = model();
    short["rules"]["blackjack_payout"] = json!(1.2);
    let short_pay = |value: f64, name: &str| {
        let mut model = short.clone();
        model["insurance"] = weights(value, 0.0);
        load(&dir.write(name, &model), "[rules]\nblackjack_payout = 1.2").unwrap()
    };
    assert!(short_pay(-0.24, "above.json").even_money(&offer(24), rng));
    assert!(!short_pay(-0.26, "below.json").even_money(&offer(24), rng));
    let config = ExperimentConfig::from_toml(&(experiment(&file, "") + "insurance = 'never'\n")).unwrap();
    let mut never = resolve_strategy(&config.seats[0], &config.rules).unwrap();
    assert!(!never.insurance(&offer(10), rng));
    assert_eq!(never.model().unwrap().name, "toy");
}

#[test]
fn basic_strategy_plays_what_the_model_does_not_know() {
    let dir = Folder::new("fallback");
    let mut partial = model();
    // Hard 16 against a five has no value for doubling.
    for hand in partial["hands"].as_array_mut().unwrap() {
        if hand["total"] == 16 && hand["soft"] == false && hand["up"] == 5 {
            hand["double"] = Value::Null;
        }
    }
    let mut toy = load(&dir.write("partial.json", &partial), "").unwrap();
    assert_eq!(play(&mut *toy, &[10, 6], 5, ANY_TWO), Action::Stand);
    // Where doubling is not legal, everything that is has a value.
    assert_eq!(play(&mut *toy, &[10, 4, 2], 5, AllowedActions::HIT | AllowedActions::STAND), Action::Hit);
    // With fewer unseen cards than in training, whatever the hand.
    let mut few = [6; 11];
    few[0] = 0;
    let rng = &mut SeatRng::seed_from_u64(0);
    assert_eq!(few.iter().sum::<u16>(), 60);
    assert_eq!(toy.decide(&view(&[10, 6], 6, ANY_TWO, few), rng), Action::Hit);
    few[3] -= 1;
    assert_eq!(toy.decide(&view(&[10, 6], 6, ANY_TWO, few), rng), Action::Stand);
}

/// [FR-STRAT-028]
#[test]
fn a_bad_file_is_refused_with_what_is_wrong() {
    let dir = Folder::new("bad");
    let good = model();
    assert!(load_model(&dir.write("good.json", &good)).is_ok());
    let set = |path: &str, value: Value| {
        let mut bad = good.clone();
        *bad.pointer_mut(path).unwrap() = value;
        bad.to_string()
    };
    let without = |parent: &str, key: &str| {
        let mut bad = good.clone();
        bad.pointer_mut(parent).unwrap().as_object_mut().unwrap().remove(key).unwrap();
        bad.to_string()
    };
    let added = |parent: &str, key: &str| {
        let mut bad = good.clone();
        bad.pointer_mut(parent).unwrap()[key] = json!(1);
        bad.to_string()
    };
    let shorter = |list: &str| {
        let mut bad = good.clone();
        bad.pointer_mut(list).unwrap().as_array_mut().unwrap().pop();
        bad.to_string()
    };
    let first_weight = |text: &str| good.to_string().replacen("\"insurance\":[0.0", &format!("\"insurance\":[{text}"), 1);
    let cases = [
        ("not JSON".to_string(), "not a trained model"),
        ("{}".into(), "missing field `format`"),
        (set("/format", json!("other")), "format is \"other\""),
        (set("/format_version", json!(2)), "format_version is 2, but this version of bjsim reads only 1"),
        (set("/feature_version", json!(0)), "feature_version is 0"),
        (added("", "surprise"), "unknown field `surprise`"),
        (added("/hands/3", "split"), "unknown field `split`"),
        (added("/rules", "jokers"), "unknown field `jokers`"),
        (without("", "insurance"), "missing field `insurance`"),
        (without("", "min_unseen"), "missing field `min_unseen`"),
        (without("", "training"), "missing field `training`"),
        (without("/rules", "decks"), "missing field `decks`"),
        (without("/hands/3", "double"), "missing field `double`"),
        (without("/splits/3", "split"), "missing field `split`"),
        (set("/rules/decks", json!(9)), "decks must be 1–8"),
        (set("/rules/surrender", json!("early_all")), "early surrender"),
        (set("/min_unseen", json!(0)), "min_unseen must be at least 1"),
        (set("/min_unseen", json!(313)), "min_unseen is 313, but a full shoe has 312 cards"),
        (set("/name", json!("")), "name must be"),
        (set("/name", json!("My model")), "name must be"),
        (set("/hands/0/up", json!(2)), "hard 4 against 2 is given twice"),
        (set("/hands/0/up", json!(11)), "there is no hard 4 against 11"),
        (set("/hands/0/up", json!(0)), "there is no hard 4 against 0"),
        (set("/hands/0/total", json!(3)), "there is no hard 3 against 1"),
        (set("/hands/0/total", json!(22)), "there is no hard 22 against 1"),
        (set("/hands/0/soft", json!(true)), "there is no soft 4 against 1"),
        (shorter("/hands"), "hands: 1 of the 280 entries are missing"),
        (set("/splits/0/pair", json!(2)), "pair of 2 against 1 is given twice"),
        (set("/splits/0/pair", json!(0)), "there is no pair of 0 against 1"),
        (shorter("/splits"), "splits: 1 of the 100 entries are missing"),
        (shorter("/hands/0/hit"), "hard 4 against 1, hit: expected 66 weights, got 65"),
        (shorter("/insurance"), "insurance: expected 66 weights, got 65"),
        (set("/hands/0/hit/7", Value::Null), "invalid type: null"),
        (first_weight("NaN"), "expected value"),
        (first_weight("1e999"), "number out of range"),
        (first_weight("-1e300"), "is not a usable weight"),
    ];
    for (text, expected) in cases {
        let file = dir.write_text("bad.json", &text);
        let error = load(&file, "").err().unwrap_or_else(|| panic!("accepted: {expected}"));
        assert!(error.contains(expected) && error.contains(&file), "{expected}: {error}");
    }
    let error = load("nowhere.json", "").err().unwrap();
    assert!(error.contains("nowhere.json") && error.contains("cannot read"), "{error}");
    let named = dir.write_text("named.json", &set("/name", json!("perfect_counter")));
    assert!(load(&named, "").err().unwrap().contains("built-in"));
}

#[test]
fn a_table_with_other_rules_is_refused_by_name() {
    let dir = Folder::new("rules");
    let file = dir.write("toy.json", &model());
    let error = load(&file, "[rules]\ndecks = 8\nsurrender = 'late'").err().unwrap();
    for part in [file.as_str(), "decks = 6, not 8", "surrender = \"none\", not \"late\""] {
        assert!(error.contains(part), "{part}: {error}");
    }
    assert!(!error.contains("penetration"), "{error}");
    for rule in [
        "dealer_hits_soft_17 = true",
        "blackjack_payout = 1.2",
        "penetration = 0.8",
        "burn_cards = 2",
        "hole_card = 'enhc'",
        "insurance_offered = false",
        "even_money_offered = true",
        "double_on = 'ten_eleven'",
        "double_after_split = false",
        "max_split_hands = 2",
        "resplit_aces = true",
        "hit_split_aces = true",
        "dealer_plays_if_all_resolved = true",
    ] {
        let name = rule.split(' ').next().unwrap();
        let error = load(&file, &format!("[rules]\n{rule}")).err().unwrap_or_else(|| panic!("accepted {rule}"));
        assert!(error.contains(name), "{rule}: {error}");
    }
    // The number of seats is no obstacle, and neither is a base's place.
    let text = experiment(&file, "") + "[[seats]]\nstrategy = 'noisy'\nbase = '" + &file + "'\nerror_rate = 0.1\n";
    let table = ExperimentConfig::from_toml(&text).unwrap();
    assert_eq!(bj_sim::resolve::resolve_seats(&table).unwrap().len(), 2);
}

/// [NFR-RUN-002]
#[test]
fn results_do_not_depend_on_threads() {
    let run = |threads| {
        let config = config(SHIPPED, &format!("threads = {threads}\n[rules]\nsurrender = 'late'"));
        run_experiment(&config, None).unwrap()
    };
    let (one, four) = (run(1), run(4));
    let (a, b) = (&one.seat_accumulators[0], &four.seat_accumulators[0]);
    assert_eq!((a.net.mean, a.net.m2, a.total_hands), (b.net.mean, b.net.m2, b.total_hands));
    assert_eq!(one.strategy_ids, ["trained_6d_s17"]);
}

fn manifest(experiment: &str) -> Manifest {
    let config = ExperimentConfig::from_toml(experiment).unwrap();
    let result = run_experiment(&config, None).unwrap();
    let now = chrono::Utc::now();
    let mut manifest = Manifest::build(&config, &result, now, now, 1, experiment.into());
    manifest.resolved_config = Some(config.resolved().unwrap());
    manifest.strategy_files = strategy_files(&config.seats).unwrap();
    manifest
}

/// [FR-STRAT-030]
#[test]
fn a_run_names_its_model_and_replays_only_with_it() {
    let dir = Folder::new("replay");
    let file = dir.write("toy.json", &model());
    let seats = |file: &str| {
        experiment(file, "")
            + &format!(
                "[[seats]]\nstrategy = 'noisy'\nerror_rate = 0.1\nbase = 'explore'\nbase_params = {{ base = '{file}' }}\n\
                 [[seats]]\nstrategy = 'book_card'\n"
            )
    };
    let run = manifest(&seats(&file));
    let [recorded] = &run.strategy_files[..] else { panic!("one file, though two seats use it") };
    let recorded = recorded.clone();
    assert_eq!((&recorded.path, recorded.sha256.len()), (&file, 64));
    assert_eq!(run.seats[0].strategy_id, "toy");
    assert!(manifest(&experiment("book_card", "")).strategy_files.is_empty());

    // The viewer finds a relative path from the folders it is given.
    let relative = run.to_json().replace(&file, "toy.json");
    let folders = [PathBuf::from("nowhere"), dir.0.clone()];
    let player = |name: &str, text: &str| Player::open_with_charts_in(name, text, &folders);
    let mut shown = player("manifest.json", &relative).unwrap();
    shown.step(200).unwrap();
    assert_eq!(Path::new(shown.seats()[0].chart_file.as_ref().unwrap()), dir.0.join("toy.json"));
    assert_eq!(shown.seats()[0].strategy, "toy.json");
    player("live.toml", &seats("toy.json")).unwrap().step(200).unwrap();
    let missing = player("live.toml", &seats("gone.json")).err().unwrap();
    assert!(matches!(&missing, bj_sim::SimError::ChartNotFound { .. }), "{missing}");
    assert!(missing.to_string().contains("model file gone.json"), "{missing}");

    assert!(RunReplay::from_manifest(&run.to_json()).unwrap().next_event().unwrap().is_some());
    let mut other = model();
    other["min_unseen"] = json!(61);
    dir.write("toy.json", &other);
    let refused = [
        RunReplay::from_manifest(&run.to_json()).err().unwrap(),
        player("manifest.json", &run.to_json()).err().unwrap(),
        player("manifest.json", &relative).err().unwrap(),
    ];
    for error in refused.map(|e| e.to_string()) {
        assert!(error.contains("toy.json has changed") && error.contains(&recorded.sha256), "{error}");
    }
}

/// [FR-IO-012]
#[test]
fn first_plays_over_a_model_are_ranked_only_if_it_plays_on_well() {
    use bj_sim::{FirstPlays, ReferenceCharts};
    let dir = Folder::new("explore");
    let rules = Rules { surrender: bj_core::rules::SurrenderRule::Late, ..Rules::default() };
    let mut toy = model(); // hits stiff hands against a six
    toy["rules"] = json!(rules);
    let refs = ReferenceCharts::for_rules(&rules);
    for (file, ranked) in [(SHIPPED.to_string(), true), (dir.write("toy.json", &toy), false)] {
        let text = experiment("explore", "") + &format!("base = '{file}'\n");
        let seat = ExperimentConfig::from_toml(&text).unwrap().seats.remove(0);
        let strategy = resolve_strategy(&seat, &rules).unwrap();
        let plays = FirstPlays::new(&seat, &*strategy, &rules, &refs).unwrap();
        assert_eq!(plays.unranked().is_none(), ranked, "{file}: {:?}", plays.unranked());
    }
}

/// The model sees the unseen cards, not which of them is the hole card.
#[test]
fn asks_for_no_privileges() {
    let dir = Folder::new("privileges");
    let toy = load(&dir.write("toy.json", &model()), "").unwrap();
    assert_eq!(toy.privileges(), bj_strategy::Privileges::NONE);
    assert!(toy.is_predictable() && !toy.needs_predictable_table());
}
