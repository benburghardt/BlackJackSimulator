// [FR-STRAT-010] [FR-STRAT-011] [NFR-STRAT-002]

use std::collections::HashMap;

use bj_core::rules::{DoubleOn, EnhcLose, HoleCardRule, Rules, SurrenderRule};

use crate::cell::CellCode;

// ---------------------------------------------------------------------------
// Composition — shoe state for EV calculation
// ---------------------------------------------------------------------------

/// Card composition of the remaining shoe, indexed by value 1..=10 (index 0 unused).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Composition(pub [u16; 11]);

impl Composition {
    /// Build a full-shoe composition for the given number of decks.
    pub fn full_shoe(decks: u8) -> Self {
        let d = decks as u16;
        let mut c = [0u16; 11];
        // Ace
        c[1] = 4 * d;
        // 2–9: 4 each per deck
        for slot in &mut c[2..=9] {
            *slot = 4 * d;
        }
        // 10-value: 16 per deck (T, J, Q, K)
        c[10] = 16 * d;
        Composition(c)
    }

    /// Total cards remaining.
    #[inline]
    pub fn total(&self) -> u16 {
        self.0[1..].iter().sum()
    }

    /// Remove one card of the given value. Panics if count is zero.
    #[inline]
    pub fn remove(&mut self, v: usize) {
        debug_assert!((1..=10).contains(&v));
        debug_assert!(self.0[v] > 0, "cannot remove value {v}: count is 0");
        self.0[v] -= 1;
    }

    /// Add one card of the given value back.
    #[inline]
    pub fn add(&mut self, v: usize) {
        debug_assert!((1..=10).contains(&v));
        self.0[v] += 1;
    }

    /// Probability of drawing a card of value `v`.
    #[inline]
    pub fn prob(&self, v: usize) -> f64 {
        let t = self.total();
        if t == 0 {
            return 0.0;
        }
        self.0[v] as f64 / t as f64
    }
}

// ---------------------------------------------------------------------------
// Dealer outcome distribution
// ---------------------------------------------------------------------------

/// Dealer final outcome probabilities.
/// Index 0 = total 17, 1 = 18, 2 = 19, 3 = 20, 4 = 21 (non-BJ), 5 = bust,
/// 6 = blackjack, which only a dealer who has not peeked can still have.
pub type DealerDist = [f64; 7];

/// Index of a dealer blackjack in `DealerDist`.
const BLACKJACK: usize = 6;

/// Dealer hand state for recursion.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct DealerState {
    hard_total: u8,
    has_ace: bool,
}

impl DealerState {
    /// Best total treating one ace as 11 if it doesn't bust.
    #[inline]
    fn best_total(self) -> u8 {
        if self.has_ace && self.hard_total + 10 <= 21 {
            self.hard_total + 10
        } else {
            self.hard_total
        }
    }

    /// Whether the best total uses the soft ace.
    #[inline]
    fn is_soft(self) -> bool {
        self.has_ace && self.hard_total + 10 <= 21
    }

    /// Add a card value to this state.
    fn add_card(self, v: u8) -> DealerState {
        DealerState {
            hard_total: self.hard_total + v,
            has_ace: self.has_ace || v == 1,
        }
    }
}

/// Cache key for dealer distribution memoization.
type DealerCacheKey = (Composition, DealerState);
pub type DealerCache = HashMap<DealerCacheKey, DealerDist>;

/// Compute the dealer outcome distribution for a given up-card.
///
/// `h17`: true if dealer hits soft 17.
/// `peek_no_bj`: true if the dealer has peeked and does NOT have blackjack.
///   When true and up==Ace, hole card cannot be 10; when up==10, hole card cannot be Ace.
pub fn dealer_dist(
    comp: &Composition,
    up_value: u8,
    h17: bool,
    peek_no_bj: bool,
    cache: &mut DealerCache,
) -> DealerDist {
    // Start state: dealer has just the up-card.
    let initial = DealerState {
        hard_total: up_value,
        has_ace: up_value == 1,
    };

    // For the hole card draw, we need to handle peek conditioning.
    // The hole card is the first card drawn after the up-card.
    let mut dist = [0.0f64; 7];
    let total = comp.total();
    if total == 0 {
        return dist;
    }

    for hole_v in 1u8..=10 {
        if comp.0[hole_v as usize] == 0 {
            continue;
        }

        let p_hole = comp.0[hole_v as usize] as f64 / total as f64;
        if is_blackjack(up_value, hole_v) {
            // A dealer who peeked can't have it; it is renormalized away below.
            if !peek_no_bj {
                dist[BLACKJACK] += p_hole;
            }
            continue;
        }
        let state_after_hole = initial.add_card(hole_v);

        // Remove hole card from composition for subsequent draws.
        let mut comp2 = comp.clone();
        comp2.remove(hole_v as usize);

        let sub = dealer_recurse(&comp2, state_after_hole, h17, cache);
        for i in 0..7 {
            dist[i] += p_hole * sub[i];
        }
    }

    // Renormalize for peek conditioning.
    if peek_no_bj {
        let sum: f64 = dist.iter().sum();
        if sum > 0.0 {
            for d in &mut dist {
                *d /= sum;
            }
        }
    }

    dist
}

