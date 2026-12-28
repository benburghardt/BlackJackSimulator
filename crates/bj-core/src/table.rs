use smallvec::SmallVec;

use crate::action::{Action, AllowedActions, Decision};
use crate::card::Card;
use crate::counts::HiLoCounter;
use crate::event::{DealTarget, GameEvent, Observer, Outcome};
use crate::hand::{Hand, HandCards};
use crate::rules::{EnhcLose, HoleCardRule, Rules, SurrenderRule, MAX_SEATS};
use crate::settle;
use crate::shoe::Shoe;
use crate::view::{DecisionView, InsuranceView};

// ---------------------------------------------------------------------------
// Public types returned by the state machine
// ---------------------------------------------------------------------------

/// What the caller should do next.
// Boxing the result would allocate every round. [NFR-ENGINE-001]
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
pub enum Step {
    /// A player hand needs a play decision.
    NeedDecision {
        seat: usize,
        hand_idx: usize,
        view: DecisionView,
    },
    /// A player needs to decide on insurance.
    NeedInsurance {
        seat: usize,
        view: InsuranceView,
    },
    /// A player with blackjack needs to decide on even money.
    NeedEvenMoney {
        seat: usize,
        view: InsuranceView,
    },
    /// The round is over.
    RoundComplete(RoundResult),
}

/// Per-hand result within a round.
#[derive(Debug, Clone)]
pub struct HandResult {
    pub outcome: Outcome,
    pub net: f64,
    pub cards: HandCards,
    pub bet: f64,
    pub doubled: bool,
    pub surrendered: bool,
    pub is_split_hand: bool,
    pub split_depth: u8,
    pub is_blackjack: bool,
}

/// Per-seat result. A seat that sat out has no hands and a bet of 0.
#[derive(Debug, Clone)]
pub struct SeatResult {
    /// The initial bet, without doubles, splits or insurance.
    pub bet: f64,
    pub hands: SmallVec<[HandResult; 4]>,
    pub insurance_net: f64,
    pub even_money_taken: bool,
    pub insured: bool,
    pub total_net: f64,
}

/// What a seat brings to a round. [FR-BET-001] [FR-BET-007]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stake {
    /// The initial bet, in units; 0 sits the round out.
    pub bet: f64,
    /// All the money the seat has, the initial bet included.
    pub bankroll: f64,
}

impl Stake {
    /// One unit, from unlimited funds.
    pub const UNIT: Self = Stake { bet: 1.0, bankroll: f64::INFINITY };
    /// A ruined seat's. One that sits out by choice keeps its bankroll.
    pub const SIT_OUT: Self = Stake { bet: 0.0, bankroll: 0.0 };

    /// Whether the seat has money and still bets nothing. [FR-BET-015]
    pub fn sits_out_by_choice(&self) -> bool {
        self.bet == 0.0 && self.bankroll > 0.0
    }
}

/// Result of a completed round.
#[derive(Debug, Clone)]
pub struct RoundResult {
    pub seats: SmallVec<[SeatResult; MAX_SEATS]>,
    pub dealer_cards: HandCards,
    pub dealer_total: u8,
    pub dealer_blackjack: bool,
    pub shuffled: bool,
}

// ---------------------------------------------------------------------------
// Internal state
// ---------------------------------------------------------------------------

/// Per-seat state tracked during a round.
#[derive(Debug, Clone)]
struct SeatState {
    /// Empty when the seat sits the round out.
    hands: SmallVec<[Hand; 4]>,
    /// The seat's initial bet.
    bet: f64,
    /// What is left of the bankroll beside the bets on the table. [FR-BET-007]
    funds: f64,

    insured: bool,
    insurance_decided: bool,
    even_money_taken: bool,
    even_money_decided: bool,
    /// True if this seat's original hand was settled early (even money, BJ push, etc.)
    settled_early: bool,
}

impl SeatState {
    fn new(stake: Stake) -> Self {
        let mut hands = SmallVec::new();
        if stake.bet > 0.0 {
            hands.push(Hand { bet: stake.bet, ..Hand::new() });
        }
        Self {
            hands,
            bet: stake.bet,
            funds: stake.bankroll - stake.bet,
            insured: false,
            insurance_decided: false,
            even_money_taken: false,
            even_money_decided: false,
            settled_early: false,
        }
    }

    fn num_hands(&self) -> u8 {
        self.hands.len() as u8
    }
}

/// Internal round phase — not exposed to callers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RoundPhase {
    /// Before a round starts.
    Idle,
    /// Early surrender window (before insurance/peek).
    EarlySurrender { seat: usize },
    /// Insurance / even-money offers.
    Insurance { seat: usize, even_money: bool },
    /// After peek, late surrender + normal play.
    Play { seat: usize, hand_idx: usize },
    /// Dealer draws.
    DealerPlay,
    /// Settlement.
    Settling,
}

/// Stop on a decision that a hand may not make. [FR-ENGINE-012]
#[cold]
#[inline(never)]
fn refuse(decision: Decision, seat: usize, hand_idx: usize, allowed: AllowedActions) -> ! {
    panic!("illegal answer {decision:?} from seat {seat} for hand {hand_idx}, which may {allowed}")
}

// ---------------------------------------------------------------------------
// Table
// ---------------------------------------------------------------------------

/// The round state machine. Callers drive it with `begin_round` + `apply`. [FR-ENGINE-004] [NFR-ENGINE-002]
#[derive(Debug, Clone)]
pub struct Table {
    rules: Rules,
    shoe: Shoe,
    counter: HiLoCounter,
    // Round-local state (reset each round).
    seats: Vec<SeatState>,
    dealer_hand: Hand,
    dealer_hole_card: Option<Card>,
    phase: RoundPhase,
    /// What the last `NeedDecision` allowed. [FR-ENGINE-012]
    allowed: AllowedActions,
    shuffled_this_round: bool,
    dealer_blackjack: bool,
    peek_done: bool,
}

