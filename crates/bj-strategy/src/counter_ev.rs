//! Exact EVs for a player who knows the composition of the unseen cards.
//! Separate from `ev`, which keeps the composition fixed (ADR-0009). [FR-STRAT-026]

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::{Arc, OnceLock};

use bj_core::action::{Action, AllowedActions};
use bj_core::card::NUM_VALUES;
use bj_core::rules::{EnhcLose, HoleCardRule, Rules, SurrenderRule};
use bj_core::view::{DecisionView, InsuranceView};

use crate::insurance::InsuranceSetting;

/// Unseen cards by value, as in `DecisionView::remaining_by_value`.
type Counts = [u16; NUM_VALUES];

// ---------------------------------------------------------------------------
// Composition keys
// ---------------------------------------------------------------------------

/// One card of value `v` in a composition key: six bits for each value up to 9
/// (at most 32 cards in eight decks), the rest for tens (at most 128).
#[inline]
fn unit(v: usize) -> u64 {
    1 << (6 * (v - 1))
}

fn composition_key(counts: &Counts) -> u64 {
    (1..=10).map(|v| counts[v] as u64 * unit(v)).sum()
}

/// Mixes an already unique composition key.
#[derive(Default, Clone)]
struct KeyHasher(u64);

impl Hasher for KeyHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, _: &[u8]) {
        unreachable!("keys are u64")
    }
    fn write_u64(&mut self, key: u64) {
        let mixed = key.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        self.0 = mixed ^ (mixed >> 32);
    }
}

type KeyMap<V> = HashMap<u64, V, BuildHasherDefault<KeyHasher>>;

// ---------------------------------------------------------------------------
// Dealer
// ---------------------------------------------------------------------------

/// Chances of the dealer finishing on 17..=21, busting, or (ENHC only, where the
/// player acts first) having blackjack.
type DealerOdds = [f64; 7];
const BUST: usize = 5;
const BLACKJACK: usize = 6;
/// Longest dealer draw: the table builder checks it.
const MAX_DRAW: usize = 16;

#[inline]
fn best_total(hard: u8, ace: bool) -> u8 {
    if ace && hard + 10 <= 21 {
        hard + 10
    } else {
        hard
    }
}

/// The second card that would give the dealer blackjack, or 0 if none.
#[inline]
fn blackjack_partner(up: u8) -> u8 {
    match up {
        1 => 10,
        10 => 1,
        _ => 0,
    }
}

/// A card in a trie of the dealer's possible draws, each sorted by value. The
/// chance of a draw does not depend on its order, so one path stands for every
/// order the dealer could take it in.
struct DrawNode {
    /// 1 for the first card.
    depth: u8,
    value: u8,
    /// How many cards of this value come before it on the path.
    earlier: u8,
    outcome: u8,
    /// Orders in which the dealer ends on exactly this draw; 0 if none.
    orders: f64,
}

/// Every finished dealer draw for each up-card.
struct DealerTable {
    draws: [Vec<DrawNode>; NUM_VALUES],
}

impl DealerTable {
    /// `blackjack_possible` is false when the odds are conditioned on the
    /// dealer not having blackjack.
    fn new(hits_soft_17: bool, blackjack_possible: bool) -> Self {
        let build = |up: usize| {
            let mut finished = HashMap::new();
            if up > 0 {
                let mut search = DrawSearch {
                    up: up as u8,
                    hits_soft_17,
                    blackjack_possible,
                    finished: &mut finished,
                };
                search.extend(up as u8, up == 1, &mut Vec::new());
            }
            let mut finished: Vec<_> = finished.into_iter().collect();
            finished.sort_by(|a, b| a.0.cmp(&b.0));

            let mut nodes: Vec<DrawNode> = Vec::new();
            let mut path: Vec<u8> = Vec::new();
            for (draw, (outcome, orders)) in finished {
                assert!(draw.len() < MAX_DRAW);
                let shared = path.iter().zip(&draw).take_while(|(a, b)| a == b).count();
                for i in shared..draw.len() {
                    nodes.push(DrawNode {
                        depth: i as u8 + 1,
                        value: draw[i],
                        earlier: draw[..i].iter().filter(|&&v| v == draw[i]).count() as u8,
                        outcome: 0,
                        orders: 0.0,
                    });
                }
                let last = nodes.last_mut().expect("a draw has at least one card");
                last.outcome = outcome as u8;
                last.orders = orders;
                path = draw;
            }
            nodes
        };
        DealerTable { draws: std::array::from_fn(build) }
    }

