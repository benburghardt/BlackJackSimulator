use super::*;
use bj_core::card::Card;
use bj_core::rules::DoubleOn;
use bj_core::{Decision, Step, Table};

fn six_decks_without(cards: &[u8]) -> Counts {
    let mut counts = [24; NUM_VALUES];
    counts[0] = 0;
    counts[10] = 96;
    for &v in cards {
        counts[v as usize] -= 1;
    }
    counts
}

fn view(cards: &[u8], up: u8, counts: Counts, num_hands: u8, allowed: u8) -> DecisionView {
    let hard: u8 = cards.iter().sum();
    let ace = cards.contains(&1);
    // Rank codes for the values 1..=10 are 0..=9.
    DecisionView {
        cards: cards.iter().map(|v| Card::new(v - 1)).collect(),
        best_total: best_total(hard, ace),
        hard_total: hard,
        is_soft: ace && hard <= 11,
        is_pair: cards.len() == 2 && cards[0] == cards[1],
        num_cards: cards.len(),
        is_split_hand: num_hands > 1,
        split_depth: num_hands - 1,
        num_hands,
        extra_bets: f64::INFINITY,
        dealer_up: Card::new(up - 1),
        allowed: AllowedActions::new(allowed),
        cards_remaining: counts.iter().sum::<u16>() as usize,
        remaining_by_value: counts,
        running_count: 0,
        true_count: 0.0,
        hole_card: None,
    }
}

const PLAY: u8 = AllowedActions::HIT | AllowedActions::STAND | AllowedActions::DOUBLE;

fn published(table: &str) -> Vec<(u8, [u8; 2], Vec<f64>)> {
    let value = |s: &str| if s == "A" { 1 } else { s.parse().unwrap() };
    table
        .lines()
        .filter(|l| !l.starts_with('#'))
        .map(|line| {
            let cells: Vec<&str> = line.split('\t').collect();
            let (a, b) = cells[1].split_once(',').unwrap();
            let evs = cells[2..].iter().map(|c| c.parse().unwrap()).collect();
            (value(cells[0]), [value(a), value(b)], evs)
        })
        .collect()
}

/// Every non-pair row of the Wizard of Odds six-deck S17 table; the source is
/// cited in the data file. [FR-STRAT-026]
#[test]
fn fr_strat_026_non_pair_evs_match_wizard_of_odds() {
    let rows = published(include_str!("../tests/data/woo_6d_s17_nonpair.tsv"));
    assert_eq!(rows.len(), 450);
    let mut ev = CounterEv::new(&Rules::default());
    let mut worst = 0.0f64;
    for (up, cards, expected) in rows {
        let counts = six_decks_without(&[up, cards[0], cards[1]]);
        let got = ev.action_values(&view(&cards, up, counts, 1, PLAY));
        for (action, want) in [Action::Stand, Action::Hit, Action::Double].into_iter().zip(expected) {
            if action == Action::Stand && cards == [10, 1] {
                continue; // the published 1.5 is the blackjack payout
            }
            let diff = (got.get(action).unwrap() - want).abs();
            worst = worst.max(diff);
            assert!(diff < 1e-5, "{cards:?} v {up} {action:?}: {got:?}, published {want}");
        }
    }
    eprintln!("worst difference {worst:.2e}");
}

/// Pairs: stand, hit and double match as non-pairs do. The published split
/// columns use another approximation, so they are only compared loosely.
#[test]
fn fr_strat_026_pair_evs_agree_with_wizard_of_odds() {
    let rows = published(include_str!("../tests/data/woo_6d_s17_pair.tsv"));
    assert_eq!(rows.len(), 100);
    let das = Rules::default();
    let no_das = Rules { double_after_split: false, ..Rules::default() };
    let mut worst = 0.0f64;
    for (up, cards, expected) in rows {
        let v = view(&cards, up, six_decks_without(&[up, cards[0], cards[1]]), 1, PLAY | AllowedActions::SPLIT);
        let with_das = CounterEv::new(&das).action_values(&v);
        let without = CounterEv::new(&no_das).action_values(&v);
        for (action, want) in [Action::Stand, Action::Hit, Action::Double].into_iter().zip(&expected) {
            assert!((with_das.get(action).unwrap() - want).abs() < 1e-5, "{cards:?} v {up} {action:?}");
        }
        for (got, want) in [(without, expected[3]), (with_das, expected[4])] {
            let got = got.get(Action::Split).unwrap();
            // Where splitting is bad the published column still always resplits.
            let sensible = want > expected[0].max(expected[1]);
            if sensible {
                worst = worst.max((got - want).abs());
                assert!((got - want).abs() < 0.001, "{cards:?} v {up}: {got} published {want}");
            }
        }
    }
    eprintln!("worst split difference {worst:.2e}");
}