#[inline]
fn is_blackjack(up_value: u8, hole_value: u8) -> bool {
    matches!((up_value, hole_value), (1, 10) | (10, 1))
}

/// Recursive dealer play from a given state (after hole card is known).
fn dealer_recurse(
    comp: &Composition,
    state: DealerState,
    h17: bool,
    cache: &mut DealerCache,
) -> DealerDist {
    let key = (comp.clone(), state);
    if let Some(cached) = cache.get(&key) {
        return *cached;
    }

    let best = state.best_total();

    // Check if dealer must stand.
    let must_stand = if best > 21 {
        false // bust — handled below
    } else if best >= 18 {
        true
    } else if best == 17 {
        // Stand on hard 17 always; stand on soft 17 only if !h17
        !(h17 && state.is_soft())
    } else {
        false
    };

    let dist = if best > 21 {
        // Bust
        let mut d = [0.0; 7];
        d[5] = 1.0;
        d
    } else if must_stand {
        // Standing at best total
        let mut d = [0.0; 7];
        let idx = (best - 17) as usize; // 17→0, 18→1, ..., 21→4
        d[idx] = 1.0;
        d
    } else {
        // Must draw
        let total = comp.total();
        if total == 0 {
            // No cards left — treat current total as final
            let mut d = [0.0; 7];
            if best > 21 {
                d[5] = 1.0;
            } else if best >= 17 {
                d[(best - 17) as usize] = 1.0;
            } else {
                // Below 17 but can't draw — forced to stand (edge case)
                d[5] = 1.0; // treat as bust for correctness
            }
            d
        } else {
            let mut d = [0.0; 7];
            for v in 1u8..=10 {
                if comp.0[v as usize] == 0 {
                    continue;
                }
                let p = comp.0[v as usize] as f64 / total as f64;
                let new_state = state.add_card(v);
                let mut comp2 = comp.clone();
                comp2.remove(v as usize);
                let sub = dealer_recurse(&comp2, new_state, h17, cache);
                for i in 0..7 {
                    d[i] += p * sub[i];
                }
            }
            d
        }
    };

    cache.insert(key, dist);
    dist
}

/// Dealer distribution when both up-card and hole-card are known. [FR-STRAT-015]
///
/// `comp` must already have the up-card and hole-card removed.
/// Used by oracle_hole, which sees the full dealer hand.
pub fn dealer_dist_known_hole(
    comp: &Composition,
    up_value: u8,
    hole_value: u8,
    h17: bool,
    cache: &mut DealerCache,
) -> DealerDist {
    if is_blackjack(up_value, hole_value) {
        let mut d = [0.0; 7];
        d[BLACKJACK] = 1.0;
        return d;
    }
    let initial = DealerState {
        hard_total: up_value + hole_value,
        has_ace: up_value == 1 || hole_value == 1,
    };
    dealer_recurse(comp, initial, h17, cache)
}

// ---------------------------------------------------------------------------
// Player EV calculations
// ---------------------------------------------------------------------------

/// Player hand state for EV recursion.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct PlayerState {
    pub hard_total: u8,
    pub is_soft: bool,
    pub num_cards: u8,
}

impl PlayerState {
    /// Best total (soft ace counts as 11 if doesn't bust).
    #[inline]
    pub fn best_total(self) -> u8 {
        if self.is_soft && self.hard_total + 10 <= 21 {
            self.hard_total + 10
        } else {
            self.hard_total
        }
    }

    /// Add a drawn card value, returning the new state.
    pub fn add_card(self, v: u8) -> PlayerState {
        PlayerState {
            hard_total: self.hard_total + v,
            is_soft: self.is_soft || v == 1,
            num_cards: self.num_cards + 1,
        }
    }
}