    /// One shared table per combination: they never change.
    fn shared(hits_soft_17: bool, blackjack_possible: bool) -> Arc<Self> {
        static TABLES: [OnceLock<Arc<DealerTable>>; 4] = [const { OnceLock::new() }; 4];
        TABLES[usize::from(hits_soft_17) * 2 + usize::from(blackjack_possible)]
            .get_or_init(|| Arc::new(Self::new(hits_soft_17, blackjack_possible)))
            .clone()
    }

    /// Odds for several compositions at once, given as counts and their total.
    /// Working through the draws side by side is much faster than one by one,
    /// and each result is the same as if it were computed alone.
    fn odds<const N: usize>(&self, up: u8, shoes: &[(Counts, u32); N]) -> [DealerOdds; N] {
        // chance[d] is the chance of the current path's first d cards coming in
        // that order.
        let mut chance = [[1.0f64; N]; MAX_DRAW];
        let mut per_card = [[0.0f64; N]; MAX_DRAW];
        let mut left = [[[0.0f64; N]; MAX_DRAW]; NUM_VALUES];
        for (n, (counts, total)) in shoes.iter().enumerate() {
            for (depth, slot) in per_card.iter_mut().enumerate().skip(1) {
                let cards = *total as f64 - (depth as f64 - 1.0);
                slot[n] = if cards > 0.0 { 1.0 / cards } else { 0.0 };
            }
            for (v, row) in left.iter_mut().enumerate().skip(1) {
                for (earlier, slot) in row.iter_mut().enumerate() {
                    slot[n] = counts[v].saturating_sub(earlier as u16) as f64;
                }
            }
        }

        let mut sums = [[0.0f64; N]; 7];
        for node in &self.draws[up as usize] {
            let depth = node.depth as usize;
            let before = chance[depth - 1];
            let cards = &left[node.value as usize][node.earlier as usize];
            let sum = &mut sums[node.outcome as usize];
            for n in 0..N {
                let p = before[n] * cards[n] * per_card[depth][n];
                chance[depth][n] = p;
                sum[n] += p * node.orders;
            }
        }

        // Normalizing conditions on no blackjack where it is excluded, and, when
        // the shoe is almost gone, on the dealer having cards enough to finish.
        std::array::from_fn(|n| {
            let total: f64 = sums.iter().map(|s| s[n]).sum();
            std::array::from_fn(|o| if total > 0.0 { sums[o][n] / total } else { 0.0 })
        })
    }
}

struct DrawSearch<'a> {
    up: u8,
    hits_soft_17: bool,
    blackjack_possible: bool,
    /// Sorted draw to its outcome and number of orders.
    finished: &'a mut HashMap<Vec<u8>, (usize, f64)>,
}

impl DrawSearch<'_> {
    fn extend(&mut self, hard: u8, ace: bool, draw: &mut Vec<u8>) {
        if !draw.is_empty() {
            let total = best_total(hard, ace);
            let soft_17 = total == 17 && hard == 7;
            let outcome = if draw.len() == 1 && total == 21 {
                Some(BLACKJACK)
            } else if total > 21 {
                Some(BUST)
            } else if total > 17 || (total == 17 && !(soft_17 && self.hits_soft_17)) {
                Some(total as usize - 17)
            } else {
                None
            };
            if let Some(outcome) = outcome {
                let mut sorted = draw.clone();
                sorted.sort_unstable();
                self.finished.entry(sorted).or_insert((outcome, 0.0)).1 += 1.0;
                return;
            }
        }
        for v in 1..=10u8 {
            if draw.is_empty() && !self.blackjack_possible && v == blackjack_partner(self.up) {
                continue;
            }
            draw.push(v);
            self.extend(hard + v, ace || v == 1, draw);
            draw.pop();
        }
    }
}