// ---------------------------------------------------------------------------
// Enumeration, sharing no evaluation code: deals the hole card, every hand in
// turn and the dealer, and settles the finished round.
// ---------------------------------------------------------------------------

/// A finished hand: total and bet.
type Done = Vec<(u8, u8)>;

/// Cards left, hands done, hands waiting, hands held, and the hand being hit.
type Position = (Counts, Done, u8, u8, Option<(u8, bool, u64)>);

struct Enumeration<'a> {
    rules: &'a Rules,
    up: u8,
    /// Dealt before the player acts, unless ENHC.
    hole: Option<u8>,
    split: Option<(u8, u8, &'a SplitPolicy, u64)>,
    memo: HashMap<Position, f64>,
    dealer_memo: HashMap<(Counts, u8, bool, u8, Done), f64>,
}

impl<'a> Enumeration<'a> {
    fn new(rules: &'a Rules, up: u8) -> Self {
        Enumeration { rules, up, hole: None, split: None, memo: HashMap::new(), dealer_memo: HashMap::new() }
    }

    /// Average over the hole cards still possible after the peek.
    fn over_holes(mut self, counts: Counts, mut play: impl FnMut(&mut Self, Counts) -> f64) -> f64 {
        if self.rules.hole_card == HoleCardRule::Enhc {
            return play(&mut self, counts);
        }
        let (mut ev, mut weight) = (0.0, 0.0);
        for hole in 1..=10u8 {
            let n = counts[hole as usize] as f64;
            if n == 0.0 || (self.up == 1 && hole == 10) || (self.up == 10 && hole == 1) {
                continue;
            }
            let mut left = counts;
            left[hole as usize] -= 1;
            self.hole = Some(hole);
            self.memo.clear();
            self.dealer_memo.clear();
            ev += n * play(&mut self, left);
            weight += n;
        }
        ev / weight
    }

    fn deal(&mut self, counts: Counts, mut then: impl FnMut(&mut Self, Counts, u8) -> f64) -> f64 {
        let total: u16 = counts.iter().sum();
        assert!(total > 0, "test shoe too small");
        let mut ev = 0.0;
        for v in 1..=10u8 {
            if counts[v as usize] > 0 {
                let mut left = counts;
                left[v as usize] -= 1;
                ev += counts[v as usize] as f64 / total as f64 * then(self, left, v);
            }
        }
        ev
    }

    fn settle(&mut self, counts: Counts, done: &Done) -> f64 {
        match self.hole {
            Some(hole) => self.dealer(counts, self.up + hole, self.up == 1 || hole == 1, 2, done),
            None => self.dealer(counts, self.up, self.up == 1, 1, done),
        }
    }

    fn dealer(&mut self, counts: Counts, hard: u8, ace: bool, cards: u8, done: &Done) -> f64 {
        let total = if ace && hard <= 11 { hard + 10 } else { hard };
        if cards == 2 && total == 21 {
            return match self.rules.enhc_lose {
                EnhcLose::All => -done.iter().map(|&(_, bet)| bet as f64).sum::<f64>(),
                EnhcLose::OriginalBetOnly => -1.0,
            };
        }
        let soft_17 = ace && hard == 7;
        if cards >= 2 && (total > 17 || (total == 17 && !(soft_17 && self.rules.dealer_hits_soft_17))) {
            return done
                .iter()
                .map(|&(player, bet)| {
                    let won = if player > 21 {
                        -1.0
                    } else if total > 21 || player > total {
                        1.0
                    } else if player < total {
                        -1.0
                    } else {
                        0.0
                    };
                    won * bet as f64
                })
                .sum();
        }
        let key = (counts, hard, ace, cards.min(2), done.clone());
        if let Some(&ev) = self.dealer_memo.get(&key) {
            return ev;
        }
        let ev = self.deal(counts, |s, left, v| s.dealer(left, hard + v, ace || v == 1, cards + 1, done));
        self.dealer_memo.insert(key, ev);
        ev
    }

