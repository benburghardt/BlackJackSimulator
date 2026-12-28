use serde::{Deserialize, Serialize};

use crate::hand::Hand;
use crate::rules::{Rules, SurrenderRule};

/// A player action during hand play.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Action {
    Hit,
    Stand,
    Double,
    Split,
    Surrender,
}

impl Action {
    /// All action variants, for iteration.
    pub const ALL: [Action; 5] = [
        Action::Hit,
        Action::Stand,
        Action::Double,
        Action::Split,
        Action::Surrender,
    ];
}

/// A decision the caller supplies back to the state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Play(Action),
    Insurance(bool),
    EvenMoney(bool),
}

/// Bitmask of allowed actions for a hand. Serialized as the number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AllowedActions(u8);

impl AllowedActions {
    pub const HIT: u8 = 1 << 0;
    pub const STAND: u8 = 1 << 1;
    pub const DOUBLE: u8 = 1 << 2;
    pub const SPLIT: u8 = 1 << 3;
    pub const SURRENDER: u8 = 1 << 4;

    pub const EMPTY: Self = AllowedActions(0);

    #[inline]
    pub fn new(bits: u8) -> Self {
        AllowedActions(bits)
    }

    #[inline]
    pub fn bits(self) -> u8 {
        self.0
    }

    #[inline]
    pub fn contains(self, flag: u8) -> bool {
        self.0 & flag != 0
    }

    /// These actions less the flagged ones.
    #[inline]
    pub fn without(self, flags: u8) -> Self {
        AllowedActions(self.0 & !flags)
    }

    #[inline]
    pub fn is_allowed(self, action: Action) -> bool {
        self.contains(Self::flag_for(action))
    }

    #[inline]
    pub fn flag_for(action: Action) -> u8 {
        match action {
            Action::Hit => Self::HIT,
            Action::Stand => Self::STAND,
            Action::Double => Self::DOUBLE,
            Action::Split => Self::SPLIT,
            Action::Surrender => Self::SURRENDER,
        }
    }

    /// Compute allowed actions for a hand given the rules and game state.
    ///
    /// `can_surrender_now`: whether the surrender window is open (early or late,
    /// as determined by the table state machine).
    /// `num_hands`: how many hands the seat currently has (for split limit).
    pub fn compute(
        hand: &Hand,
        rules: &Rules,
        can_surrender_now: bool,
        num_hands: u8,
    ) -> Self {
        let mut bits = 0u8;

        // If the hand is bust or stood, no actions.
        if hand.is_bust() || hand.stood {
            return AllowedActions(bits);
        }

        // Hit and stand are (almost) always available on a live hand.
        bits |= Self::HIT | Self::STAND;

        // Split: exactly two cards of equal value, within split limit.
        if hand.cards.len() == 2 && hand.is_pair() && rules.splitting_allowed() {
            let within_limit = num_hands < rules.max_split_hands;
            // Splitting an ace that came from a split needs `resplit_aces`.
            let ace_resplit_ok =
                hand.cards[0].value() != 1 || !hand.is_split_hand || rules.resplit_aces;
            if within_limit && ace_resplit_ok {
                bits |= Self::SPLIT;
            }
        }

        // Split aces that can't be hit get one card: only standing is left, or
        // splitting a second ace again. [FR-ENGINE-007]
        if hand.from_split_aces && !rules.hit_split_aces && hand.cards.len() >= 2 {
            return AllowedActions(bits & (Self::STAND | Self::SPLIT));
        }

        // Double: only on first two cards, subject to DoubleOn restrictions.
        if hand.cards.len() == 2 && !hand.doubled {
            let can_double = if hand.is_split_hand && !rules.double_after_split {
                false
            } else {
                rules.double_on.allows(hand.hard_total(), hand.is_soft())
            };
            if can_double {
                bits |= Self::DOUBLE;
            }
        }

        // Surrender: only on initial two-card hand, not after a split.
        if can_surrender_now
            && hand.cards.len() == 2
            && !hand.is_split_hand
            && rules.surrender != SurrenderRule::None
        {
            bits |= Self::SURRENDER;
        }

        AllowedActions(bits)
    }
}

