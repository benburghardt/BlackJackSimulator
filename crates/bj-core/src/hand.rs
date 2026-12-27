use serde::{Deserialize, Serialize};
use smallvec::SmallVec;

use crate::card::Card;

/// The cards of one hand, stored inline. Twenty is the most a player can hold:
/// ten aces, a two and eight aces make 20, and any further card ends the hand.
/// [NFR-ENGINE-001]
pub type HandCards = SmallVec<[Card; 20]>;

/// A player or dealer hand. [FR-ENGINE-003]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Hand {
    pub cards: HandCards,
    pub bet: f64,
    pub is_split_hand: bool,
    pub split_depth: u8,
    pub from_split_aces: bool,
    pub doubled: bool,
    pub surrendered: bool,
    pub stood: bool,
}

impl Hand {
    pub fn new() -> Self {
        Self {
            cards: SmallVec::new(),
            bet: 1.0,
            is_split_hand: false,
            split_depth: 0,
            from_split_aces: false,
            doubled: false,
            surrendered: false,
            stood: false,
        }
    }

    #[inline]
    pub fn push(&mut self, card: Card) {
        self.cards.push(card);
    }

    /// Sum of card values ignoring aces-as-11.
    #[inline]
    pub fn hard_total(&self) -> u8 {
        self.cards.iter().map(|c| c.value()).sum()
    }

    /// Best total: promotes one ace to 11 if it doesn't bust.
    #[inline]
    pub fn best_total(&self) -> u8 {
        let ht = self.hard_total();
        if self.has_ace() && ht + 10 <= 21 {
            ht + 10
        } else {
            ht
        }
    }

    /// Whether an ace is counted as 11 in `best_total`.
    #[inline]
    pub fn is_soft(&self) -> bool {
        self.has_ace() && self.hard_total() + 10 <= 21
    }

    /// Whether the hand has at least one ace.
    #[inline]
    fn has_ace(&self) -> bool {
        self.cards.iter().any(|c| c.value() == 1)
    }

    /// Exactly two cards of equal value.
    #[inline]
    pub fn is_pair(&self) -> bool {
        self.cards.len() == 2 && self.cards[0].value() == self.cards[1].value()
    }

    /// Natural blackjack: two cards totalling 21 and not from a split.
    #[inline]
    pub fn is_blackjack(&self) -> bool {
        self.cards.len() == 2 && self.best_total() == 21 && !self.is_split_hand
    }

    /// Total exceeds 21.
    #[inline]
    pub fn is_bust(&self) -> bool {
        self.best_total() > 21
    }

    /// Number of cards.
    #[inline]
    pub fn num_cards(&self) -> usize {
        self.cards.len()
    }

    /// True if the hand is finished (stood, busted, surrendered, or doubled).
    #[inline]
    pub fn is_resolved(&self) -> bool {
        self.stood || self.is_bust() || self.surrendered || self.doubled
    }
}

impl Default for Hand {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::*;

    fn hand(ranks: &[u8]) -> Hand {
        let mut h = Hand::new();
        for &r in ranks {
            h.push(Card::new(r));
        }
        h
    }

    #[test]
    fn hard_total_simple() {
        let h = hand(&[TEN, SIX]); // 10 + 7 (wait, SIX=5 → value 6)
        assert_eq!(h.hard_total(), 16);
        assert_eq!(h.best_total(), 16);
        assert!(!h.is_soft());
    }

    #[test]
    fn soft_hand() {
        let h = hand(&[ACE, SIX]); // 1 + 7 = 7, soft 17
        assert_eq!(h.hard_total(), 7);
        assert_eq!(h.best_total(), 17);
        assert!(h.is_soft());
    }

    #[test]
    fn soft_bust_becomes_hard() {
        // A + 6 + 8 = hard 15 (ace can't be 11: 11+7+9=27)
        let h = hand(&[ACE, SIX, EIGHT]);
        assert_eq!(h.hard_total(), 15);
        assert_eq!(h.best_total(), 15);
        assert!(!h.is_soft());
    }

    #[test]
    fn blackjack() {
        let h = hand(&[ACE, TEN]);
        assert!(h.is_blackjack());
        assert_eq!(h.best_total(), 21);

        let h2 = hand(&[ACE, KING]);
        assert!(h2.is_blackjack());
    }

    #[test]
    fn not_blackjack_after_split() {
        let mut h = hand(&[ACE, TEN]);
        h.is_split_hand = true;
        assert!(!h.is_blackjack());
        assert_eq!(h.best_total(), 21); // still 21, just not BJ
    }

    #[test]
    fn pair_by_value() {
        // K-T is a pair (both value 10)
        let h = hand(&[KING, TEN]);
        assert!(h.is_pair());

        // K-9 is not
        let h2 = hand(&[KING, NINE]);
        assert!(!h2.is_pair());
    }

    #[test]
    fn bust() {
        let h = hand(&[TEN, KING, FIVE]);
        assert!(h.is_bust());
        assert_eq!(h.best_total(), 25);
    }

    #[test]
    fn two_aces() {
        let h = hand(&[ACE, ACE]);
        // hard_total = 2, best_total = 12 (one ace as 11)
        assert_eq!(h.hard_total(), 2);
        assert_eq!(h.best_total(), 12);
        assert!(h.is_soft());
        assert!(h.is_pair());
    }

    #[test]
    fn resolved_states() {
        let mut h = hand(&[TEN, SIX]);
        assert!(!h.is_resolved());

        h.stood = true;
        assert!(h.is_resolved());

        let h2 = hand(&[TEN, KING, FIVE]);
        assert!(h2.is_resolved()); // bust

        let mut h3 = hand(&[TEN, SIX]);
        h3.surrendered = true;
        assert!(h3.is_resolved());
    }
}