impl Table {
    /// Create a new table. The shoe is not yet shuffled.
    pub fn new(rules: Rules) -> Self {
        let shoe = Shoe::new(rules.decks, rules.penetration);
        let num_seats = rules.seats as usize;
        Table {
            rules,
            shoe,
            counter: HiLoCounter::new(),
            seats: vec![SeatState::new(Stake::SIT_OUT); num_seats],
            dealer_hand: Hand::new(),
            dealer_hole_card: None,
            phase: RoundPhase::Idle,
            allowed: AllowedActions::EMPTY,
            shuffled_this_round: false,
            dealer_blackjack: false,
            peek_done: false,
        }
    }

    /// Create a table with a pre-built (e.g. stacked) shoe. For testing.
    pub fn with_shoe(rules: Rules, shoe: Shoe) -> Self {
        let num_seats = rules.seats as usize;
        Table {
            rules,
            shoe,
            counter: HiLoCounter::new(),
            seats: vec![SeatState::new(Stake::SIT_OUT); num_seats],
            dealer_hand: Hand::new(),
            dealer_hole_card: None,
            phase: RoundPhase::Idle,
            allowed: AllowedActions::EMPTY,
            shuffled_this_round: false,
            dealer_blackjack: false,
            peek_done: false,
        }
    }

    /// Access the rules.
    pub fn rules(&self) -> &Rules {
        &self.rules
    }

    /// Access the shoe (e.g. for oracle strategies).
    pub fn shoe(&self) -> &Shoe {
        &self.shoe
    }

    /// Access the dealer's hole card (for privileged oracle strategies).
    pub fn dealer_hole_card(&self) -> Option<Card> {
        self.dealer_hole_card
    }

    /// The hands a seat holds this round, in play order. For oracle look-ahead.
    pub fn seat_hands(&self, seat: usize) -> &[Hand] {
        &self.seats[seat].hands
    }

    /// Whether a seat has taken insurance this round. For oracle look-ahead.
    pub fn is_insured(&self, seat: usize) -> bool {
        self.seats[seat].insured
    }

    /// Access the counter.
    pub fn counter(&self) -> &HiLoCounter {
        &self.counter
    }

    /// Whether the pending play decision is the early-surrender offer. Any answer
    /// but `Surrender` then only declines it: nothing is played, and a hand still
    /// live after the peek is asked again.
    pub fn is_early_surrender_offer(&self) -> bool {
        matches!(self.phase, RoundPhase::EarlySurrender { .. })
    }

    /// Shuffle the shoe with the given RNG, then burn.
    pub fn shuffle_and_burn<R: rand::Rng>(&mut self, rng: &mut R, obs: &mut dyn Observer) {
        self.shoe.shuffle(rng);
        self.counter.reset();
        obs.observe(&GameEvent::Shuffle);
        let burn = self.rules.burn_cards;
        if burn > 0 {
            self.shoe.burn(burn);
            obs.observe(&GameEvent::Burn { card_count: burn });
        }
    }

    // -----------------------------------------------------------------------
    // State machine entry point
    // -----------------------------------------------------------------------

    /// Begin a round in which every seat bets one unit from unlimited funds.
    /// See `begin_round_with`.
    pub fn begin_round(&mut self, obs: &mut dyn Observer) -> Step {
        let num_seats = self.rules.seats as usize;
        self.begin_round_with(&[Stake::UNIT; MAX_SEATS][..num_seats], obs)
    }

    /// Begin a new round with one stake per seat. Returns the first Step the
    /// caller must handle. [FR-BET-001]
    ///
    /// If the cut card has been reached, the caller must shuffle before calling
    /// this. The table itself does NOT auto-shuffle; the caller is responsible
    /// (this keeps the RNG ownership clear).
    pub fn begin_round_with(&mut self, stakes: &[Stake], obs: &mut dyn Observer) -> Step {
        debug_assert_eq!(stakes.len(), self.rules.seats as usize);
        self.reset_round_state(stakes);

        // A bet of one unit goes unmentioned, so a log without betting is what
        // it was before there were bets. [FR-BET-001] [FR-ENGINE-006]
        for (s, stake) in stakes.iter().enumerate() {
            if stake.bet != 1.0 {
                obs.observe(&GameEvent::BetPlaced { seat: s as u8, amount: stake.bet });
            }
        }

        // Deal initial cards: one to each seat, dealer up, one to each seat, dealer hole.
        let num_seats = self.rules.seats as usize;

        // First card to each seat.
        for s in 0..num_seats {
            if self.seats[s].hands.is_empty() {
                continue;
            }
            let card = self.deal_card(obs);
            self.seats[s].hands[0].push(card);
            obs.observe(&GameEvent::Deal {
                to: DealTarget::Seat(s as u8),
                card,
            });
        }

        // Dealer up card.
        let up = self.deal_card(obs);
        self.dealer_hand.push(up);
        obs.observe(&GameEvent::Deal {
            to: DealTarget::DealerUp,
            card: up,
        });

        // Second card to each seat.
        for s in 0..num_seats {
            if self.seats[s].hands.is_empty() {
                continue;
            }
            let card = self.deal_card(obs);
            self.seats[s].hands[0].push(card);
            obs.observe(&GameEvent::Deal {
                to: DealTarget::Seat(s as u8),
                card,
            });
        }

        // Dealer hole card.
        match self.rules.hole_card {
            HoleCardRule::UsPeek => {
                let hole = self.deal_hole_card(obs);
                self.dealer_hole_card = Some(hole);
                obs.observe(&GameEvent::Deal {
                    to: DealTarget::DealerHole,
                    card: hole,
                });
            }
            HoleCardRule::Enhc => {
                // No hole card dealt yet under ENHC.
                self.dealer_hole_card = None;
            }
        }

        // Determine the first phase.
        self.advance_from_deal(obs)
    }