/// Cache key for player EV memoization.
/// Composition is fixed for basic strategy, so we key on (PlayerState, up_value).
type PlayerCacheKey = (PlayerState, u8);
pub type PlayerCache = HashMap<PlayerCacheKey, f64>;

/// EV of standing with the given player total against the dealer distribution.
pub fn ev_stand(player_total: u8, dd: &DealerDist) -> f64 {
    let mut ev = 0.0;
    for (i, &p) in dd.iter().enumerate().take(5) {
        let dealer_total = 17 + i as u8;
        if player_total > dealer_total {
            ev += p; // win
        } else if player_total < dealer_total {
            ev -= p; // lose
        }
        // push: 0
    }
    // Dealer bust → player wins (unless player already busted, handled by caller)
    ev += dd[5];
    // A dealer blackjack beats every hand asked to act, 21 included.
    ev - dd[BLACKJACK]
}

/// EV of hitting, with optimal play afterward.
///
/// The composition is NOT updated when the player draws (per SPEC convention
/// for basic strategy: fixed composition throughout).
pub fn ev_hit(
    player: PlayerState,
    comp: &Composition,
    dd: &DealerDist,
    rules: &Rules,
    player_cache: &mut PlayerCache,
) -> f64 {
    let total = comp.total();
    if total == 0 {
        return -1.0;
    }

    let mut ev = 0.0;
    for v in 1u8..=10 {
        if comp.0[v as usize] == 0 {
            continue;
        }
        let p = comp.0[v as usize] as f64 / total as f64;
        let new_state = player.add_card(v);
        let new_best = new_state.best_total();

        if new_best > 21 {
            ev -= p; // bust
        } else {
            // Player chooses optimally: max of stand, hit (and double if first two cards)
            let stand_ev = ev_stand(new_best, dd);
            let hit_ev = ev_hit_cached(new_state, comp, dd, rules, player_cache);
            ev += p * stand_ev.max(hit_ev);
        }
    }
    ev
}

/// Cached version of ev_hit for recursion.
fn ev_hit_cached(
    player: PlayerState,
    comp: &Composition,
    dd: &DealerDist,
    rules: &Rules,
    cache: &mut PlayerCache,
) -> f64 {
    let best = player.best_total();
    // Can't hit if at 21
    if best == 21 {
        return ev_stand(21, dd); // already at 21, standing is forced
    }

    let up_value = 0u8; // placeholder — not used in cache key for basic mode
    let key = (player, up_value);
    if let Some(&cached) = cache.get(&key) {
        return cached;
    }

    let result = ev_hit(player, comp, dd, rules, cache);
    cache.insert(key, result);
    result
}

/// What the rules give back when the dealer has a blackjack under
/// `original_bet_only`: the bet a double or split added. [FR-ENGINE-005]
fn added_bet_refund(dd: &DealerDist, rules: &Rules) -> f64 {
    match rules.enhc_lose {
        EnhcLose::All => 0.0,
        EnhcLose::OriginalBetOnly => dd[BLACKJACK],
    }
}

/// EV of doubling down: draw exactly one card, 2× the outcome.
pub fn ev_double(
    player: PlayerState,
    comp: &Composition,
    dd: &DealerDist,
    rules: &Rules,
) -> f64 {
    let total = comp.total();
    if total == 0 {
        return -2.0;
    }

    let mut ev = 0.0;
    for v in 1u8..=10 {
        if comp.0[v as usize] == 0 {
            continue;
        }
        let p = comp.0[v as usize] as f64 / total as f64;
        let new_state = player.add_card(v);
        let new_best = new_state.best_total();

        if new_best > 21 {
            ev += p * (-2.0); // bust, lose 2 units
        } else {
            ev += p * 2.0 * ev_stand(new_best, dd);
        }
    }
    ev + added_bet_refund(dd, rules)
}

/// EV of surrender: always -0.5.
#[inline]
pub fn ev_surrender() -> f64 {
    -0.5
}