    /// Best play of one hand; only for ENHC, where no hole card can leak.
    fn best_after_hit(&mut self, counts: Counts, hard: u8, ace: bool) -> f64 {
        assert!(self.hole.is_none());
        self.deal(counts, |s, left, v| {
            let (hard, ace) = (hard + v, ace || v == 1);
            let total = if ace && hard <= 11 { hard + 10 } else { hard };
            let stand = s.settle(left, &vec![(total, 1)]);
            if total >= 21 { stand } else { stand.max(s.best_after_hit(left, hard, ace)) }
        })
    }

    /// `waiting` one-card hands of the split are still to be played.
    fn next_hand(&mut self, counts: Counts, done: &Done, waiting: u8, hands: u8) -> f64 {
        if waiting == 0 {
            return self.settle(counts, done);
        }
        let key = (counts, done.clone(), waiting, hands, None);
        if let Some(&ev) = self.memo.get(&key) {
            return ev;
        }
        let (pair, limit, policy, _) = self.split.unwrap();
        let ev = self.deal(counts, |s, left, v| {
            if v == pair && hands < limit {
                return s.next_hand(left, done, waiting + 1, hands + 1);
            }
            let (hard, ace) = (pair + v, pair == 1 || v == 1);
            let total = if ace && hard <= 11 { hard + 10 } else { hard };
            match policy.first[v as usize] {
                FirstPlay::Stand => s.finish(left, done, waiting, hands, total, 1),
                FirstPlay::Double => s.deal(left, |s, left, w| {
                    let (hard, ace) = (hard + w, ace || w == 1);
                    let total = if ace && hard <= 11 { hard + 10 } else { hard };
                    s.finish(left, done, waiting, hands, total, 2)
                }),
                FirstPlay::Hit => s.hit(left, done, waiting, hands, (hard, ace, unit(v as usize))),
            }
        });
        self.memo.insert(key, ev);
        ev
    }

    fn finish(&mut self, counts: Counts, done: &Done, waiting: u8, hands: u8, total: u8, bet: u8) -> f64 {
        let mut done = done.clone();
        done.push((total.min(22), bet));
        done.sort_unstable();
        self.next_hand(counts, &done, waiting - 1, hands)
    }

    /// `hand` is hard total, ace, and the key of the cards the hand drew.
    fn hit(&mut self, counts: Counts, done: &Done, waiting: u8, hands: u8, hand: (u8, bool, u64)) -> f64 {
        let key = (counts, done.clone(), waiting, hands, Some(hand));
        if let Some(&ev) = self.memo.get(&key) {
            return ev;
        }
        let (_, _, policy, start) = self.split.unwrap();
        let ev = self.deal(counts, |s, left, v| {
            let (hard, ace) = (hand.0 + v, hand.1 || v == 1);
            let drew = hand.2 + unit(v as usize);
            let total = if ace && hard <= 11 { hard + 10 } else { hard };
            if total < 21 && policy.later.get(&(start - drew)).is_some_and(|play| play.1) {
                s.hit(left, done, waiting, hands, (hard, ace, drew))
            } else {
                s.finish(left, done, waiting, hands, total, 1)
            }
        });
        self.memo.insert(key, ev);
        ev
    }
}

fn counts(cards: &[(usize, u16)]) -> Counts {
    let mut counts = [0; NUM_VALUES];
    for &(v, n) in cards {
        counts[v] = n;
    }
    counts
}