    /// Apply a decision and return the next Step.
    ///
    /// Panics, in release builds too, on a decision that the last `Step` did not
    /// allow: whoever plays the table must check a play against its view first,
    /// so this is a bug, and playing on would give wrong results. [FR-ENGINE-012]
    pub fn apply(&mut self, decision: Decision, obs: &mut dyn Observer) -> Step {
        match self.phase {
            RoundPhase::EarlySurrender { seat } => {
                self.handle_early_surrender(seat, decision, obs)
            }
            RoundPhase::Insurance { seat, even_money } => {
                self.handle_insurance(seat, even_money, decision, obs)
            }
            RoundPhase::Play { seat, hand_idx } => {
                self.handle_play(seat, hand_idx, decision, obs)
            }
            _ => panic!("apply() called in phase {:?}", self.phase),
        }
    }

    /// Whether the cut card has been reached (caller should shuffle before next round).
    pub fn needs_shuffle(&self) -> bool {
        self.shoe.cut_card_reached()
    }

    // -----------------------------------------------------------------------
    // Internal: round lifecycle
    // -----------------------------------------------------------------------

    fn reset_round_state(&mut self, stakes: &[Stake]) {
        self.seats.clear();
        self.seats.extend(stakes.iter().map(|&stake| SeatState::new(stake)));
        self.dealer_hand = Hand::new();
        self.dealer_hole_card = None;
        self.phase = RoundPhase::Idle;
        self.shuffled_this_round = false;
        self.dealer_blackjack = false;
        self.peek_done = false;
    }

    /// Deal a face-up card: every player sees and counts it.
    fn deal_card(&mut self, obs: &mut dyn Observer) -> Card {
        self.refill_if_exhausted(obs);
        let card = self.shoe.deal().expect("refilled shoe has cards");
        self.counter.observe(card);
        card
    }

    /// Deal the US-peek hole card face down. Neither the count nor the visible
    /// composition includes it until `reveal_hole_card`. [FR-ENGINE-002]
    fn deal_hole_card(&mut self, obs: &mut dyn Observer) -> Card {
        self.refill_if_exhausted(obs);
        self.shoe.deal_face_down().expect("refilled shoe has cards")
    }

    /// Turn up the hole card, if there is one still face down.
    fn reveal_hole_card(&mut self, obs: &mut dyn Observer) {
        if let Some(hole) = self.dealer_hole_card.take() {
            self.dealer_hand.push(hole);
            self.shoe.reveal(hole);
            self.counter.observe(hole);
            obs.observe(&GameEvent::HoleCardRevealed { card: hole });
        }
    }

    /// Refill an exhausted shoe from the discards. [FR-ENGINE-009]
    fn refill_if_exhausted(&mut self, obs: &mut dyn Observer) {
        if self.shoe.cards_remaining() > 0 {
            return;
        }

        // Rare path (small shoes, deep penetration): allocation is fine here.
        let visible: Vec<Card> = self
            .seats
            .iter()
            .flat_map(|s| s.hands.iter())
            .flat_map(|h| h.cards.iter().copied())
            .chain(self.dealer_hand.cards.iter().copied())
            .collect();
        assert!(
            self.shoe.reshuffle_discards(&visible, self.dealer_hole_card),
            "stacked test shoe ran out of cards"
        );

        // The new shoe is the full shoe minus the table, so the count restarts
        // from the cards a player can see.
        self.counter.reset();
        for c in visible {
            self.counter.observe(c);
        }
        self.shuffled_this_round = true;
        obs.observe(&GameEvent::Shuffle);
    }

    /// After the initial deal, determine what phase comes first.
    fn advance_from_deal(&mut self, obs: &mut dyn Observer) -> Step {
        let dealer_up = self.dealer_hand.cards[0];

        // Early surrender? (before insurance/peek)
        match self.rules.surrender {
            SurrenderRule::EarlyAll => {
                return self.enter_early_surrender(0, obs);
            }
            // Dealer shows ace → skip early surrender, go to insurance.
            SurrenderRule::EarlyExceptAce if dealer_up.value() != 1 => {
                return self.enter_early_surrender(0, obs);
            }
            _ => {}
        }

        // Insurance / even money when dealer shows ace.
        if dealer_up.value() == 1
            && self.rules.hole_card == HoleCardRule::UsPeek
            && (self.rules.insurance_offered || self.rules.even_money_offered)
        {
            return self.enter_insurance(0, obs);
        }

        // Peek (US).
        self.do_peek(obs)
    }

    // -----------------------------------------------------------------------
    // Early surrender
    // -----------------------------------------------------------------------

    fn enter_early_surrender(&mut self, seat: usize, obs: &mut dyn Observer) -> Step {
        // Find first seat that can early-surrender.
        let num_seats = self.rules.seats as usize;
        for s in seat..num_seats {
            let Some(hand) = self.seats[s].hands.first() else {
                continue; // sitting out
            };
            // Early surrender: 2-card non-split hand, but not a blackjack,
            // which is never asked to act. [FR-ENGINE-010]
            if hand.cards.len() == 2 && !hand.is_split_hand && !hand.is_blackjack() {
                self.phase = RoundPhase::EarlySurrender { seat: s };
                return self.make_decision_step(s, 0);
            }
        }
        // No more seats for early surrender; advance to insurance or peek.
        self.advance_after_early_surrender(obs)
    }

    fn handle_early_surrender(
        &mut self,
        seat: usize,
        decision: Decision,
        obs: &mut dyn Observer,
    ) -> Step {
        let allowed = self.allowed;
        match decision {
            Decision::Play(action) if !allowed.is_allowed(action) => refuse(decision, seat, 0, allowed),
            Decision::Play(Action::Surrender) => {
                self.seats[seat].hands[0].surrendered = true;
                self.seats[seat].hands[0].stood = true;
                obs.observe(&GameEvent::PlayerDecision {
                    seat: seat as u8,
                    hand_idx: 0,
                    action: Action::Surrender,
                    allowed,
                });
            }
            Decision::Play(_) => {
                // Player declined early surrender — continue.
                // We don't emit a decision event for declining.
            }
            _ => refuse(decision, seat, 0, allowed),
        }
        self.enter_early_surrender(seat + 1, obs)
    }

