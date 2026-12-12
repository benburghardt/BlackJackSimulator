use rand::Rng;
use serde::{Deserialize, Serialize};

use crate::card::{Card, NUM_RANKS, NUM_VALUES};

/// A shoe of cards supporting deal, shuffle, cut card, and burn. [FR-ENGINE-002]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Shoe {
    cards: Vec<Card>,
    position: usize,
    num_decks: u8,
    cut_position: usize,
    /// Per-value remaining counts, indexed by card value 1..=10.
    remaining: [u16; NUM_VALUES],
}

impl Shoe {
    /// Create a new shoe with the given number of decks and penetration.
    pub fn new(num_decks: u8, penetration: f64) -> Self {
        let total = num_decks as usize * 52;
        let cut_position = (total as f64 * penetration) as usize;
        let mut shoe = Shoe {
            cards: Vec::with_capacity(total),
            position: 0,
            num_decks,
            cut_position,
            remaining: [0; NUM_VALUES],
        };
        shoe.fill();
        shoe
    }

    /// Build a stacked shoe from an explicit card order (for deterministic tests). [FR-ENGINE-008]
    /// Cards are dealt front-to-back: `order[0]` is dealt first.
    pub fn from_order(order: Vec<Card>) -> Self {
        let mut remaining = [0u16; NUM_VALUES];
        for &c in &order {
            remaining[c.value() as usize] += 1;
        }
        Shoe {
            cut_position: order.len(), // no cut card — deal the whole thing
            cards: order,
            position: 0,
            num_decks: 0,
            remaining,
        }
    }

    /// Fill the shoe with `num_decks` standard decks, unshuffled.
    fn fill(&mut self) {
        self.cards.clear();
        self.remaining = [0; NUM_VALUES];
        for _ in 0..self.num_decks {
            for rank in 0..NUM_RANKS as u8 {
                let c = Card::new(rank);
                self.cards.push(c);
                self.remaining[c.value() as usize] += 1;
            }
        }
        // Each rank appears `num_decks` times, but we pushed once per rank per
        // deck. A standard deck has 4 of each rank, so we need 4× per deck.
        // Fix: push 4 copies of each rank per deck.
        self.cards.clear();
        self.remaining = [0; NUM_VALUES];
        for _ in 0..self.num_decks {
            for rank in 0..NUM_RANKS as u8 {
                for _ in 0..4 {
                    let c = Card::new(rank);
                    self.cards.push(c);
                    self.remaining[c.value() as usize] += 1;
                }
            }
        }
        self.position = 0;
    }

    /// Fisher–Yates shuffle from the current position to the end.
    pub fn shuffle<R: Rng>(&mut self, rng: &mut R) {
        self.fill();
        let n = self.cards.len();
        for i in (1..n).rev() {
            let j = rng.gen_range(0..=i);
            self.cards.swap(i, j);
        }
    }

    /// Burn `n` cards face-down. They count as dealt but are NOT tracked
    /// in remaining counts (since they are unseen).
    pub fn burn(&mut self, n: u8) {
        for _ in 0..n {
            if self.position < self.cards.len() {
                // Don't update remaining — burn cards are unseen.
                self.position += 1;
            }
        }
    }

    /// Deal one card from the shoe.
    #[inline]
    pub fn deal(&mut self) -> Option<Card> {
        if self.position >= self.cards.len() {
            return None;
        }
        let card = self.cards[self.position];
        self.position += 1;
        let v = card.value() as usize;
        debug_assert!(self.remaining[v] > 0);
        self.remaining[v] -= 1;
        Some(card)
    }

    /// Whether the cut card has been reached (finish current round, then reshuffle).
    #[inline]
    pub fn cut_card_reached(&self) -> bool {
        self.position >= self.cut_position
    }

    /// Cards dealt so far (including burns).
    #[inline]
    pub fn cards_dealt(&self) -> usize {
        self.position
    }

    /// Cards remaining in the shoe.
    #[inline]
    pub fn cards_remaining(&self) -> usize {
        self.cards.len() - self.position
    }

    /// Total cards in the shoe.
    #[inline]
    pub fn total_cards(&self) -> usize {
        self.cards.len()
    }