/// Split EVs against the enumeration, for the peek and both ENHC rules, every
/// hand limit and every number of hands already held. [FR-STRAT-026]
#[test]
fn fr_strat_026_split_ev_equals_fixed_policy_enumeration() {
    // (unseen cards after the pair and up-card, pair, up-card)
    let shoes = [
        (counts(&[(3, 3), (8, 5), (10, 9)]), 8, 10),
        (counts(&[(1, 3), (8, 5), (10, 10)]), 8, 10),
        (counts(&[(3, 4), (8, 4), (10, 9)]), 8, 6),
        (counts(&[(1, 4), (6, 3), (10, 9)]), 1, 1),
        (counts(&[(1, 3), (7, 5), (10, 10)]), 7, 1),
        (counts(&[(5, 4), (6, 5), (10, 10)]), 6, 5),
        (counts(&[(8, 1), (9, 4), (10, 8)]), 9, 7),
    ];
    let mut checked = 0;
    for base in [
        Rules::default(),
        Rules { double_after_split: false, dealer_hits_soft_17: true, ..Rules::default() },
        Rules { hole_card: HoleCardRule::Enhc, ..Rules::default() },
        Rules { hole_card: HoleCardRule::Enhc, enhc_lose: EnhcLose::OriginalBetOnly, ..Rules::default() },
        Rules { hit_split_aces: true, resplit_aces: true, ..Rules::default() },
        // One card to each ace, unless it is another ace.
        Rules { resplit_aces: true, ..Rules::default() },
        Rules { resplit_aces: true, hole_card: HoleCardRule::Enhc, ..Rules::default() },
        Rules { hit_split_aces: true, ..Rules::default() },
    ] {
        for (shoe_counts, pair, up) in shoes {
            for max_split_hands in 2..=4 {
                let rules = Rules { max_split_hands, ..base.clone() };
                for hands in 1..max_split_hands {
                    let ev = CounterEv::new(&rules);
                    let mut odds = KeyMap::default();
                    let partner = blackjack_partner(up);
                    let mut shoe = Shoe {
                        dealer: &ev.dealer,
                        odds: &mut odds,
                        counts: shoe_counts,
                        total: shoe_counts.iter().map(|&n| n as u32).sum(),
                        key: composition_key(&shoe_counts),
                        up,
                        not_hole: if loses_all_bets(&rules) { 0 } else { partner },
                    };
                    let start = shoe.key;
                    let policy = split_policy(&mut shoe, pair, &rules, true);
                    let mut best = f64::NEG_INFINITY;
                    let most = if pair == 1 && !rules.resplit_aces { hands + 1 } else { max_split_hands };
                    for limit in [hands + 1, most] {
                        let mut run = Enumeration::new(&rules, up);
                        run.split = Some((pair, limit, &policy, start));
                        best = best.max(run.over_holes(shoe_counts, |s, left| {
                            s.next_hand(left, &Vec::new(), 2, hands + 1)
                        }));
                    }

                    // The public value, blackjack risk included under ENHC.
                    let got = CounterEv::new(&rules)
                        .action_values(&view(&[pair, pair], up, shoe_counts, hands, AllowedActions::SPLIT))
                        .get(Action::Split)
                        .unwrap();
                    assert!(
                        (got - best).abs() < 1e-9,
                        "{pair},{pair} v {up}, {hands} of {max_split_hands} hands, {:?} {:?}: {got} enumerated {best}",
                        rules.hole_card,
                        rules.enhc_lose
                    );
                    checked += 1;
                }
            }
        }
    }
    assert_eq!(checked, 8 * 7 * 6);
}

/// The evaluation splits as often as the table lets a seat that always does.
/// [FR-STRAT-026] [FR-ENGINE-007]
#[test]
fn fr_strat_026_split_limit_is_the_engines() {
    for pair in [1u8, 8] {
        for (resplit_aces, hit_split_aces) in [(false, false), (false, true), (true, false), (true, true)] {
            for max_split_hands in 2..=4 {
                let rules = Rules { resplit_aces, hit_split_aces, max_split_hands, ..Rules::default() };
                // The seat gets nothing but the pair's value; the dealer has 6, T.
                let mut order = vec![Card::new(pair - 1); 40];
                (order[1], order[3]) = (Card::new(5), Card::new(9));
                let mut table = Table::with_shoe(rules.clone(), bj_core::Shoe::from_order(order));
                let mut step = table.begin_round(&mut ());
                let most = loop {
                    step = match step {
                        Step::RoundComplete(result) => break result.seats[0].hands.len() as u8,
                        Step::NeedDecision { view, .. } => {
                            let split = view.allowed.is_allowed(Action::Split);
                            let action = if split { Action::Split } else { Action::Stand };
                            table.apply(Decision::Play(action), &mut ())
                        }
                        _ => unreachable!("the dealer shows a six"),
                    };
                };
                assert_eq!(split_limit(pair, 1, &rules), most, "{pair}s, {rules:?}");
            }
        }
    }
}