    fn advance_after_early_surrender(&mut self, obs: &mut dyn Observer) -> Step {
        let dealer_up = self.dealer_hand.cards[0];

        // Insurance when dealer shows ace.
        if dealer_up.value() == 1
            && self.rules.hole_card == HoleCardRule::UsPeek
            && (self.rules.insurance_offered || self.rules.even_money_offered)
        {
            return self.enter_insurance(0, obs);
        }

        self.do_peek(obs)
    }

    // -----------------------------------------------------------------------
    // Insurance / even money
    // -----------------------------------------------------------------------

    fn enter_insurance(&mut self, seat: usize, obs: &mut dyn Observer) -> Step {
        let num_seats = self.rules.seats as usize;
        for s in seat..num_seats {
            if self.seats[s].hands.first().is_none_or(|h| h.surrendered) {
                // Already surrendered (early), or sitting out: skip.
                self.seats[s].insurance_decided = true;
                self.seats[s].even_money_decided = true;
                continue;
            }

            // Even money: player has BJ, dealer shows ace, even_money_offered.
            if self.rules.even_money_offered
                && self.seats[s].hands[0].is_blackjack()
                && !self.seats[s].even_money_decided
            {
                self.phase = RoundPhase::Insurance { seat: s, even_money: true };
                obs.observe(&GameEvent::EvenMoneyOffered { seat: s as u8 });
                return Step::NeedEvenMoney {
                    seat: s,
                    view: self.make_insurance_view(s),
                };
            }

            // Insurance, for a seat that can fund it. [FR-BET-007]
            let affordable = self.seats[s].funds >= settle::insurance_stake(self.seats[s].bet);
            if self.rules.insurance_offered && affordable && !self.seats[s].insurance_decided {
                self.phase = RoundPhase::Insurance { seat: s, even_money: false };
                obs.observe(&GameEvent::InsuranceOffered { seat: s as u8 });
                return Step::NeedInsurance {
                    seat: s,
                    view: self.make_insurance_view(s),
                };
            }
        }
        // All seats decided on insurance. Proceed to peek.
        self.do_peek(obs)
    }

    fn handle_insurance(
        &mut self,
        seat: usize,
        even_money: bool,
        decision: Decision,
        obs: &mut dyn Observer,
    ) -> Step {
        match decision {
            Decision::EvenMoney(taken) if even_money => {
                self.seats[seat].even_money_decided = true;
                self.seats[seat].even_money_taken = taken;
                obs.observe(&GameEvent::EvenMoneyTaken {
                    seat: seat as u8,
                    taken,
                });
                if taken {
                    // Hand settled immediately for the bet.
                    self.seats[seat].settled_early = true;
                    self.seats[seat].hands[0].stood = true;
                }
                // Also skip insurance for this seat (even money replaces it).
                self.seats[seat].insurance_decided = true;
                self.enter_insurance(seat + 1, obs)
            }
            Decision::Insurance(taken) if !even_money => {
                self.seats[seat].insurance_decided = true;
                self.seats[seat].insured = taken;
                if taken {
                    self.seats[seat].funds -= settle::insurance_stake(self.seats[seat].bet);
                }
                obs.observe(&GameEvent::InsuranceTaken {
                    seat: seat as u8,
                    taken,
                });
                // Now check if this seat still needs even money (shouldn't, but advance).
                self.seats[seat].even_money_decided = true;
                self.enter_insurance(seat + 1, obs)
            }
            _ => panic!("illegal answer {decision:?} from seat {seat} to an offer of {}", match even_money {
                true => "even money",
                false => "insurance",
            }),
        }
    }

    // -----------------------------------------------------------------------
    // Peek
    // -----------------------------------------------------------------------

    fn do_peek(&mut self, obs: &mut dyn Observer) -> Step {
        if self.rules.hole_card == HoleCardRule::UsPeek && !self.peek_done {
            self.peek_done = true;
            let hole = self.dealer_hole_card.unwrap();
            let up = self.dealer_hand.cards[0];

            // Peek conditions: dealer shows A or 10-value.
            let should_peek = up.value() == 1 || up.value() == 10;
            if should_peek {
                // Check for blackjack.
                let is_bj = (up.value() == 1 && hole.value() == 10)
                    || (up.value() == 10 && hole.value() == 1);
                self.dealer_blackjack = is_bj;
                obs.observe(&GameEvent::Peek { blackjack: is_bj });

                if is_bj {
                    self.reveal_hole_card(obs);
                    // Settle immediately.
                    return self.settle_round(obs);
                }
            }
        }

        // Late surrender + normal play.
        self.enter_play(0, 0, true, obs)
    }

    // -----------------------------------------------------------------------
    // Normal play (hit/stand/double/split/late-surrender)
    // -----------------------------------------------------------------------