fn stand_value(total: u8, odds: &DealerOdds) -> f64 {
    let mut ev = odds[BUST] - odds[BLACKJACK];
    for (i, p) in odds[..5].iter().enumerate() {
        match total.cmp(&(17 + i as u8)) {
            std::cmp::Ordering::Greater => ev += p,
            std::cmp::Ordering::Less => ev -= p,
            std::cmp::Ordering::Equal => {}
        }
    }
    ev
}

// ---------------------------------------------------------------------------
// Player
// ---------------------------------------------------------------------------

/// The unseen cards while a hand is being evaluated. Each drawn card is taken
/// out and put back, so the state is the caller's again after every method.
struct Shoe<'a> {
    dealer: &'a DealerTable,
    odds: &'a mut KeyMap<DealerOdds>,
    counts: Counts,
    total: u32,
    key: u64,
    up: u8,
    /// The value the dealer's unseen second card is known not to have, or 0.
    not_hole: u8,
}

impl Shoe<'_> {
    fn take(&mut self, v: usize) {
        self.counts[v] -= 1;
        self.total -= 1;
        self.key -= unit(v);
    }

    fn put_back(&mut self, v: usize) {
        self.counts[v] += 1;
        self.total += 1;
        self.key += unit(v);
    }

    /// Chance that the next card has value `v`. Knowing that the hole card is
    /// not a `not_hole` makes that value likelier to come next.
    fn prob(&self, v: usize) -> f64 {
        let (count, total) = (self.counts[v] as f64, self.total as f64);
        if count == 0.0 {
            return 0.0;
        }
        if self.not_hole == 0 {
            return count / total;
        }
        if total < 2.0 {
            return 0.0; // the only unseen card is the hole card
        }
        if v == self.not_hole as usize {
            return count / (total - 1.0);
        }
        let hole_choices = total - self.counts[self.not_hole as usize] as f64;
        count / hole_choices * (hole_choices - 1.0) / (total - 1.0)
    }

    /// Whether a card can still be drawn. The engine would reshuffle the
    /// discards (FR-ENGINE-009); the evaluation lets the hand stand instead.
    fn can_draw(&self) -> bool {
        self.total > u32::from(self.not_hole != 0)
    }

    fn draw(&mut self, mut value_of: impl FnMut(&mut Self, u8) -> f64) -> f64 {
        let mut ev = 0.0;
        for v in 1..=10 {
            let p = self.prob(v);
            if p > 0.0 {
                self.take(v);
                ev += p * value_of(self, v as u8);
                self.put_back(v);
            }
        }
        ev
    }

    /// Work out together the dealer odds that standing needs after each next
    /// card that `needed` picks.
    fn prepare_odds(&mut self, needed: impl Fn(&Self, u8) -> bool) {
        const BATCH: usize = 4;
        let mut missing = [0u8; 10];
        let mut len = 0;
        for v in 1..=10u8 {
            if self.prob(v as usize) > 0.0
                && !self.odds.contains_key(&(self.key - unit(v as usize)))
                && needed(self, v)
            {
                missing[len] = v;
                len += 1;
            }
        }
        for batch in missing[..len].chunks(BATCH) {
            if batch.len() == 1 {
                continue; // `stand` works it out alone
            }
            // A short batch repeats its last card.
            let cards: [usize; BATCH] = std::array::from_fn(|n| batch[n.min(batch.len() - 1)] as usize);
            let shoes = cards.map(|v| {
                let mut counts = self.counts;
                counts[v] -= 1;
                (counts, self.total - 1)
            });
            for (v, odds) in cards.into_iter().zip(self.dealer.odds(self.up, &shoes)) {
                self.odds.insert(self.key - unit(v), odds);
            }
        }
    }

    fn stand(&mut self, hand: PlayerHand) -> f64 {
        let total = hand.total();
        if total > 21 {
            return -1.0;
        }
        let odds = match self.odds.get(&self.key) {
            Some(odds) => odds,
            None => {
                let [odds] = self.dealer.odds(self.up, &[(self.counts, self.total)]);
                self.odds.entry(self.key).or_insert(odds)
            }
        };
        stand_value(total, odds)
    }

    fn double(&mut self, hand: PlayerHand) -> f64 {
        if !self.can_draw() {
            return 2.0 * self.stand(hand);
        }
        self.prepare_odds(|_, v| hand.with(v).total() <= 21);
        2.0 * self.draw(|shoe, v| shoe.stand(hand.with(v)))
    }

    /// Hit once, then play on at best. `plays` collects the choice for each
    /// composition reached.
    fn hit(&mut self, hand: PlayerHand, plays: &mut KeyMap<(f64, bool)>) -> f64 {
        if !self.can_draw() {
            return self.stand(hand);
        }
        self.prepare_odds(|_, v| hand.with(v).total() <= 21);
        self.draw(|shoe, v| shoe.play_on(hand.with(v), plays))
    }

    /// Best of standing and hitting for a hand past its first action.
    fn play_on(&mut self, hand: PlayerHand, plays: &mut KeyMap<(f64, bool)>) -> f64 {
        let total = hand.total();
        if total > 21 {
            return -1.0;
        }
        if total == 21 {
            return self.stand(hand);
        }
        if let Some(&(ev, _)) = plays.get(&self.key) {
            return ev;
        }
        let stand = self.stand(hand);
        // A hit wins at most every time it does not bust, so most stiff and
        // pat hands need no search.
        let best_case = 1.0 - 2.0 * self.bust_chance(hand);
        let mut play = (stand, false);
        if best_case > stand {
            let hit = self.hit(hand, plays);
            if hit > stand {
                play = (hit, true);
            }
        }
        plays.insert(self.key, play);
        play.0
    }

    fn bust_chance(&self, hand: PlayerHand) -> f64 {
        (1..=10).filter(|&v| hand.hard + v as u8 > 21).map(|v| self.prob(v)).sum()
    }
}

