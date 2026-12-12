use serde::{Deserialize, Serialize};

// Rank codes 0..=12 → A, 2, 3, 4, 5, 6, 7, 8, 9, 10, J, Q, K
pub const ACE: u8 = 0;
pub const TWO: u8 = 1;
pub const THREE: u8 = 2;
pub const FOUR: u8 = 3;
pub const FIVE: u8 = 4;
pub const SIX: u8 = 5;
pub const SEVEN: u8 = 6;
pub const EIGHT: u8 = 7;
pub const NINE: u8 = 8;
pub const TEN: u8 = 9;
pub const JACK: u8 = 10;
pub const QUEEN: u8 = 11;
pub const KING: u8 = 12;

pub const NUM_RANKS: usize = 13;

/// Number of distinct card values (A=1, 2–10). Index 0 is unused;
/// values map to indices 1..=10.
pub const NUM_VALUES: usize = 11;

/// A card represented as a rank code 0..=12. [FR-ENGINE-001]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(transparent)]
pub struct Card(pub u8);

impl Card {
    /// Create a card from a rank code (0..=12). Panics on invalid input.
    #[inline]
    pub fn new(rank: u8) -> Self {
        debug_assert!(rank < NUM_RANKS as u8, "invalid rank code: {rank}");
        Card(rank)
    }

    /// The rank code (0..=12).
    #[inline]
    pub fn rank(self) -> u8 {
        self.0
    }

    /// The blackjack value: A=1, 2–9 face value, 10/J/Q/K=10.
    #[inline]
    pub fn value(self) -> u8 {
        match self.0 {
            ACE => 1,
            r @ TWO..=NINE => r + 1, // TWO(1)->2, ..., NINE(8)->9
            TEN | JACK | QUEEN | KING => 10,
            _ => unreachable!(),
        }
    }

    /// Hi-Lo count tag: +1 for 2–6, 0 for 7–9, −1 for 10/A.
    #[inline]
    pub fn hi_lo(self) -> i8 {
        match self.0 {
            TWO..=SIX => 1,
            SEVEN..=NINE => 0,
            TEN | JACK | QUEEN | KING | ACE => -1,
            _ => unreachable!(),
        }
    }

    /// Short display name for debugging.
    pub fn name(self) -> &'static str {
        match self.0 {
            ACE => "A",
            TWO => "2",
            THREE => "3",
            FOUR => "4",
            FIVE => "5",
            SIX => "6",
            SEVEN => "7",
            EIGHT => "8",
            NINE => "9",
            TEN => "T",
            JACK => "J",
            QUEEN => "Q",
            KING => "K",
            _ => "?",
        }
    }
}

impl std::fmt::Display for Card {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values() {
        assert_eq!(Card::new(ACE).value(), 1);
        assert_eq!(Card::new(TWO).value(), 2);
        assert_eq!(Card::new(NINE).value(), 9);
        assert_eq!(Card::new(TEN).value(), 10);
        assert_eq!(Card::new(JACK).value(), 10);
        assert_eq!(Card::new(QUEEN).value(), 10);
        assert_eq!(Card::new(KING).value(), 10);
    }

    #[test]
    fn hi_lo_tags() {
        // Low cards: +1
        for r in TWO..=SIX {
            assert_eq!(Card::new(r).hi_lo(), 1, "rank {r}");
        }
        // Neutral: 0
        for r in SEVEN..=NINE {
            assert_eq!(Card::new(r).hi_lo(), 0, "rank {r}");
        }
        // High: -1
        for r in [TEN, JACK, QUEEN, KING, ACE] {
            assert_eq!(Card::new(r).hi_lo(), -1, "rank {r}");
        }
    }

    #[test]
    fn all_ranks_valid() {
        for r in 0..13u8 {
            let c = Card::new(r);
            assert!(c.value() >= 1 && c.value() <= 10);
        }
    }

    #[test]
    fn display() {
        assert_eq!(format!("{}", Card::new(ACE)), "A");
        assert_eq!(format!("{}", Card::new(TEN)), "T");
        assert_eq!(format!("{}", Card::new(KING)), "K");
    }
}