    fn enter_play(
        &mut self,
        seat: usize,
        hand_idx: usize,
        _is_first_action: bool,
        obs: &mut dyn Observer,
    ) -> Step {
        let num_seats = self.rules.seats as usize;

        // Find the next hand that needs a decision.
        let mut s = seat;
        let mut h = hand_idx;
        while s < num_seats {
            if s >= self.seats.len() {
                break;
            }
            while h < self.seats[s].hands.len() {
                let hand = &self.seats[s].hands[h];
                // A blackjack is never asked to act; it waits for settlement. [FR-ENGINE-010]
                if !hand.is_resolved() && !hand.is_blackjack() && !self.seats[s].settled_early {
                    // A split hand with only 1 card needs its second card dealt.
                    if hand.cards.len() == 1 && hand.is_split_hand {
                        let card = self.deal_card(obs);
                        self.seats[s].hands[h].push(card);
                        obs.observe(&GameEvent::Deal {
                            to: DealTarget::SeatHand {
                                seat: s as u8,
                                hand_idx: h as u8,
                            },
                            card,
                        });
                        // Re-read hand after mutation.
                        let hand = &self.seats[s].hands[h];
                        // Split aces with no hit: auto-stand after receiving one card,
                        // unless it is another ace that may be split again. [FR-ENGINE-007]
                        if hand.from_split_aces
                            && !self.rules.hit_split_aces
                            && !self.compute_allowed(s, h).is_allowed(Action::Split)
                        {
                            self.seats[s].hands[h].stood = true;
                            h += 1;
                            continue;
                        }
                        // Auto-stand on 21 after split deal.
                        if hand.best_total() == 21 {
                            self.seats[s].hands[h].stood = true;
                            h += 1;
                            continue;
                        }
                    }
                    self.phase = RoundPhase::Play { seat: s, hand_idx: h };
                    return self.make_decision_step(s, h);
                }
                h += 1;
            }
            s += 1;
            h = 0;
        }

        // No more hands need decisions → dealer play.
        self.phase = RoundPhase::DealerPlay;
        self.do_dealer_play(obs)
    }

    fn handle_play(
        &mut self,
        seat: usize,
        hand_idx: usize,
        decision: Decision,
        obs: &mut dyn Observer,
    ) -> Step {
        // [FR-ENGINE-012]
        let allowed = self.allowed;
        let action = match decision {
            Decision::Play(a) if allowed.is_allowed(a) => a,
            _ => refuse(decision, seat, hand_idx, allowed),
        };

        obs.observe(&GameEvent::PlayerDecision {
            seat: seat as u8,
            hand_idx: hand_idx as u8,
            action,
            allowed,
        });

        match action {
            Action::Stand => {
                self.seats[seat].hands[hand_idx].stood = true;
                self.enter_play(seat, hand_idx + 1, false, obs)
            }
            Action::Hit => {
                let card = self.deal_card(obs);
                self.seats[seat].hands[hand_idx].push(card);
                obs.observe(&GameEvent::Deal {
                    to: DealTarget::SeatHand {
                        seat: seat as u8,
                        hand_idx: hand_idx as u8,
                    },
                    card,
                });
                if self.seats[seat].hands[hand_idx].is_bust() {
                    // Bust — move to next hand.
                    self.enter_play(seat, hand_idx + 1, false, obs)
                } else if self.seats[seat].hands[hand_idx].best_total() == 21 {
                    // Auto-stand on 21.
                    self.seats[seat].hands[hand_idx].stood = true;
                    self.enter_play(seat, hand_idx + 1, false, obs)
                } else {
                    // Same hand, more decisions.
                    self.enter_play(seat, hand_idx, false, obs)
                }
            }
            Action::Double => {
                self.seats[seat].funds -= self.seats[seat].hands[hand_idx].bet;
                self.seats[seat].hands[hand_idx].bet *= 2.0;
                self.seats[seat].hands[hand_idx].doubled = true;
                let card = self.deal_card(obs);
                self.seats[seat].hands[hand_idx].push(card);
                obs.observe(&GameEvent::Deal {
                    to: DealTarget::SeatHand {
                        seat: seat as u8,
                        hand_idx: hand_idx as u8,
                    },
                    card,
                });
                // Doubled hand stands automatically (or busts).
                self.seats[seat].hands[hand_idx].stood = true;
                self.enter_play(seat, hand_idx + 1, false, obs)
            }
            Action::Split => {
                self.do_split(seat, hand_idx, obs)
            }
            Action::Surrender => {
                // Late surrender. The decision event was emitted above.
                self.seats[seat].hands[hand_idx].surrendered = true;
                self.seats[seat].hands[hand_idx].stood = true;
                self.enter_play(seat, hand_idx + 1, false, obs)
            }
        }
    }

    // -----------------------------------------------------------------------
    // Split
    // -----------------------------------------------------------------------

    fn do_split(&mut self, seat: usize, hand_idx: usize, obs: &mut dyn Observer) -> Step {
        let second_card = self.seats[seat].hands[hand_idx].cards.pop().unwrap();
        let first_card = self.seats[seat].hands[hand_idx].cards[0];

        let is_aces = first_card.value() == 1;
        let new_depth = self.seats[seat].hands[hand_idx].split_depth + 1;

        // Fix up the original hand (now has only 1 card).
        self.seats[seat].hands[hand_idx].is_split_hand = true;
        self.seats[seat].hands[hand_idx].split_depth = new_depth;
        self.seats[seat].hands[hand_idx].from_split_aces = is_aces;

        // Create the new hand with the second card.
        let mut new_hand = Hand::new();
        new_hand.bet = self.seats[seat].bet; // [FR-BET-008]
        self.seats[seat].funds -= new_hand.bet;
        new_hand.push(second_card);
        new_hand.is_split_hand = true;
        new_hand.split_depth = new_depth;
        new_hand.from_split_aces = is_aces;

        // Insert the new hand right after the current one.
        self.seats[seat]
            .hands
            .insert(hand_idx + 1, new_hand);

        obs.observe(&GameEvent::Split { seat: seat as u8 });

        // enter_play will deal the second card to the 1-card split hand.
        self.enter_play(seat, hand_idx, false, obs)
    }

    // -----------------------------------------------------------------------
    // Dealer play
    // -----------------------------------------------------------------------