    /// Per-value remaining counts. Index by card value (1..=10).
    /// Index 0 is unused.
    #[inline]
    pub fn remaining_by_value(&self) -> &[u16; NUM_VALUES] {
        &self.remaining
    }

    /// Number of decks (0 for a stacked shoe).
    #[inline]
    pub fn num_decks(&self) -> u8 {
        self.num_decks
    }

    /// Peek at the card at the given offset from the current position (0-indexed).
    /// Does not advance the position. Used by oracle strategies.
    #[inline]
    pub fn peek_at(&self, offset: usize) -> Option<Card> {
        self.cards.get(self.position + offset).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::*;
    use rand::SeedableRng;
    use rand_xoshiro::Xoshiro256PlusPlus;

    #[test]
    fn shoe_size() {
        let shoe = Shoe::new(6, 0.75);
        assert_eq!(shoe.total_cards(), 312);
        assert_eq!(shoe.cards_remaining(), 312);
    }

    #[test]
    fn from_order_deals_in_sequence() {
        let order = vec![
            Card::new(ACE),
            Card::new(TEN),
            Card::new(FIVE),
        ];
        let mut shoe = Shoe::from_order(order);
        assert_eq!(shoe.deal().unwrap(), Card::new(ACE));
        assert_eq!(shoe.deal().unwrap(), Card::new(TEN));
        assert_eq!(shoe.deal().unwrap(), Card::new(FIVE));
        assert!(shoe.deal().is_none());
    }

    #[test]
    fn remaining_counts_after_deal() {
        let order = vec![
            Card::new(ACE),
            Card::new(ACE),
            Card::new(TEN),
        ];
        let mut shoe = Shoe::from_order(order);
        assert_eq!(shoe.remaining_by_value()[1], 2); // two aces
        assert_eq!(shoe.remaining_by_value()[10], 1);

        shoe.deal(); // deal an ace
        assert_eq!(shoe.remaining_by_value()[1], 1);
    }

    #[test]
    fn burn_does_not_update_remaining() {
        let order = vec![
            Card::new(ACE),
            Card::new(TEN),
            Card::new(FIVE),
        ];
        let mut shoe = Shoe::from_order(order);
        let initial_ace_count = shoe.remaining_by_value()[1];
        shoe.burn(1); // burns the ace
        // Remaining should still show the ace as "remaining" since it's unseen
        assert_eq!(shoe.remaining_by_value()[1], initial_ace_count);
        assert_eq!(shoe.cards_dealt(), 1);
        assert_eq!(shoe.cards_remaining(), 2);
    }

    #[test]
    fn cut_card() {
        let mut shoe = Shoe::new(1, 0.5); // 52 cards, cut at 26
        let mut rng = Xoshiro256PlusPlus::seed_from_u64(42);
        shoe.shuffle(&mut rng);

        assert!(!shoe.cut_card_reached());
        for _ in 0..26 {
            shoe.deal();
        }
        assert!(shoe.cut_card_reached());
    }

    #[test]
    fn shuffle_deterministic() {
        let mut shoe1 = Shoe::new(6, 0.75);
        let mut shoe2 = Shoe::new(6, 0.75);
        let mut rng1 = Xoshiro256PlusPlus::seed_from_u64(123);
        let mut rng2 = Xoshiro256PlusPlus::seed_from_u64(123);
        shoe1.shuffle(&mut rng1);
        shoe2.shuffle(&mut rng2);

        for _ in 0..312 {
            assert_eq!(shoe1.deal(), shoe2.deal());
        }
    }

    #[test]
    fn all_cards_present_after_shuffle() {
        let mut shoe = Shoe::new(2, 0.75);
        let mut rng = Xoshiro256PlusPlus::seed_from_u64(42);
        shoe.shuffle(&mut rng);

        let mut counts = [0u32; NUM_RANKS];
        for _ in 0..104 {
            let c = shoe.deal().unwrap();
            counts[c.rank() as usize] += 1;
        }
        // 2 decks × 4 suits = 8 of each rank
        for &count in &counts {
            assert_eq!(count, 8);
        }
    }

    #[test]
    fn from_order_no_cut_card() {
        let order = vec![Card::new(ACE); 10];
        let shoe = Shoe::from_order(order);
        // cut_position = order.len(), so it's only reached when fully dealt
        assert!(!shoe.cut_card_reached());
    }
}