/// The actions by name, for messages.
impl std::fmt::Display for AllowedActions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<String> =
            Action::ALL.into_iter().filter(|a| self.is_allowed(*a)).map(|a| format!("{a:?}")).collect();
        f.write_str(&if names.is_empty() { "do nothing".into() } else { names.join(", ") })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::DoubleOn;
    use crate::card::{Card, ACE, FIVE, EIGHT, KING, SIX, TEN};

    fn make_hand(ranks: &[u8]) -> Hand {
        let mut h = Hand::new();
        for &r in ranks {
            h.push(Card::new(r));
        }
        h
    }

    #[test]
    fn basic_hit_stand() {
        let h = make_hand(&[FIVE, SIX]); // 11
        let rules = Rules::default();
        let aa = AllowedActions::compute(&h, &rules, false, 1);
        assert!(aa.is_allowed(Action::Hit));
        assert!(aa.is_allowed(Action::Stand));
    }

    #[test]
    fn double_on_two_cards() {
        let h = make_hand(&[FIVE, SIX]); // 11
        let rules = Rules::default();
        let aa = AllowedActions::compute(&h, &rules, false, 1);
        assert!(aa.is_allowed(Action::Double));
    }

    #[test]
    fn no_double_after_hit() {
        let mut h = make_hand(&[FIVE, SIX]);
        h.push(Card::new(FIVE)); // 3 cards
        let rules = Rules::default();
        let aa = AllowedActions::compute(&h, &rules, false, 1);
        assert!(!aa.is_allowed(Action::Double));
    }

    #[test]
    fn split_pair() {
        let h = make_hand(&[EIGHT, EIGHT]);
        let rules = Rules::default();
        let aa = AllowedActions::compute(&h, &rules, false, 1);
        assert!(aa.is_allowed(Action::Split));
    }

    #[test]
    fn split_ten_values() {
        // K-T is a pair (both value 10)
        let h = make_hand(&[KING, TEN]);
        let rules = Rules::default();
        let aa = AllowedActions::compute(&h, &rules, false, 1);
        assert!(aa.is_allowed(Action::Split));
    }

    #[test]
    fn no_split_at_limit() {
        let h = make_hand(&[EIGHT, EIGHT]);
        let rules = Rules::default(); // max_split_hands = 4
        // Already have 4 hands
        let aa = AllowedActions::compute(&h, &rules, false, 4);
        assert!(!aa.is_allowed(Action::Split));
    }

    #[test]
    fn surrender_requires_flag() {
        let h = make_hand(&[TEN, SIX]); // 16
        let mut rules = Rules::default();
        rules.surrender = SurrenderRule::Late;

        let aa_no = AllowedActions::compute(&h, &rules, false, 1);
        assert!(!aa_no.is_allowed(Action::Surrender));

        let aa_yes = AllowedActions::compute(&h, &rules, true, 1);
        assert!(aa_yes.is_allowed(Action::Surrender));
    }

    #[test]
    fn no_surrender_on_split_hand() {
        let mut h = make_hand(&[TEN, SIX]);
        h.is_split_hand = true;
        let mut rules = Rules::default();
        rules.surrender = SurrenderRule::Late;
        let aa = AllowedActions::compute(&h, &rules, true, 2);
        assert!(!aa.is_allowed(Action::Surrender));
    }

    #[test]
    fn split_aces_no_resplit() {
        let mut h = make_hand(&[ACE, ACE]);
        h.is_split_hand = true;
        let rules = Rules::default(); // resplit_aces = false
        let aa = AllowedActions::compute(&h, &rules, false, 2);
        assert!(!aa.is_allowed(Action::Split));
    }

    #[test]
    fn double_on_restricted() {
        let h = make_hand(&[FIVE, SIX]); // hard 11
        let mut rules = Rules::default();
        rules.double_on = DoubleOn::TenEleven;
        let aa = AllowedActions::compute(&h, &rules, false, 1);
        assert!(aa.is_allowed(Action::Double));

        let h2 = make_hand(&[FIVE, FIVE]); // hard 10
        let aa2 = AllowedActions::compute(&h2, &rules, false, 1);
        assert!(aa2.is_allowed(Action::Double));

        let h3 = make_hand(&[FIVE, ACE]); // hard 6, soft 16
        let aa3 = AllowedActions::compute(&h3, &rules, false, 1);
        assert!(!aa3.is_allowed(Action::Double));
    }
}