/// Value of surrendering as the first action, comparable with the other action
/// EVs, or `None` if the rules never offer it against this up-card.
///
/// Under US peek the other EVs assume the dealer has peeked and has no
/// blackjack. Early surrender is chosen before the peek, where any other choice
/// `a` is really worth `(1 - p) * EV(a) - p`, with `p` the chance of a dealer
/// blackjack. Surrender's flat -0.5 is put on the same scale by solving
/// `(1 - p) * x - p = -0.5`. Under ENHC there is no peek: the other EVs
/// include a dealer blackjack, and late surrender is never offered.
/// [FR-STRAT-011]
fn surrender_value(comp: &Composition, up_value: u8, rules: &Rules) -> Option<f64> {
    match rules.surrender {
        SurrenderRule::None => return None,
        SurrenderRule::EarlyExceptAce if up_value == 1 => return None,
        SurrenderRule::Late if rules.hole_card == HoleCardRule::Enhc => return None,
        SurrenderRule::Late => return Some(ev_surrender()),
        SurrenderRule::EarlyAll | SurrenderRule::EarlyExceptAce => {}
    }
    let p_blackjack = match up_value {
        1 if rules.hole_card == HoleCardRule::UsPeek => comp.prob(10),
        10 if rules.hole_card == HoleCardRule::UsPeek => comp.prob(1),
        _ => 0.0,
    };
    Some((ev_surrender() + p_blackjack) / (1.0 - p_blackjack))
}

/// Whether doubling is allowed on a given hard total per the rules.
fn double_allowed_for_total(hard_total: u8, _is_soft: bool, rules: &Rules) -> bool {
    match rules.double_on {
        DoubleOn::AnyTwo => true,
        DoubleOn::NineToEleven => {
            let ht = hard_total;
            (9..=11).contains(&ht)
        }
        DoubleOn::TenEleven => {
            let ht = hard_total;
            (10..=11).contains(&ht)
        }
    }
}

/// Collected EVs for all actions on a hand.
#[derive(Debug, Clone)]
pub struct ActionEvs {
    pub stand: f64,
    pub hit: f64,
    pub double: Option<f64>,
    /// See `surrender_value`: not always -0.5.
    pub surrender: Option<f64>,
}

impl ActionEvs {
    /// Add `weight` times another hand's EVs, for averaging over the hands that
    /// share a chart cell. Start from `ActionEvs::ZERO`.
    pub fn add_weighted(&mut self, other: &ActionEvs, weight: f64) {
        let add = |a: Option<f64>, b: Option<f64>| Some(a.unwrap_or(0.0) + weight * b?);
        self.stand += weight * other.stand;
        self.hit += weight * other.hit;
        self.double = add(self.double, other.double);
        self.surrender = add(self.surrender, other.surrender);
    }

    pub const ZERO: ActionEvs = ActionEvs { stand: 0.0, hit: 0.0, double: None, surrender: None };

    /// Cell code of the best action, with the better of hit and stand to fall
    /// back on.
    pub fn best_code(&self) -> CellCode {
        let hit_over_stand = self.hit >= self.stand;
        let mut best_ev = self.stand;
        let mut code = CellCode::S;

        if self.hit > best_ev {
            best_ev = self.hit;
            code = CellCode::H;
        }
        if let Some(dbl) = self.double.filter(|&dbl| dbl > best_ev) {
            best_ev = dbl;
            code = if hit_over_stand { CellCode::Dh } else { CellCode::Ds };
        }
        if self.surrender.is_some_and(|surr| surr > best_ev) {
            code = if hit_over_stand { CellCode::Rh } else { CellCode::Rs };
        }
        code
    }
}

/// EVs of every action but splitting on a two-card hand.
pub fn action_evs(
    player: PlayerState,
    comp: &Composition,
    up_value: u8,
    dd: &DealerDist,
    rules: &Rules,
    player_cache: &mut PlayerCache,
) -> ActionEvs {
    let two_cards = player.num_cards == 2;
    let can_double =
        two_cards && double_allowed_for_total(player.hard_total, player.is_soft, rules);
    ActionEvs {
        stand: ev_stand(player.best_total(), dd),
        hit: ev_hit(player, comp, dd, rules, player_cache),
        double: can_double.then(|| ev_double(player, comp, dd, rules)),
        surrender: if two_cards { surrender_value(comp, up_value, rules) } else { None },
    }
}