#[derive(Clone, Copy)]
struct PlayerHand {
    /// Total with every ace as 1.
    hard: u8,
    ace: bool,
}

impl PlayerHand {
    fn split(pair_value: u8, second: u8) -> Self {
        PlayerHand { hard: pair_value, ace: pair_value == 1 }.with(second)
    }

    fn with(self, v: u8) -> Self {
        PlayerHand { hard: self.hard + v, ace: self.ace || v == 1 }
    }

    fn total(self) -> u8 {
        best_total(self.hard, self.ace)
    }
}

// ---------------------------------------------------------------------------
// Splits
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum FirstPlay {
    Stand,
    Hit,
    Double,
}

/// A fixed way of playing the hands after a split: each is played by its own
/// cards alone, as if the others had drawn nothing.
struct SplitPolicy {
    /// By second card.
    first: [FirstPlay; NUM_VALUES],
    /// Later choices, keyed by the composition left when only this hand has drawn.
    later: KeyMap<(f64, bool)>,
}

/// Most cards of the pair's value that can come as second cards in one split:
/// four hands at most.
const MAX_SECOND_CARDS: usize = 7;

/// Chances of second cards in a split tree, as counts of card sequences with
/// `[pair cards][hands without one][pairs that cannot split again]`.
type SplitShapes = [[[f64; MAX_SECOND_CARDS]; MAX_SECOND_CARDS]; MAX_SECOND_CARDS];

fn split_shapes(
    waiting: u8,
    hands: u8,
    limit: u8,
    (pairs, others, kept): (usize, usize, usize),
    shapes: &mut SplitShapes,
) {
    if waiting == 0 {
        shapes[pairs][others][kept] += 1.0;
        return;
    }
    split_shapes(waiting - 1, hands, limit, (pairs, others + 1, kept), shapes);
    if hands < limit {
        split_shapes(waiting + 1, hands + 1, limit, (pairs + 1, others, kept), shapes);
    } else {
        split_shapes(waiting - 1, hands, limit, (pairs + 1, others, kept + 1), shapes);
    }
}

/// Values of one hand after a split, by how many cards of the pair's value the
/// split tree has taken out of the shoe.
struct SplitHands<'s, 'a> {
    shoe: &'s mut Shoe<'a>,
    pair_value: u8,
    policy: SplitPolicy,
    /// Chance that the next card is another of the pair's value.
    pair_prob: [f64; MAX_SECOND_CARDS + 1],
    /// Hand whose second card is not of the pair's value; 0 when it is.
    others: [Option<f64>; MAX_SECOND_CARDS + 1],
    /// Hand that keeps its pair. Its second card is among those taken out.
    kept: [Option<f64>; MAX_SECOND_CARDS + 1],
}

