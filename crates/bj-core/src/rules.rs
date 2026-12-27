use serde::{Deserialize, Serialize};

use crate::error::BjError;

/// Most seats at a table.
pub const MAX_SEATS: usize = 7;

/// US peek vs European no-hole-card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HoleCardRule {
    UsPeek,
    Enhc,
}

/// What happens to doubled/split bets when the dealer has blackjack under ENHC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnhcLose {
    All,
    OriginalBetOnly,
}

/// When surrender is available.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SurrenderRule {
    None,
    Late,
    EarlyAll,
    EarlyExceptAce,
}

/// Which two-card totals allow doubling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DoubleOn {
    AnyTwo,
    NineToEleven,
    TenEleven,
}

impl DoubleOn {
    /// Whether a two-card hand may be doubled. The restricted options are for
    /// hard totals only: A-8 is a soft 19, not a nine. [FR-ENGINE-007]
    pub fn allows(self, hard_total: u8, is_soft: bool) -> bool {
        match self {
            DoubleOn::AnyTwo => true,
            DoubleOn::NineToEleven => !is_soft && (9..=11).contains(&hard_total),
            DoubleOn::TenEleven => !is_soft && (10..=11).contains(&hard_total),
        }
    }
}

/// Complete table rules configuration. See SPEC §4. [FR-ENGINE-007]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    pub decks: u8,
    pub dealer_hits_soft_17: bool,
    pub blackjack_payout: f64,
    pub penetration: f64,
    pub burn_cards: u8,
    pub seats: u8,
    pub hole_card: HoleCardRule,
    pub enhc_lose: EnhcLose,
    pub insurance_offered: bool,
    /// Off by default: a blackjack is then offered insurance like any other hand. [FR-ENGINE-011]
    pub even_money_offered: bool,
    pub surrender: SurrenderRule,
    pub double_on: DoubleOn,
    pub double_after_split: bool,
    pub max_split_hands: u8,
    pub resplit_aces: bool,
    pub hit_split_aces: bool,
    pub dealer_plays_if_all_resolved: bool,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            decks: 6,
            dealer_hits_soft_17: false,
            blackjack_payout: 1.5,
            penetration: 0.75,
            burn_cards: 1,
            seats: 1,
            hole_card: HoleCardRule::UsPeek,
            enhc_lose: EnhcLose::All,
            insurance_offered: true,
            even_money_offered: false,
            surrender: SurrenderRule::None,
            double_on: DoubleOn::AnyTwo,
            double_after_split: true,
            max_split_hands: 4,
            resplit_aces: false,
            hit_split_aces: false,
            dealer_plays_if_all_resolved: false,
        }
    }
}

impl Rules {
    /// Validate rule consistency. Returns `Err` on invalid combinations.
    pub fn validate(&self) -> Result<(), BjError> {
        if self.decks < 1 || self.decks > 8 {
            return Err(BjError::InvalidRules(format!(
                "decks must be 1–8, got {}",
                self.decks
            )));
        }
        if self.seats < 1 || self.seats as usize > MAX_SEATS {
            return Err(BjError::InvalidRules(format!(
                "seats must be 1–{MAX_SEATS}, got {}",
                self.seats
            )));
        }
        // As a range, so that NaN is outside it.
        if !(0.5..=0.95).contains(&self.penetration) {
            return Err(BjError::InvalidRules(format!(
                "penetration must be 0.5–0.95, got {}",
                self.penetration
            )));
        }
        if self.blackjack_payout != 1.5 && self.blackjack_payout != 1.2 && self.blackjack_payout != 1.0 {
            return Err(BjError::InvalidRules(format!(
                "blackjack_payout must be 1.5, 1.2 or 1.0, got {}",
                self.blackjack_payout
            )));
        }
        if self.max_split_hands < 1 || self.max_split_hands > 4 {
            return Err(BjError::InvalidRules(format!(
                "max_split_hands must be 1–4, got {}",
                self.max_split_hands
            )));
        }
        if self.hole_card != HoleCardRule::Enhc
            && self.enhc_lose == EnhcLose::OriginalBetOnly
        {
            return Err(BjError::InvalidRules(
                "enhc_lose = original_bet_only only valid with hole_card = enhc".into(),
            ));
        }
        Ok(())
    }

    /// Total cards in the shoe.
    #[inline]
    pub fn shoe_size(&self) -> usize {
        self.decks as usize * 52
    }

    /// Whether splitting is allowed at all.
    #[inline]
    pub fn splitting_allowed(&self) -> bool {
        self.max_split_hands > 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_validates() {
        Rules::default().validate().unwrap();
    }

    #[test]
    fn invalid_decks() {
        let mut r = Rules::default();
        r.decks = 0;
        assert!(r.validate().is_err());
        r.decks = 9;
        assert!(r.validate().is_err());
    }

    #[test]
    fn invalid_penetration() {
        let mut r = Rules::default();
        for bad in [0.3, 0.96, f64::NAN, f64::INFINITY] {
            r.penetration = bad;
            assert!(r.validate().is_err(), "{bad}");
        }
        r.blackjack_payout = f64::NAN;
        r.penetration = 0.75;
        assert!(r.validate().is_err());
    }

    #[test]
    fn enhc_lose_without_enhc() {
        let mut r = Rules::default();
        r.enhc_lose = EnhcLose::OriginalBetOnly;
        assert!(r.validate().is_err());
    }

    #[test]
    fn enhc_lose_with_enhc() {
        let mut r = Rules::default();
        r.hole_card = HoleCardRule::Enhc;
        r.enhc_lose = EnhcLose::OriginalBetOnly;
        r.validate().unwrap();
    }
}