/// EV of splitting a pair.
///
/// Approximation: EV of one post-split hand × 2.
/// Post-split 21 is NOT blackjack (pays 1:1).
pub fn ev_split(
    pair_value: u8,
    comp: &Composition,
    _up_value: u8,
    dd: &DealerDist,
    rules: &Rules,
    player_cache: &mut PlayerCache,
) -> f64 {
    let total = comp.total();
    if total == 0 {
        return -2.0;
    }

    let mut one_hand_ev = 0.0;

    // For each possible second card drawn to the post-split hand:
    for v in 1u8..=10 {
        if comp.0[v as usize] == 0 {
            continue;
        }
        let p = comp.0[v as usize] as f64 / total as f64;

        // Build the post-split two-card hand: pair_value + v
        let ps = PlayerState {
            hard_total: pair_value + v,
            is_soft: pair_value == 1 || v == 1,
            num_cards: 2,
        };
        let best = ps.best_total();

        if pair_value == 1 && !rules.hit_split_aces {
            // Split aces, can't hit: auto-stand
            one_hand_ev += p * ev_stand(best, dd);
        } else {
            // Compute best action EV for this post-split hand.
            // Doubling may not be available if !DAS.
            let stand_ev = ev_stand(best, dd);
            let hit_ev = ev_hit(ps, comp, dd, rules, player_cache);

            let can_double = rules.double_after_split
                && double_allowed_for_total(ps.hard_total, ps.is_soft, rules);
            let double_ev = if can_double {
                Some(ev_double(ps, comp, dd, rules))
            } else {
                None
            };

            let mut best_ev = stand_ev.max(hit_ev);
            if let Some(dbl) = double_ev {
                best_ev = best_ev.max(dbl);
            }

            one_hand_ev += p * best_ev;
        }
    }

    // Two hands
    one_hand_ev * 2.0 + added_bet_refund(dd, rules)
}