impl<'s, 'a> SplitHands<'s, 'a> {
    fn new(shoe: &'s mut Shoe<'a>, pair_value: u8, rules: &Rules, may_double: bool) -> Self {
        let policy = split_policy(shoe, pair_value, rules, may_double);
        let p = pair_value as usize;
        let mut pair_prob = [0.0; MAX_SECOND_CARDS + 1];
        let available = (shoe.counts[p] as usize).min(MAX_SECOND_CARDS);
        for slot in &mut pair_prob[..available] {
            *slot = shoe.prob(p);
            shoe.take(p);
        }
        for _ in 0..available {
            shoe.put_back(p);
        }
        SplitHands {
            shoe,
            pair_value,
            policy,
            pair_prob,
            others: [None; MAX_SECOND_CARDS + 1],
            kept: [None; MAX_SECOND_CARDS + 1],
        }
    }

    /// EV of the whole split tree when the seat may hold up to `limit` hands and
    /// splits again whenever it can.
    ///
    /// The unseen cards are exchangeable, so a hand's value depends on the other
    /// hands only through what is known of their second cards.
    fn tree_value(&mut self, hands: u8, limit: u8) -> f64 {
        let mut shapes = [[[0.0; MAX_SECOND_CARDS]; MAX_SECOND_CARDS]; MAX_SECOND_CARDS];
        split_shapes(2, hands + 1, limit, (0, 0, 0), &mut shapes);

        let mut ev = 0.0;
        for (pairs, by_others) in shapes.iter().enumerate() {
            let pairs_chance: f64 = self.pair_prob[..pairs].iter().product();
            if pairs_chance == 0.0 {
                continue;
            }
            for (others, by_kept) in by_others.iter().enumerate() {
                for (kept, &sequences) in by_kept.iter().enumerate() {
                    if sequences == 0.0 {
                        continue;
                    }
                    let mut hands_ev = 0.0;
                    if others > 0 {
                        hands_ev += others as f64 * self.given_others(others - 1, pairs, false);
                    }
                    if kept > 0 {
                        hands_ev += kept as f64 * self.given_others(others, pairs, true);
                    }
                    ev += sequences * pairs_chance * hands_ev;
                }
            }
        }
        ev
    }

    /// Value of one hand, times the chance that `others` more second cards are
    /// not of the pair's value: E[X; not A] = E[X] - E[X; A], once per card.
    fn given_others(&mut self, others: usize, taken: usize, kept: bool) -> f64 {
        if others == 0 {
            return self.hand_value(taken, kept);
        }
        let all = self.given_others(others - 1, taken, kept);
        match self.pair_prob[taken] {
            0.0 => all,
            p => all - p * self.given_others(others - 1, taken + 1, kept),
        }
    }

    fn hand_value(&mut self, taken: usize, kept: bool) -> f64 {
        let slot = if kept { self.kept[taken] } else { self.others[taken] };
        if let Some(ev) = slot {
            return ev;
        }
        let p = self.pair_value as usize;
        if (self.shoe.counts[p] as usize) < taken {
            return 0.0; // cannot happen, so it has no weight
        }
        for _ in 0..taken {
            self.shoe.take(p);
        }
        let mut evs = KeyMap::default();
        let ev = if kept {
            let others_took = (taken as u64 - 1) * unit(p);
            self.play(self.pair_value, others_took, &mut evs)
        } else {
            let others_took = taken as u64 * unit(p);
            let mut ev = 0.0;
            for v in (1..=10).filter(|&v| v != p) {
                let chance = self.shoe.prob(v);
                if chance > 0.0 {
                    self.shoe.take(v);
                    ev += chance * self.play(v as u8, others_took, &mut evs);
                    self.shoe.put_back(v);
                }
            }
            ev
        };
        for _ in 0..taken {
            self.shoe.put_back(p);
        }
        *(if kept { &mut self.kept[taken] } else { &mut self.others[taken] }) = Some(ev);
        ev
    }