    fn do_dealer_play(&mut self, obs: &mut dyn Observer) -> Step {
        // With no live hand left the dealer takes no more cards than it must.
        let skip_draw = !self.rules.dealer_plays_if_all_resolved && self.all_hands_resolved();

        // US peek: turn up the hole card, which the peek showed is no blackjack.
        self.reveal_hole_card(obs);

        // ENHC: draw the second card now.
        if self.rules.hole_card == HoleCardRule::Enhc
            && self.dealer_hand.cards.len() == 1
            && (!skip_draw || self.dealer_blackjack_would_matter())
        {
            let hole = self.deal_card(obs);
            self.dealer_hand.push(hole);
            obs.observe(&GameEvent::Deal {
                to: DealTarget::DealerHole,
                card: hole,
            });

            // Check for ENHC blackjack.
            if self.dealer_hand.is_blackjack() {
                self.dealer_blackjack = true;
                return self.settle_round(obs);
            }
        }

        if skip_draw {
            return self.settle_round(obs);
        }

        // Dealer draws per S17/H17 rules.
        loop {
            let total = self.dealer_hand.best_total();
            let soft = self.dealer_hand.is_soft();

            let must_hit = total < 17
                || (total == 17 && soft && self.rules.dealer_hits_soft_17);

            if !must_hit {
                break;
            }

            let card = self.deal_card(obs);
            self.dealer_hand.push(card);
            obs.observe(&GameEvent::DealerDraw { card });
        }

        self.settle_round(obs)
    }

    /// ENHC with no live hand left: whether a dealer blackjack, still possible
    /// with this up-card, would change a result. It turns a player blackjack
    /// from a win into a push, and under `original_bet_only` it caps what a
    /// seat loses on busted hands at one bet. [FR-ENGINE-005]
    fn dealer_blackjack_would_matter(&self) -> bool {
        let capped = self.rules.enhc_lose == EnhcLose::OriginalBetOnly;
        matches!(self.dealer_hand.cards[0].value(), 1 | 10)
            && self.seats.iter().any(|s| {
                s.hands.first().is_some_and(|h| h.is_blackjack())
                    || (capped && s.hands.iter().map(|h| h.bet).sum::<f64>() > s.bet)
            })
    }

    /// Whether all player hands are resolved (bust, surrendered, BJ, stood after split aces).
    fn all_hands_resolved(&self) -> bool {
        for seat in &self.seats {
            if seat.settled_early {
                continue;
            }
            for hand in &seat.hands {
                if !hand.is_bust() && !hand.surrendered && !hand.is_blackjack() {
                    // A hand that stood normally is "live" — dealer must play.
                    if hand.stood && !hand.is_bust() {
                        return false;
                    }
                    // Not resolved.
                    if !hand.is_resolved() {
                        return false;
                    }
                }
            }
        }
        true
    }

    // -----------------------------------------------------------------------
    // Settlement
    // -----------------------------------------------------------------------

    fn settle_round(&mut self, obs: &mut dyn Observer) -> Step {
        self.phase = RoundPhase::Settling;

        let dealer_total = self.dealer_hand.best_total();
        let dealer_bj = self.dealer_blackjack;

        let mut seat_results = SmallVec::new();

        for (s, seat) in self.seats.iter().enumerate() {
            let mut hand_results = SmallVec::new();
            let mut total_net = 0.0;

            // Even money.
            if seat.even_money_taken {
                let net = settle::even_money_net(seat.bet);
                total_net += net;
                // Every settled hand gets a Settle event. [FR-ENGINE-006]
                obs.observe(&GameEvent::Settle {
                    seat: s as u8,
                    hand_idx: 0,
                    outcome: Outcome::Win,
                    net,
                });
                let h0 = &seat.hands[0];
                hand_results.push(HandResult {
                    outcome: Outcome::Win,
                    net,
                    cards: h0.cards.clone(),
                    bet: h0.bet,
                    doubled: h0.doubled,
                    surrendered: h0.surrendered,
                    is_split_hand: h0.is_split_hand,
                    split_depth: h0.split_depth,
                    is_blackjack: h0.is_blackjack(),
                });
            } else if seat.settled_early {
                // Settled early for some other reason (shouldn't happen without even money).
                obs.observe(&GameEvent::Settle {
                    seat: s as u8,
                    hand_idx: 0,
                    outcome: Outcome::Push,
                    net: 0.0,
                });
                let h0 = &seat.hands[0];
                hand_results.push(HandResult {
                    outcome: Outcome::Push,
                    net: 0.0,
                    cards: h0.cards.clone(),
                    bet: h0.bet,
                    doubled: h0.doubled,
                    surrendered: h0.surrendered,
                    is_split_hand: h0.is_split_hand,
                    split_depth: h0.split_depth,
                    is_blackjack: h0.is_blackjack(),
                });
            } else {
                for (h, hand) in seat.hands.iter().enumerate() {
                    let (outcome, net) =
                        settle::settle_hand(hand, h, seat.bet, dealer_total, dealer_bj, &self.rules);
                    total_net += net;
                    obs.observe(&GameEvent::Settle {
                        seat: s as u8,
                        hand_idx: h as u8,
                        outcome,
                        net,
                    });
                    hand_results.push(HandResult {
                        outcome,
                        net,
                        cards: hand.cards.clone(),
                        bet: hand.bet,
                        doubled: hand.doubled,
                        surrendered: hand.surrendered,
                        is_split_hand: hand.is_split_hand,
                        split_depth: hand.split_depth,
                        is_blackjack: hand.is_blackjack(),
                    });
                }
            }

            // Insurance settlement.
            let insurance_net = if seat.insured {
                let ins_net = settle::settle_insurance(seat.bet, dealer_bj);
                total_net += ins_net;
                ins_net
            } else {
                0.0
            };

            seat_results.push(SeatResult {
                bet: seat.bet,
                hands: hand_results,
                insurance_net,
                even_money_taken: seat.even_money_taken,
                insured: seat.insured,
                total_net,
            });
        }

        obs.observe(&GameEvent::RoundEnd);

        Step::RoundComplete(RoundResult {
            seats: seat_results,
            dealer_cards: self.dealer_hand.cards.clone(),
            dealer_total,
            dealer_blackjack: dealer_bj,
            shuffled: self.shuffled_this_round,
        })
    }