/// A restricted doubling rule is for hard totals, so no split ace may double.
/// [FR-STRAT-026] [FR-ENGINE-007]
#[test]
fn fr_strat_026_split_aces_double_only_if_any_two_cards_may() {
    let doubles = |double_on| {
        // Against a dealer who hits soft 17, doubling two aces beats hitting them.
        let rules =
            Rules { double_on, hit_split_aces: true, dealer_hits_soft_17: true, ..Rules::default() };
        let ev = CounterEv::new(&rules);
        let counts = six_decks_without(&[1, 1, 6]);
        let mut odds = KeyMap::default();
        let mut shoe = Shoe {
            dealer: &ev.dealer,
            odds: &mut odds,
            counts,
            total: 309,
            key: composition_key(&counts),
            up: 6,
            not_hole: 0,
        };
        split_policy(&mut shoe, 1, &rules, true).first.iter().filter(|&&p| p == FirstPlay::Double).count()
    };
    assert!(doubles(DoubleOn::AnyTwo) > 0);
    assert_eq!(doubles(DoubleOn::NineToEleven), 0);
    assert_eq!(doubles(DoubleOn::TenEleven), 0);
}

/// Stand and double with a hidden hole card, and every play under ENHC.
#[test]
fn fr_strat_026_single_hand_evs_equal_enumeration() {
    let enhc = Rules { hole_card: HoleCardRule::Enhc, ..Rules::default() };
    let shoe = counts(&[(1, 3), (2, 2), (5, 3), (6, 2), (9, 2), (10, 6)]);
    for rules in [
        Rules::default(),
        Rules { dealer_hits_soft_17: true, ..Rules::default() },
        enhc.clone(),
        Rules { enhc_lose: EnhcLose::OriginalBetOnly, ..enhc },
    ] {
        for up in [1, 6, 10] {
            for cards in [[5u8, 6], [10, 6], [1, 6], [2, 3]] {
                let (hard, ace) = (cards[0] + cards[1], cards[0] == 1);
                let got = CounterEv::new(&rules).action_values(&view(&cards, up, shoe, 1, PLAY));
                let total = if ace { hard + 10 } else { hard };
                let stand = Enumeration::new(&rules, up)
                    .over_holes(shoe, |s, left| s.settle(left, &vec![(total, 1)]));
                let double = Enumeration::new(&rules, up).over_holes(shoe, |s, left| {
                    s.deal(left, |s, left, v| {
                        let (hard, ace) = (hard + v, ace || v == 1);
                        let total = if ace && hard <= 11 { hard + 10 } else { hard };
                        s.settle(left, &vec![(total, 2)])
                    })
                });
                let mut expected = vec![(Action::Stand, stand), (Action::Double, double)];
                if rules.hole_card == HoleCardRule::Enhc {
                    let hit = Enumeration::new(&rules, up)
                        .over_holes(shoe, |s, left| s.best_after_hit(left, hard, ace));
                    expected.push((Action::Hit, hit));
                }
                for (action, want) in expected {
                    let got = got.get(action).unwrap();
                    assert!((got - want).abs() < 1e-9, "{cards:?} v {up} {action:?}: {got} enumerated {want}");
                }
            }
        }
    }
}

/// Skipping the search of hits that cannot win must not change a value.
#[test]
fn fr_strat_026_hit_bound_is_never_below_the_hit() {
    let table = DealerTable::shared(true, false);
    for up in 1..=10u8 {
        for hard in 12..=20u8 {
            let counts = six_decks_without(&[up]);
            let mut odds = KeyMap::default();
            let mut shoe = Shoe {
                dealer: &table,
                odds: &mut odds,
                counts,
                total: 311,
                key: composition_key(&counts),
                up,
                not_hole: blackjack_partner(up),
            };
            let hand = PlayerHand { hard, ace: false };
            let bound = 1.0 - 2.0 * shoe.bust_chance(hand);
            assert!(shoe.hit(hand, &mut KeyMap::default()) <= bound);
        }
    }
}

