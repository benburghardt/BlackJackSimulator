use serde::{Deserialize, Serialize};

use crate::card::Card;

/// Hi-Lo running and true count tracker.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HiLoCounter {
    running_count: i16,
}

impl HiLoCounter {
    pub fn new() -> Self {
        Self { running_count: 0 }
    }

    /// Reset the count (after a shuffle).
    #[inline]
    pub fn reset(&mut self) {
        self.running_count = 0;
    }

    /// Update for a seen card.
    #[inline]
    pub fn observe(&mut self, card: Card) {
        self.running_count += card.hi_lo() as i16;
    }

    /// The Hi-Lo running count.
    #[inline]
    pub fn running_count(&self) -> i16 {
        self.running_count
    }

    /// The true count: running count / decks remaining.
    #[inline]
    pub fn true_count(&self, cards_remaining: usize) -> f32 {
        let decks = cards_remaining as f32 / 52.0;
        if decks < 0.01 {
            0.0
        } else {
            self.running_count as f32 / decks
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::*;

    #[test]
    fn fresh_count_is_zero() {
        let c = HiLoCounter::new();
        assert_eq!(c.running_count(), 0);
    }

    #[test]
    fn low_cards_increase() {
        let mut c = HiLoCounter::new();
        for rank in [TWO, THREE, FOUR, FIVE, SIX] {
            c.observe(Card::new(rank));
        }
        assert_eq!(c.running_count(), 5);
    }

    #[test]
    fn high_cards_decrease() {
        let mut c = HiLoCounter::new();
        for rank in [TEN, JACK, QUEEN, KING, ACE] {
            c.observe(Card::new(rank));
        }
        assert_eq!(c.running_count(), -5);
    }

    #[test]
    fn neutral_cards() {
        let mut c = HiLoCounter::new();
        for rank in [SEVEN, EIGHT, NINE] {
            c.observe(Card::new(rank));
        }
        assert_eq!(c.running_count(), 0);
    }

    #[test]
    fn true_count_calculation() {
        let mut c = HiLoCounter::new();
        c.running_count = 10;
        // 104 cards remaining = 2 decks → TC = 5
        let tc = c.true_count(104);
        assert!((tc - 5.0).abs() < 0.01);
    }

    #[test]
    fn reset() {
        let mut c = HiLoCounter::new();
        c.observe(Card::new(TWO));
        c.reset();
        assert_eq!(c.running_count(), 0);
    }
}
