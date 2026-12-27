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
    /// The shoe was refilled from the discards, so it gets a full shuffle
    /// before the next round wherever its cut card is. [FR-ENGINE-009]
    refilled: bool,
    /// Per-value counts of the cards no player has seen, indexed by card value
    /// 1..=10. Includes burned cards and a face-down hole card, which have
    /// left the shoe.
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
            refilled: false,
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
            refilled: false,
            num_decks: 0,
            remaining,
        }
    }

    /// Put the cut card of a stacked shoe before card `position`. [FR-ENGINE-008]
    pub fn with_cut(mut self, position: usize) -> Self {
        self.cut_position = position;
        self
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
        self.refilled = false;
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

    /// Deal one card face down (the dealer's hole card). It leaves the shoe but
    /// stays in the unseen counts until `reveal`, so the composition strategies
    /// receive does not give it away. [FR-ENGINE-002]
    #[inline]
    pub fn deal_face_down(&mut self) -> Option<Card> {
        let card = self.cards.get(self.position).copied()?;
        self.position += 1;
        Some(card)
    }

    /// Take a card dealt face down out of the unseen counts, now that it is
    /// turned up. [FR-ENGINE-002]
    #[inline]
    pub fn reveal(&mut self, card: Card) {
        let v = card.value() as usize;
        debug_assert!(self.remaining[v] > 0);
        self.remaining[v] -= 1;
    }

    /// Refill an exhausted shoe mid-round by shuffling the discard tray back
    /// in, as a casino does. [FR-ENGINE-009]
    ///
    /// The discards are every card of the full shoe except those on the table
    /// this round: `face_up`, and the unrevealed hole card `face_down`, which
    /// stays in the unseen counts.
    /// The shuffle is seeded from the exhausted shoe's card order, so it is
    /// deterministic without drawing from the caller's RNG; runs that never
    /// exhaust the shoe are unaffected. The next round starts with a full
    /// shuffle, after which the shoe is dealt to its cut card again.
    ///
    /// If every card is on the table there are no discards; a fresh shoe of
    /// `num_decks` decks is opened instead.
    ///
    /// Returns `false`, leaving the shoe unchanged, for a stacked shoe (which
    /// has no deck composition to rebuild) or while undealt cards remain.
    pub fn reshuffle_discards(&mut self, face_up: &[Card], face_down: Option<Card>) -> bool {
        use rand::SeedableRng;

        if self.num_decks == 0 || self.position < self.cards.len() {
            return false;
        }
        let mut counts = [4 * self.num_decks as u16; NUM_RANKS];
        for c in face_up.iter().chain(&face_down) {
            let n = &mut counts[c.rank() as usize];
            *n = n.saturating_sub(1);
        }
        if counts.iter().all(|&n| n == 0) {
            // Every card is on the table: open a fresh shoe instead.
            counts = [4 * self.num_decks as u16; NUM_RANKS];
        }

        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        for c in &self.cards {
            seed = mix64(seed ^ c.0 as u64);
        }

        self.cards.clear();
        self.remaining = [0; NUM_VALUES];
        for (rank, &n) in counts.iter().enumerate() {
            for _ in 0..n {
                let c = Card::new(rank as u8);
                self.cards.push(c);
                self.remaining[c.value() as usize] += 1;
            }
        }
        if let Some(c) = face_down {
            self.remaining[c.value() as usize] += 1;
        }
        let mut rng = rand_xoshiro::Xoshiro256PlusPlus::seed_from_u64(seed);
        for i in (1..self.cards.len()).rev() {
            let j = rng.gen_range(0..=i);
            self.cards.swap(i, j);
        }
        self.position = 0;
        self.refilled = true;
        true
    }

    /// Whether the cut card has been reached, or the shoe was refilled mid-round
    /// (finish current round, then reshuffle).
    #[inline]
    pub fn cut_card_reached(&self) -> bool {
        self.refilled || self.position >= self.cut_position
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

    /// Per-value counts of unseen cards: those left in the shoe plus burned
    /// cards and a face-down hole card, so the sum can exceed
    /// `cards_remaining`. Index by card value (1..=10); index 0 is unused.
    #[inline]
    pub fn remaining_by_value(&self) -> &[u16; NUM_VALUES] {
        &self.remaining
    }

    /// Number of decks (0 for a stacked shoe).
    #[inline]
    pub fn num_decks(&self) -> u8 {
        self.num_decks
    }

    /// Whether both hold the same cards in the same order with the cut card in
    /// the same place, however far each has been dealt. A refilled shoe is not
    /// the one it was refilled from: it ends with the round. [FR-STRAT-025]
    pub fn is_same_shoe(&self, other: &Shoe) -> bool {
        self.refilled == other.refilled
            && self.cut_position == other.cut_position
            && self.cards == other.cards
    }

    /// Peek at the card at the given offset from the current position (0-indexed).
    /// Does not advance the position. Used by oracle strategies.
    #[inline]
    pub fn peek_at(&self, offset: usize) -> Option<Card> {
        self.cards.get(self.position + offset).copied()
    }
}

/// SplitMix64 finalizer, for seeding the discard reshuffle.
#[inline]
fn mix64(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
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

    // [FR-ENGINE-009]
    #[test]
    fn reshuffle_discards_rebuilds_all_but_in_play() {
        let mut rng = Xoshiro256PlusPlus::seed_from_u64(5);
        let mut shoe = Shoe::new(1, 0.75);
        shoe.shuffle(&mut rng);
        assert!(!shoe.reshuffle_discards(&[], None), "refuses while cards remain");
        while shoe.deal().is_some() {}

        let in_play = [Card::new(ACE), Card::new(TEN), Card::new(TEN), Card::new(5)];
        let before = shoe.clone();
        assert!(shoe.reshuffle_discards(&in_play, None));
        assert_eq!(shoe.cards_remaining(), 48);
        assert!(shoe.cut_card_reached(), "next round must reshuffle");
        let rem = shoe.remaining_by_value();
        assert_eq!(rem[1], 3); // one ace in play
        assert_eq!(rem[10], 14); // two ten-value cards in play
        assert_eq!(rem[6], 3); // rank code 5 is a six
        let mut dealt = [0u16; NUM_VALUES];
        while let Some(c) = shoe.deal() {
            dealt[c.value() as usize] += 1;
        }
        assert_eq!(&dealt[1..], &[3, 4, 4, 4, 4, 3, 4, 4, 4, 14]);

        // Deterministic from the exhausted shoe's order.
        let mut again = before.clone();
        again.reshuffle_discards(&in_play, None);
        let mut a2 = before;
        a2.reshuffle_discards(&in_play, None);
        let order = |mut s: Shoe| std::iter::from_fn(move || s.deal()).collect::<Vec<_>>();
        assert_eq!(order(again), order(a2));
    }

    #[test]
    fn reshuffle_with_every_card_in_play_opens_fresh_shoe() {
        let mut shoe = Shoe::new(1, 0.75);
        let all: Vec<Card> = std::iter::from_fn(|| shoe.deal()).collect();
        assert_eq!(all.len(), 52);
        assert!(shoe.reshuffle_discards(&all, None));
        assert_eq!(shoe.cards_remaining(), 52);
    }

    #[test]
    fn reshuffle_discards_refuses_stacked_shoe() {
        let mut shoe = Shoe::from_order(vec![Card::new(ACE)]);
        shoe.deal();
        assert!(!shoe.reshuffle_discards(&[], None));
    }

    // [FR-ENGINE-002] [FR-ENGINE-009]
    #[test]
    fn face_down_card_is_unseen_until_revealed() {
        let mut shoe = Shoe::new(1, 0.75);
        let hole = shoe.deal_face_down().unwrap(); // an unshuffled shoe starts with an ace
        assert_eq!(hole, Card::new(ACE));
        assert_eq!(shoe.cards_remaining(), 51);
        assert_eq!(shoe.remaining_by_value()[1], 4);

        // A refill leaves it out of the new shoe, but it is still unseen.
        while shoe.deal().is_some() {}
        assert!(shoe.reshuffle_discards(&[Card::new(TEN)], Some(hole)));
        assert_eq!(shoe.cards_remaining(), 50);
        assert_eq!(shoe.remaining_by_value()[1], 4);
        assert_eq!(shoe.remaining_by_value()[10], 15);

        shoe.reveal(hole);
        assert_eq!(shoe.remaining_by_value()[1], 3);
    }
}