    /// Play one two-card hand by the policy. `others_took` is the key of the
    /// cards that other hands took.
    fn play(&mut self, second: u8, others_took: u64, evs: &mut KeyMap<f64>) -> f64 {
        let hand = PlayerHand::split(self.pair_value, second);
        match self.policy.first[second as usize] {
            FirstPlay::Stand => self.shoe.stand(hand),
            FirstPlay::Double => self.shoe.double(hand),
            FirstPlay::Hit => hit_by_policy(self.shoe, hand, &self.policy.later, others_took, evs),
        }
    }
}

fn hit_by_policy(
    shoe: &mut Shoe,
    hand: PlayerHand,
    later: &KeyMap<(f64, bool)>,
    others_took: u64,
    evs: &mut KeyMap<f64>,
) -> f64 {
    if !shoe.can_draw() {
        return shoe.stand(hand);
    }
    let hits_on = |key: u64| matches!(later.get(&(key + others_took)), Some((_, true)));
    shoe.prepare_odds(|shoe, v| {
        let total = hand.with(v).total();
        total <= 21 && (total == 21 || !hits_on(shoe.key - unit(v as usize)))
    });
    shoe.draw(|shoe, v| {
        let hand = hand.with(v);
        if hand.total() >= 21 {
            return shoe.stand(hand);
        }
        if let Some(&ev) = evs.get(&shoe.key) {
            return ev;
        }
        let ev = if hits_on(shoe.key) {
            hit_by_policy(shoe, hand, later, others_took, evs)
        } else {
            shoe.stand(hand)
        };
        evs.insert(shoe.key, ev);
        ev
    })
}

/// The best way to play a single hand after the split, resplitting aside.
fn split_policy(shoe: &mut Shoe, pair_value: u8, rules: &Rules, may_double: bool) -> SplitPolicy {
    let mut first = [FirstPlay::Stand; NUM_VALUES];
    let mut later = KeyMap::default();
    let one_card_only = pair_value == 1 && !rules.hit_split_aces;
    for v in 1..=10u8 {
        let hand = PlayerHand::split(pair_value, v);
        if one_card_only || hand.total() == 21 || shoe.counts[v as usize] == 0 {
            continue;
        }
        shoe.take(v as usize);
        let mut best = shoe.stand(hand);
        let hit = shoe.hit(hand, &mut later);
        if hit > best {
            best = hit;
            first[v as usize] = FirstPlay::Hit;
        }
        let can_double = rules.double_after_split && rules.double_on.allows(hand.hard, hand.ace);
        if may_double && can_double && shoe.double(hand) > best {
            first[v as usize] = FirstPlay::Double;
        }
        shoe.put_back(v as usize);
    }
    SplitPolicy { first, later }
}

/// Most hands the seat can reach by splitting this pair. Aces need
/// `resplit_aces` to be split again, whether or not they can be hit.
fn split_limit(pair_value: u8, hands: u8, rules: &Rules) -> u8 {
    if pair_value == 1 && !rules.resplit_aces {
        hands + 1
    } else {
        rules.max_split_hands
    }
}

/// EV of splitting, for the better of resplitting whenever possible and never.
/// `extra_bets` is what the seat can still pay for, in bets.
fn split_value(shoe: &mut Shoe, pair_value: u8, hands: u8, extra_bets: f64, rules: &Rules) -> f64 {
    let limit = split_limit(pair_value, hands, rules);
    // Each hand of the tree but the first costs a bet, and so may a double on each.
    let most_bets = 2 * (limit - hands) + 1;
    if extra_bets < most_bets as f64 {
        return split_value_on_a_budget(shoe, pair_value, hands, limit, extra_bets as u8, rules);
    }
    let mut split = SplitHands::new(shoe, pair_value, rules, true);
    let once = split.tree_value(hands, hands + 1);
    if limit > hands + 1 {
        once.max(split.tree_value(hands, limit))
    } else {
        once
    }
}