/// Early surrender is weighed before the peek. 10,6 v 10: surrendering beats
/// playing by more after a peek than before it. [FR-STRAT-026]
#[test]
fn fr_strat_026_early_surrender_is_weighed_before_the_peek() {
    let late = Rules { surrender: SurrenderRule::Late, ..Rules::default() };
    let early = Rules { surrender: SurrenderRule::EarlyAll, ..Rules::default() };
    let allowed = PLAY | AllowedActions::SURRENDER;
    for (cards, up) in [([10u8, 4], 10u8), ([10, 7], 1), ([10, 8], 10), ([9, 8], 1), ([5, 3], 1)] {
        let counts = six_decks_without(&[cards[0], cards[1], up]);
        let v = view(&cards, up, counts, 1, allowed);
        let after = CounterEv::new(&late).action_values(&v);
        let before = CounterEv::new(&early).action_values(&v);
        let p = counts[blackjack_partner(up) as usize] as f64 / 309.0;
        for action in [Action::Stand, Action::Hit, Action::Double] {
            let want = (1.0 - p) * after.get(action).unwrap() - p;
            assert!((before.get(action).unwrap() - want).abs() < 1e-12);
        }
        assert_eq!(before.get(Action::Surrender), Some(-0.5));
        assert_eq!(after.get(Action::Surrender), Some(-0.5));
    }
    // Known differences between the two rules at six decks, S17.
    let best = |rules: &Rules, cards: [u8; 2], up| {
        let counts = six_decks_without(&[cards[0], cards[1], up]);
        CounterEv::new(rules).action_values(&view(&cards, up, counts, 1, allowed)).best().unwrap().0
    };
    assert_eq!(best(&late, [5, 2], 1), Action::Hit);
    assert_eq!(best(&early, [5, 2], 1), Action::Surrender);
    assert_eq!(best(&late, [10, 4], 10), Action::Hit);
    assert_eq!(best(&early, [10, 4], 10), Action::Surrender);
}

/// Declining early surrender keeps the right to a good insurance bet.
#[test]
fn fr_strat_026_early_surrender_counts_later_insurance() {
    let counts = counts(&[(1, 2), (2, 2), (5, 4), (7, 4), (9, 4), (10, 14)]);
    let v = view(&[10, 6], 1, counts, 1, PLAY | AllowedActions::SURRENDER);
    let offered = Rules { surrender: SurrenderRule::EarlyAll, ..Rules::default() };
    let not_offered = Rules { insurance_offered: false, ..offered.clone() };
    let with = CounterEv::new(&offered).action_values(&v);
    let without = CounterEv::new(&not_offered).action_values(&v);
    let gain = 1.5 * 14.0 / 30.0 - 0.5;
    let diff = with.get(Action::Stand).unwrap() - without.get(Action::Stand).unwrap();
    assert!((diff - gain).abs() < 1e-12);

    // What counts is what the seat's setting will do. [FR-STRAT-017]
    let stand = |setting, v: &DecisionView| {
        CounterEv::with_insurance(&offered, Some(setting)).action_values(v).get(Action::Stand).unwrap()
    };
    let declined = without.get(Action::Stand).unwrap();
    let chance = InsuranceSetting::Probability(0.25);
    assert_eq!(stand(InsuranceSetting::Never, &v), declined);
    assert!((stand(InsuranceSetting::Always, &v) - declined - gain).abs() < 1e-12);
    assert!((stand(chance, &v) - declined - 0.25 * gain).abs() < 1e-12);

    // A seat that always insures pays for it when tens are scarce.
    let counts = six_decks_without(&[10, 10, 6, 1]);
    let v = view(&[10, 6], 1, counts, 1, PLAY | AllowedActions::SURRENDER);
    assert!(!insurance_pays(&counts));
    assert!(stand(InsuranceSetting::Always, &v) < stand(InsuranceSetting::Never, &v));
}

/// Insurance on either side of a third, and even money by payout. [FR-STRAT-026]
#[test]
fn fr_strat_026_insurance_and_even_money_rules() {
    let tens = |n: u16| counts(&[(5, 30 - n), (10, n)]);
    assert!(!insurance_pays(&tens(9)));
    assert!(!insurance_pays(&tens(10)), "exactly a third is worth nothing");
    assert!(insurance_pays(&tens(11)));

    // 3:2: taken above p = 1/3, like insurance.
    assert!(!even_money_pays(&tens(10), 1.5));
    assert!(even_money_pays(&tens(11), 1.5));
    // 6:5: taken above p = 1/6.
    assert!(!even_money_pays(&tens(4), 1.2));
    assert!(even_money_pays(&tens(6), 1.2));
    // 1:1: playing on can only lose.
    assert!(even_money_pays(&tens(1), 1.0));
}