/// Determine the cell code for a pair, comparing split EV vs best non-split action.
pub fn pair_cell_code(
    pair_value: u8,
    comp: &Composition,
    up_value: u8,
    dd: &DealerDist,
    rules: &Rules,
    player_cache: &mut PlayerCache,
) -> CellCode {
    // The non-split hand: pair treated as a regular hand
    let player = PlayerState {
        hard_total: pair_value * 2,
        is_soft: pair_value == 1,
        num_cards: 2,
    };

    let non_split_evs = action_evs(player, comp, up_value, dd, rules, player_cache);

    let split_ev = ev_split(pair_value, comp, up_value, dd, rules, player_cache);

    // Best EV of playing the hand without splitting
    let mut best_non_split = non_split_evs.stand.max(non_split_evs.hit);
    if let Some(dbl) = non_split_evs.double {
        best_non_split = best_non_split.max(dbl);
    }

    // Also compute split EV with DAS disabled to determine P vs Ph.
    let split_ev_no_das = if rules.double_after_split {
        // Recalculate with DAS=false
        let mut rules_no_das = rules.clone();
        rules_no_das.double_after_split = false;
        ev_split(pair_value, comp, up_value, dd, &rules_no_das, &mut PlayerCache::new())
    } else {
        split_ev // DAS already disabled
    };

    // Decision logic:
    // 1. If surrender is best overall:
    if let Some(surr_ev) = non_split_evs.surrender {
        if surr_ev > split_ev && surr_ev > best_non_split {
            if split_ev > best_non_split {
                return CellCode::Rp; // Surrender best, split second
            } else if non_split_evs.hit >= non_split_evs.stand {
                return CellCode::Rh;
            } else {
                return CellCode::Rs;
            }
        }
    }

    // 2. If split is best:
    if split_ev > best_non_split {
        if rules.double_after_split && split_ev_no_das <= best_non_split {
            // Split only worthwhile with DAS
            return CellCode::Ph;
        }
        return CellCode::P;
    }

    // 3. Otherwise use non-split code
    non_split_evs.best_code()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composition_full_shoe_total() {
        let c = Composition::full_shoe(1);
        assert_eq!(c.total(), 52);
        let c6 = Composition::full_shoe(6);
        assert_eq!(c6.total(), 312);
    }

    #[test]
    fn composition_probs_sum_to_one() {
        let c = Composition::full_shoe(6);
        let sum: f64 = (1..=10).map(|v| c.prob(v)).sum();
        assert!((sum - 1.0).abs() < 1e-12);
    }

    #[test]
    fn composition_remove_add_roundtrip() {
        let mut c = Composition::full_shoe(2);
        let orig = c.clone();
        c.remove(5);
        c.add(5);
        assert_eq!(c, orig);
    }

    #[test]
    fn composition_counts() {
        let c = Composition::full_shoe(1);
        assert_eq!(c.0[1], 4);  // Aces
        assert_eq!(c.0[5], 4);  // Fives
        assert_eq!(c.0[10], 16); // Tens
    }

    #[test]
    fn dealer_dist_sums_to_one_s17() {
        let mut comp = Composition::full_shoe(6);
        // Remove up-card (say 6)
        comp.remove(6);
        let mut cache = DealerCache::new();
        let dd = dealer_dist(&comp, 6, false, true, &mut cache);
        let sum: f64 = dd.iter().sum();
        assert!((sum - 1.0).abs() < 1e-10, "S17 dealer dist sums to {sum}");
    }

    #[test]
    fn dealer_dist_sums_to_one_h17() {
        let mut comp = Composition::full_shoe(6);
        comp.remove(6);
        let mut cache = DealerCache::new();
        let dd = dealer_dist(&comp, 6, true, true, &mut cache);
        let sum: f64 = dd.iter().sum();
        assert!((sum - 1.0).abs() < 1e-10, "H17 dealer dist sums to {sum}");
    }

    #[test]
    fn dealer_dist_sums_to_one_all_up_cards() {
        for up in 1u8..=10 {
            let mut comp = Composition::full_shoe(6);
            comp.remove(up as usize);
            let mut cache = DealerCache::new();
            let dd = dealer_dist(&comp, up, false, up == 1 || up == 10, &mut cache);
            let sum: f64 = dd.iter().sum();
            assert!(
                (sum - 1.0).abs() < 1e-10,
                "S17 up={up} dealer dist sums to {sum}"
            );
        }
    }

    #[test]
    fn ev_stand_21_vs_all() {
        // Player 21 beats 17-20, pushes 21, beats bust
        let dd = [0.2, 0.2, 0.2, 0.2, 0.1, 0.1, 0.0]; // 17,18,19,20,21,bust
        let ev = ev_stand(21, &dd);
        // Wins vs 17,18,19,20 (+0.8), pushes 21 (0), wins bust (+0.1)
        assert!((ev - 0.9).abs() < 1e-12);
    }

    #[test]
    fn ev_stand_17_vs_all() {
        let dd = [0.2, 0.2, 0.2, 0.2, 0.1, 0.1, 0.0];
        let ev = ev_stand(17, &dd);
        // Pushes 17, loses 18,19,20,21 (-0.7), wins bust (+0.1) = -0.6
        assert!((ev - (-0.6)).abs() < 1e-12);
    }

    #[test]
    fn ev_surrender_is_minus_half() {
        assert!((ev_surrender() - (-0.5)).abs() < 1e-12);
    }

    /// With no hole card, every bet on the table meets a dealer blackjack with
    /// probability `p`; otherwise the hand goes as if the dealer had peeked. So
    /// `EV = (1 - p) * EV(peeked) - p * (bets lost)`, whatever the player draws.
    /// [FR-STRAT-011] [FR-ENGINE-005]
    #[test]
    fn enhc_dealer_blackjack_takes_the_bets_the_rules_say() {
        let hand = |hard_total, is_soft| PlayerState { hard_total, is_soft, num_cards: 2 };
        for up in [1u8, 10] {
            for enhc_lose in [EnhcLose::All, EnhcLose::OriginalBetOnly] {
                let rules = Rules {
                    hole_card: HoleCardRule::Enhc,
                    enhc_lose,
                    double_after_split: false,
                    ..Rules::default()
                };
                let mut comp = Composition::full_shoe(6);
                comp.remove(up as usize);
                let mut cache = DealerCache::new();
                let peeked = dealer_dist(&comp, up, false, true, &mut cache);
                let enhc = dealer_dist(&comp, up, false, false, &mut cache);
                let p = comp.prob(if up == 1 { 10 } else { 1 });

                let check = |name: &str, enhc: f64, peeked: f64, lost: f64| {
                    let want = (1.0 - p) * peeked - p * lost;
                    assert!((enhc - want).abs() < 1e-12, "{name} vs {up} {enhc_lose:?}: {enhc}, want {want}");
                };
                let extra = if enhc_lose == EnhcLose::All { 2.0 } else { 1.0 };
                check("stand on 21", ev_stand(21, &enhc), ev_stand(21, &peeked), 1.0);
                let hit = |dd| ev_hit(hand(16, false), &comp, dd, &rules, &mut PlayerCache::new());
                check("hit 16", hit(&enhc), hit(&peeked), 1.0);
                let double = |dd| ev_double(hand(11, false), &comp, dd, &rules);
                check("double 11", double(&enhc), double(&peeked), extra);
                let split = |dd| ev_split(8, &comp, up, dd, &rules, &mut PlayerCache::new());
                check("split 8s", split(&enhc), split(&peeked), extra);
            }
        }
    }
}