/// `split_value` for a seat that cannot pay for every split and double: the best
/// of splitting into at most so many hands, each time doubling only if there is
/// a bet left for every hand of the tree. The real seat can do slightly better,
/// by doubling the first hands that ask for it. [FR-BET-007]
fn split_value_on_a_budget(
    shoe: &mut Shoe,
    pair_value: u8,
    hands: u8,
    limit: u8,
    bets: u8,
    rules: &Rules,
) -> f64 {
    let mut best = f64::NEG_INFINITY;
    for may_double in [false, true] {
        let mut split = SplitHands::new(shoe, pair_value, rules, may_double);
        for most_hands in hands + 1..=limit {
            let splits = most_hands - hands;
            let doubles = if may_double { splits + 1 } else { 0 };
            if splits + doubles <= bets {
                best = best.max(split.tree_value(hands, most_hands));
            }
        }
    }
    best
}

// ---------------------------------------------------------------------------
// Public interface
// ---------------------------------------------------------------------------

/// Expected net, in initial bets, of each legal action.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ActionValues([Option<f64>; Action::ALL.len()]);

impl ActionValues {
    /// `None` if the action is not legal.
    pub fn get(&self, action: Action) -> Option<f64> {
        self.0[action as usize]
    }

    /// The action worth most. Ties go to the first of Stand, Hit, Double, Split,
    /// Surrender.
    pub fn best(&self) -> Option<(Action, f64)> {
        const ORDER: [Action; 5] =
            [Action::Stand, Action::Hit, Action::Double, Action::Split, Action::Surrender];
        let mut best: Option<(Action, f64)> = None;
        for action in ORDER {
            if let Some(ev) = self.get(action) {
                if best.is_none_or(|(_, top)| ev > top) {
                    best = Some((action, ev));
                }
            }
        }
        best
    }
}

/// Dealer odds kept between decisions: a hand's later decisions reuse most of
/// them. They depend only on the key, so keeping them never changes a result.
#[derive(Default)]
struct OddsCache {
    up: u8,
    by_composition: KeyMap<DealerOdds>,
}

const MAX_CACHED_ODDS: usize = 20_000;

/// Computes the EV of every legal action from the unseen composition. [FR-STRAT-026]
pub struct CounterEv {
    rules: Rules,
    /// The seat's own insurance answer; `None` insures when it pays.
    insurance: Option<InsuranceSetting>,
    dealer: Arc<DealerTable>,
    cache: OddsCache,
}

impl Clone for CounterEv {
    /// The clone starts with an empty cache: look-ahead clones strategies often.
    fn clone(&self) -> Self {
        CounterEv {
            rules: self.rules.clone(),
            insurance: self.insurance,
            dealer: Arc::clone(&self.dealer),
            cache: OddsCache::default(),
        }
    }
}

impl CounterEv {
    pub fn new(rules: &Rules) -> Self {
        Self::with_insurance(rules, None)
    }

    pub fn with_insurance(rules: &Rules, insurance: Option<InsuranceSetting>) -> Self {
        // Under ENHC with every bet lost to a blackjack, doubling and splitting
        // risk more, so blackjack stays among the dealer's outcomes. Otherwise
        // the play is valued given no blackjack.
        let dealer = DealerTable::shared(rules.dealer_hits_soft_17, loses_all_bets(rules));
        CounterEv { rules: rules.clone(), insurance, dealer, cache: OddsCache::default() }
    }

    /// Whether this decision is the early-surrender offer, made before the peek.
    /// Under the early rules surrender is legal at no other time.
    fn is_early_offer(&self, view: &DecisionView) -> bool {
        view.allowed.is_allowed(Action::Surrender)
            && matches!(self.rules.surrender, SurrenderRule::EarlyAll | SurrenderRule::EarlyExceptAce)
    }