    // -----------------------------------------------------------------------
    // View construction
    // -----------------------------------------------------------------------

    fn make_decision_step(&mut self, seat: usize, hand_idx: usize) -> Step {
        let allowed = self.compute_allowed(seat, hand_idx);
        self.allowed = allowed;
        let hand = &self.seats[seat].hands[hand_idx];

        // Check if surrender is in the allowed set — if so, it's the right window.
        let view = DecisionView {
            cards: hand.cards.clone(),
            best_total: hand.best_total(),
            hard_total: hand.hard_total(),
            is_soft: hand.is_soft(),
            is_pair: hand.is_pair(),
            num_cards: hand.num_cards(),
            is_split_hand: hand.is_split_hand,
            split_depth: hand.split_depth,
            num_hands: self.seats[seat].num_hands(),
            extra_bets: self.seats[seat].funds / self.seats[seat].bet,
            dealer_up: self.dealer_hand.cards[0],
            allowed,
            cards_remaining: self.shoe.cards_remaining(),
            remaining_by_value: *self.shoe.remaining_by_value(),
            running_count: self.counter.running_count(),
            true_count: self.counter.true_count(self.shoe.cards_remaining()),
            hole_card: None, // Privileged; set by strategy layer.
        };

        Step::NeedDecision {
            seat,
            hand_idx,
            view,
        }
    }

    fn make_insurance_view(&self, seat: usize) -> InsuranceView {
        let hand = &self.seats[seat].hands[0];
        InsuranceView {
            cards: hand.cards.clone(),
            best_total: hand.best_total(),
            is_blackjack: hand.is_blackjack(),
            dealer_up: self.dealer_hand.cards[0],
            cards_remaining: self.shoe.cards_remaining(),
            remaining_by_value: *self.shoe.remaining_by_value(),
            running_count: self.counter.running_count(),
            true_count: self.counter.true_count(self.shoe.cards_remaining()),
            hole_card: None,
        }
    }