/// With almost nothing unseen the values stay finite.
#[test]
fn fr_strat_026_nearly_empty_shoe_gives_finite_values() {
    for rules in [Rules::default(), Rules { hole_card: HoleCardRule::Enhc, ..Rules::default() }] {
        for left in [counts(&[]), counts(&[(5, 1)]), counts(&[(8, 2)]), counts(&[(1, 1), (10, 1)])] {
            for up in 1..=10 {
                let got = CounterEv::new(&rules)
                    .action_values(&view(&[8, 8], up, left, 1, PLAY | AllowedActions::SPLIT));
                for action in [Action::Stand, Action::Hit, Action::Double, Action::Split] {
                    assert!(got.get(action).unwrap().is_finite(), "{action:?} v {up} with {left:?}");
                }
            }
        }
    }
}

/// Odds worked out in a batch are bit for bit those worked out alone, so cache
/// contents cannot change a result.
#[test]
fn fr_strat_026_batched_odds_are_identical() {
    for table in [DealerTable::shared(false, false), DealerTable::shared(true, true)] {
        for up in 1..=10u8 {
            let shoes = [1u8, 5, 9, 10].map(|v| (six_decks_without(&[up, v]), 310));
            let together = table.odds(up, &shoes);
            for (shoe, odds) in shoes.iter().zip(together) {
                assert_eq!(table.odds(up, &[*shoe]), [odds]);
                assert!((odds.iter().sum::<f64>() - 1.0).abs() < 1e-12);
            }
        }
    }
}

/// A seat short of money is valued as under rules that forbid what it cannot
/// pay for, and more money is never worth less. [FR-BET-007] [FR-STRAT-026]
#[test]
fn fr_bet_007_split_value_follows_the_seats_funds() {
    let ev = |rules: &Rules, pair: u8, up: u8, hands: u8, extra_bets: f64| {
        let left = six_decks_without(&[pair, pair, up]);
        let view = DecisionView { extra_bets, ..view(&[pair, pair], up, left, hands, AllowedActions::SPLIT) };
        CounterEv::new(rules).action_values(&view).get(Action::Split).unwrap()
    };
    let rules = Rules { resplit_aces: true, ..Rules::default() };
    let single = |double_after_split, max_split_hands| Rules { double_after_split, max_split_hands, ..rules.clone() };
    for (pair, up) in [(1, 6), (2, 5), (4, 6), (8, 10), (9, 3)] {
        for hands in [1, 2] {
            let at = |extra| ev(&rules, pair, up, hands, extra);
            // One bet pays for the split and nothing more.
            assert_eq!(at(1.0), ev(&single(false, hands + 1), pair, up, hands, f64::INFINITY));
            // Two bets more pay for a double on both hands.
            assert!(at(3.0) >= ev(&single(true, hands + 1), pair, up, hands, f64::INFINITY));
            assert!(at(1.0) <= at(2.0) && at(2.0) <= at(3.0) && at(3.0) <= at(6.0));
            assert!((at(7.0) - at(f64::INFINITY)).abs() < 1e-12);
        }
    }
    // Splitting fours against a six is only worth it for the doubles after it.
    let four = |extra| ev(&rules, 4, 6, 1, extra);
    assert!(four(f64::INFINITY) - four(1.0) > 0.05, "{} {}", four(f64::INFINITY), four(1.0));
}

/// Declining early surrender is worth no insurance to a seat that cannot buy it.
/// [FR-BET-007] [FR-STRAT-026]
#[test]
fn fr_bet_007_early_surrender_counts_only_affordable_insurance() {
    let rules = Rules { surrender: SurrenderRule::EarlyAll, ..Rules::default() };
    let mut left = six_decks_without(&[10, 6, 1]);
    for n in &mut left[2..=9] {
        *n /= 2; // tens rich, so insurance pays
    }
    let stand = |extra_bets, insurance| {
        let allowed = AllowedActions::STAND | AllowedActions::SURRENDER;
        let view = DecisionView { extra_bets, ..view(&[10, 6], 1, left, 1, allowed) };
        CounterEv::with_insurance(&rules, insurance).action_values(&view).get(Action::Stand).unwrap()
    };
    assert_eq!(stand(0.0, None), stand(f64::INFINITY, Some(InsuranceSetting::Never)));
    assert_eq!(stand(0.5, None), stand(f64::INFINITY, None));
    assert!(stand(0.0, None) < stand(0.5, None));
}