    /// EV of each legal action.
    ///
    /// After a peek the values are given no dealer blackjack. At an
    /// early-surrender offer they are taken before the peek, and those of the
    /// other actions, which all decline, include the insurance bet the seat will
    /// be offered next, as far as it takes it. Under ENHC with `original_bet_only`, the one bet the
    /// seat loses to a blackjack is counted in full for each of its hands.
    pub fn action_values(&mut self, view: &DecisionView) -> ActionValues {
        let up = view.dealer_up.value();
        if self.cache.up != up || self.cache.by_composition.len() > MAX_CACHED_ODDS {
            self.cache.up = up;
            self.cache.by_composition.clear();
        }
        let counts = view.remaining_by_value;
        let total: u32 = counts[1..].iter().map(|&n| n as u32).sum();
        let partner = blackjack_partner(up);
        let mut shoe = Shoe {
            dealer: &self.dealer,
            odds: &mut self.cache.by_composition,
            counts,
            total,
            key: composition_key(&counts),
            up,
            not_hole: if loses_all_bets(&self.rules) { 0 } else { partner },
        };

        let hand = PlayerHand { hard: view.hard_total, ace: view.is_soft };
        let mut values = [None; Action::ALL.len()];
        let mut set = |action: Action, ev: f64| values[action as usize] = Some(ev);
        let allowed = |flag| view.allowed.contains(flag);
        if allowed(AllowedActions::STAND) {
            set(Action::Stand, shoe.stand(hand));
        }
        if allowed(AllowedActions::HIT) {
            set(Action::Hit, shoe.hit(hand, &mut KeyMap::default()));
        }
        if allowed(AllowedActions::DOUBLE) {
            set(Action::Double, shoe.double(hand));
        }
        if allowed(AllowedActions::SPLIT) {
            let pair_value = view.cards[0].value();
            set(Action::Split, split_value(&mut shoe, pair_value, view.num_hands, view.extra_bets, &self.rules));
        }

        // Put back the chance of a blackjack where it is still open.
        let us_peek = self.rules.hole_card == HoleCardRule::UsPeek;
        let before_peek = us_peek && self.is_early_offer(view);
        let one_bet_lost = !us_peek && self.rules.enhc_lose == EnhcLose::OriginalBetOnly;
        if (before_peek || one_bet_lost) && partner != 0 && total > 0 {
            let p = counts[partner as usize] as f64 / total as f64;
            let taken = match self.insurance {
                _ if !(before_peek && up == 1 && self.rules.insurance_offered) => 0.0,
                _ if view.extra_bets < 0.5 => 0.0, // cannot fund it [FR-BET-007]
                Some(InsuranceSetting::Never) => 0.0,
                Some(InsuranceSetting::Always) => 1.0,
                Some(InsuranceSetting::Probability(chance)) => chance,
                None => f64::from(insurance_pays(&counts)),
            };
            let insurance = taken * (1.5 * p - 0.5);
            for ev in values.iter_mut().flatten() {
                *ev = (1.0 - p) * *ev - p + insurance;
            }
        }
        if allowed(AllowedActions::SURRENDER) {
            values[Action::Surrender as usize] = Some(-0.5);
        }
        ActionValues(values)
    }

    /// EV of declining and of taking insurance or even money, in initial bets.
    /// Insurance is valued as a bet of its own, so without the hand itself: declining
    /// it is worth 0. [FR-IO-022]
    pub fn insurance_values(&self, view: &InsuranceView, is_even_money: bool) -> (f64, f64) {
        let total: u32 = view.remaining_by_value[1..].iter().map(|&n| n as u32).sum();
        let blackjack = view.remaining_by_value[10] as f64 / total as f64;
        if is_even_money {
            ((1.0 - blackjack) * self.rules.blackjack_payout, 1.0)
        } else {
            (0.0, 1.5 * blackjack - 0.5)
        }
    }
}

fn loses_all_bets(rules: &Rules) -> bool {
    rules.hole_card == HoleCardRule::Enhc && rules.enhc_lose == EnhcLose::All
}

/// Whether insurance has a positive EV: more than a third of the unseen cards
/// are tens. [FR-STRAT-026]
pub fn insurance_pays(counts: &Counts) -> bool {
    let total: u32 = counts[1..].iter().map(|&n| n as u32).sum();
    3 * counts[10] as u32 > total
}

/// Whether even money beats playing on for the blackjack payout, which a dealer
/// blackjack turns into a push. [FR-STRAT-026]
pub fn even_money_pays(counts: &Counts, blackjack_payout: f64) -> bool {
    let total: u32 = counts[1..].iter().map(|&n| n as u32).sum();
    (total - counts[10] as u32) as f64 * blackjack_payout < total as f64
}

#[cfg(test)]
#[path = "counter_ev_tests.rs"]
mod tests;