    fn compute_allowed(&self, seat: usize, hand_idx: usize) -> AllowedActions {
        let hand = &self.seats[seat].hands[hand_idx];
        let num_hands = self.seats[seat].num_hands();

        // Surrender availability depends on phase and rule.
        let can_surrender = match self.phase {
            RoundPhase::EarlySurrender { .. } => {
                // Early surrender: allowed before peek.
                matches!(
                    self.rules.surrender,
                    SurrenderRule::EarlyAll | SurrenderRule::EarlyExceptAce
                ) && hand.cards.len() == 2
                    && !hand.is_split_hand
            }
            _ => {
                // Late surrender: only after peek, on first action.
                self.rules.surrender == SurrenderRule::Late
                    && hand.cards.len() == 2
                    && !hand.is_split_hand
                    && self.peek_done
            }
        };

        let allowed = AllowedActions::compute(hand, &self.rules, can_surrender, num_hands);
        // Doubling and splitting each add one more bet of the hand's size. [FR-BET-007]
        if self.seats[seat].funds >= hand.bet {
            allowed
        } else {
            allowed.without(AllowedActions::DOUBLE | AllowedActions::SPLIT)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::*;
    use crate::event::EventLog;

    /// Helper: play a round with all-stand decisions on a stacked shoe.
    fn play_round_all_stand(shoe_order: Vec<Card>, rules: Rules) -> (RoundResult, EventLog) {
        let shoe = Shoe::from_order(shoe_order);
        let mut table = Table::with_shoe(rules, shoe);
        let mut log = EventLog::default();
        let mut step = table.begin_round(&mut log);

        loop {
            match step {
                Step::RoundComplete(result) => return (result, log),
                Step::NeedDecision { .. } => {
                    step = table.apply(Decision::Play(Action::Stand), &mut log);
                }
                Step::NeedInsurance { .. } => {
                    step = table.apply(Decision::Insurance(false), &mut log);
                }
                Step::NeedEvenMoney { .. } => {
                    step = table.apply(Decision::EvenMoney(false), &mut log);
                }
            }
        }
    }

    #[test]
    fn simple_round_player_wins() {
        // 1 seat, stand on everything.
        // Deal: P1=T, D_up=6, P1=9, D_hole=T → P:19, D:16
        // Dealer draws: 8 → 24, bust.
        let shoe = vec![
            Card::new(TEN),   // P1 card 1
            Card::new(SIX),   // dealer up
            Card::new(NINE),  // P1 card 2
            Card::new(TEN),   // dealer hole
            Card::new(EIGHT), // dealer draw
        ];
        let rules = Rules { seats: 1, ..Rules::default() };
        let (result, _log) = play_round_all_stand(shoe, rules);

        assert_eq!(result.seats.len(), 1);
        assert_eq!(result.seats[0].hands[0].outcome, Outcome::Win);
        assert!((result.seats[0].total_net - 1.0).abs() < 1e-9);
        assert!(result.dealer_total > 21);
    }

    #[test]
    fn player_blackjack() {
        // Deal: P1=A, D_up=7, P1=K, D_hole=T → P:BJ, D:17
        let shoe = vec![
            Card::new(ACE),
            Card::new(SEVEN),
            Card::new(KING),
            Card::new(TEN),
        ];
        let rules = Rules { seats: 1, ..Rules::default() };
        let (result, _) = play_round_all_stand(shoe, rules);

        assert_eq!(result.seats[0].hands[0].outcome, Outcome::BlackjackWin);
        assert!((result.seats[0].total_net - 1.5).abs() < 1e-9);
    }

    #[test]
    fn dealer_blackjack_peek() {
        // Dealer has BJ, US peek.
        // Deal: P1=T, D_up=A, P1=9, D_hole=K → dealer BJ
        let shoe = vec![
            Card::new(TEN),
            Card::new(ACE),
            Card::new(NINE),
            Card::new(KING),
        ];
        let rules = Rules { seats: 1, ..Rules::default() };
        let (result, _) = play_round_all_stand(shoe, rules);

        assert!(result.dealer_blackjack);
        assert_eq!(result.seats[0].hands[0].outcome, Outcome::DealerBlackjackLoss);
        assert!((result.seats[0].total_net + 1.0).abs() < 1e-9);
    }

    #[test]
    fn both_blackjack() {
        // Both have BJ.
        let shoe = vec![
            Card::new(ACE),   // P1
            Card::new(ACE),   // D up
            Card::new(TEN),   // P1
            Card::new(KING),  // D hole
        ];
        let rules = Rules { seats: 1, ..Rules::default() };
        let (result, _) = play_round_all_stand(shoe, rules);

        assert!(result.dealer_blackjack);
        assert_eq!(result.seats[0].hands[0].outcome, Outcome::Push);
        assert!((result.seats[0].total_net).abs() < 1e-9);
    }

    #[test]
    fn hit_and_bust() {
        // P1=T,6 (16), hits, gets T → 26 bust.
        let shoe = vec![
            Card::new(TEN),   // P1 card 1
            Card::new(SEVEN), // dealer up
            Card::new(SIX),   // P1 card 2
            Card::new(TEN),   // dealer hole
            Card::new(TEN),   // P1 hit
        ];
        let rules = Rules { seats: 1, ..Rules::default() };
        let shoe_obj = Shoe::from_order(shoe);
        let mut table = Table::with_shoe(rules, shoe_obj);
        let mut obs = EventLog::default();
        let mut step = table.begin_round(&mut obs);

        // Should get NeedDecision
        match &step {
            Step::NeedDecision { seat, hand_idx, view } => {
                assert_eq!(*seat, 0);
                assert_eq!(*hand_idx, 0);
                assert_eq!(view.best_total, 16);
            }
            _ => panic!("expected NeedDecision"),
        }

        step = table.apply(Decision::Play(Action::Hit), &mut obs);

        // Should complete (bust).
        match step {
            Step::RoundComplete(result) => {
                assert_eq!(result.seats[0].hands[0].outcome, Outcome::Bust);
                assert!((result.seats[0].total_net + 1.0).abs() < 1e-9);
            }
            _ => panic!("expected RoundComplete after bust"),
        }
    }

    #[test]
    fn double_down() {
        // P1=5,6 (11), doubles, gets 9 → 20. Dealer: 7+T=17.
        let shoe = vec![
            Card::new(FIVE),  // P1 card 1
            Card::new(SEVEN), // dealer up
            Card::new(SIX),   // P1 card 2
            Card::new(TEN),   // dealer hole
            Card::new(NINE),  // P1 double card
        ];
        let rules = Rules { seats: 1, ..Rules::default() };
        let shoe_obj = Shoe::from_order(shoe);
        let mut table = Table::with_shoe(rules, shoe_obj);
        let mut obs = EventLog::default();
        let mut step = table.begin_round(&mut obs);

        match &step {
            Step::NeedDecision { view, .. } => {
                assert!(view.allowed.is_allowed(Action::Double));
            }
            _ => panic!("expected NeedDecision"),
        }

        step = table.apply(Decision::Play(Action::Double), &mut obs);

        match step {
            Step::RoundComplete(result) => {
                assert_eq!(result.seats[0].hands[0].outcome, Outcome::Win);
                // Doubled bet: net = +2.0
                assert!((result.seats[0].total_net - 2.0).abs() < 1e-9);
            }
            _ => panic!("expected RoundComplete"),
        }
    }

    #[test]
    fn two_seats() {
        // Seat 0: T+8=18, Seat 1: 9+9=18, Dealer: 7+T=17. Both win.
        let shoe = vec![
            Card::new(TEN),   // S0 card 1
            Card::new(NINE),  // S1 card 1
            Card::new(SEVEN), // dealer up
            Card::new(EIGHT), // S0 card 2
            Card::new(NINE),  // S1 card 2
            Card::new(TEN),   // dealer hole
        ];
        let rules = Rules { seats: 2, ..Rules::default() };
        let (result, _) = play_round_all_stand(shoe, rules);

        assert_eq!(result.seats.len(), 2);
        assert_eq!(result.seats[0].hands[0].outcome, Outcome::Win);
        assert_eq!(result.seats[1].hands[0].outcome, Outcome::Win);
    }

    #[test]
    fn dealer_hits_soft_17() {
        // Dealer: A+6=soft 17, with H17 must hit.
        // Dealer draws 3 → soft 20, stands.
        let shoe = vec![
            Card::new(TEN),   // P1 card 1
            Card::new(ACE),   // dealer up
            Card::new(EIGHT), // P1 card 2 → 18
            Card::new(SIX),   // dealer hole → soft 17
            Card::new(THREE), // dealer draw → soft 20
        ];
        let rules = Rules {
            seats: 1,
            dealer_hits_soft_17: true,
            ..Rules::default()
        };
        let (result, _) = play_round_all_stand(shoe, rules);

        // Dealer: A+6+3 = 20, player 18 → loss.
        assert_eq!(result.dealer_total, 20);
        assert_eq!(result.seats[0].hands[0].outcome, Outcome::Loss);
    }

    #[test]
    fn dealer_stands_soft_17_s17() {
        // Dealer: A+6=soft 17, with S17 stands.
        let shoe = vec![
            Card::new(TEN),   // P1 card 1
            Card::new(ACE),   // dealer up → insurance!
            Card::new(EIGHT), // P1 card 2 → 18
            Card::new(SIX),   // dealer hole → soft 17
        ];
        let rules = Rules {
            seats: 1,
            dealer_hits_soft_17: false,
            ..Rules::default()
        };
        let (result, _) = play_round_all_stand(shoe, rules);

        assert_eq!(result.dealer_total, 17);
        assert_eq!(result.seats[0].hands[0].outcome, Outcome::Win); // 18 > 17
    }
}
