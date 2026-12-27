//! Step-wise environment for an external agent (SPEC §11). [FR-RUN-013]
//!
//! One seat is driven by the caller; every other seat is played by its
//! configured strategy. This is the engine underneath `bjsim.Env` in Python,
//! kept here so it can be tested without a Python interpreter.

use rand::SeedableRng;
use rand_xoshiro::Xoshiro256PlusPlus;

use bj_core::{Action, Decision, DecisionView, RoundResult, Rules, Step, Table};
use bj_strategy::{Privileges, SeatRng, Strategy};

use crate::betting::Betting;
use crate::config::{BettingConfig, SeatConfig};
use crate::error::SimError;
use crate::resolve::resolve_strategy;
use crate::rows::remaining_by_value_to_rank;
use crate::seed::{derive_chunk_seed, splitmix64};

/// Strategy name that marks the caller-driven seat.
pub const AGENT_STRATEGY: &str = "agent";

/// What the agent sees at one of its decisions.
#[derive(Debug, Clone)]
pub struct AgentObs {
    pub hand_idx: usize,
    /// Card values, A = 1, ten-value cards = 10.
    pub cards: Vec<u8>,
    pub total: u8,
    pub is_soft: bool,
    pub is_pair: bool,
    pub is_split_hand: bool,
    pub split_depth: u8,
    pub dealer_up: u8,
    /// `AllowedActions` bits: H=1, S=2, D=4, P=8, R=16.
    pub allowed_mask: u8,
    pub running_count: i16,
    pub true_count: f32,
    pub cards_remaining: u16,
    /// Index 0 = Ace … index 9 = ten-value.
    pub remaining_by_rank: [u16; 10],
}

impl AgentObs {
    fn from_view(hand_idx: usize, v: &DecisionView) -> Self {
        AgentObs {
            hand_idx,
            cards: v.cards.iter().map(|c| c.value()).collect(),
            total: v.best_total,
            is_soft: v.is_soft,
            is_pair: v.is_pair,
            is_split_hand: v.is_split_hand,
            split_depth: v.split_depth,
            dealer_up: v.dealer_up.value(),
            allowed_mask: v.allowed.bits(),
            running_count: v.running_count,
            true_count: v.true_count,
            cards_remaining: v.cards_remaining as u16,
            remaining_by_rank: remaining_by_value_to_rank(&v.remaining_by_value),
        }
    }
}

/// Outcome of `AgentEnv::step`.
#[allow(clippy::large_enum_variant)] // like `Step`
#[derive(Debug, Clone)]
pub enum EnvStep {
    /// The agent must decide again (next card on this hand, or its next hand).
    Decision(AgentObs),
    /// The round is over. `reward` is the agent seat's net for the round,
    /// including splits, doubles and insurance.
    Done { reward: f64, result: RoundResult },
}

/// A table where one seat is played by the caller. [FR-RUN-013]
pub struct AgentEnv {
    table: Table,
    shoe_rng: Xoshiro256PlusPlus,
    seat_rngs: Vec<SeatRng>,
    /// `None` at the agent's seat.
    strategies: Vec<Option<Box<dyn Strategy>>>,
    betting: Betting,
    agent_seat: usize,
    /// The agent decision currently awaiting `step`.
    pending: Option<DecisionView>,
    /// Rounds that ended before the agent had any decision (a blackjack on
    /// either side), and their summed agent net. Cumulative since `new`.
    pub skipped_rounds: u64,
    pub skipped_net: f64,
}

impl AgentEnv {
    /// Build an environment with the default table limits and unlimited funds.
    /// Exactly one seat must use strategy `"agent"`.
    pub fn new(rules: Rules, seats: Vec<SeatConfig>, seed: u64) -> Result<Self, SimError> {
        Self::with_betting(rules, seats, BettingConfig::default(), seed)
    }

    /// Build an environment. Every seat, the agent's too, can have a `bettor`,
    /// which sets its bets; the agent only plays. [FR-BET-001] [FR-BET-006]
    pub fn with_betting(
        mut rules: Rules,
        seats: Vec<SeatConfig>,
        betting: BettingConfig,
        seed: u64,
    ) -> Result<Self, SimError> {
        if seats.is_empty() || seats.len() > 7 {
            return Err(SimError::Config(format!("need 1 to 7 seats, got {}", seats.len())));
        }
        let agents: Vec<usize> = seats
            .iter()
            .enumerate()
            .filter(|(_, s)| s.strategy == AGENT_STRATEGY)
            .map(|(i, _)| i)
            .collect();
        let agent_seat = match agents.as_slice() {
            [one] => *one,
            _ => {
                return Err(SimError::Config(format!(
                    "exactly one seat must use strategy \"agent\", found {}",
                    agents.len()
                )))
            }
        };

        rules.seats = seats.len() as u8;
        rules.validate()?;

        let mut strategies = Vec::with_capacity(seats.len());
        for (i, seat) in seats.iter().enumerate() {
            if i == agent_seat {
                if seat.params.contains_key("insurance") {
                    return Err(SimError::Config(
                        "the agent seat always declines insurance, so it cannot set 'insurance'".into(),
                    ));
                }
                if let Some(key) = seat.params.keys().filter(|k| *k != "bettor").min() {
                    return Err(SimError::Config(format!(
                        "unknown option '{key}' for the agent seat: it takes only 'bettor'"
                    )));
                }
                strategies.push(None);
                continue;
            }
            let s = resolve_strategy(seat, &rules)?;
            // How such a seat plays gives away the hole card. [FR-RUN-013]
            if s.privileges() != Privileges::NONE {
                return Err(SimError::Config(format!(
                    "seat {i} ({}) sees the hole card, so its play would reveal it to the agent; \
                     it cannot share the agent's table",
                    seat.strategy
                )));
            }
            strategies.push(Some(s));
        }

        betting.validate()?;
        let betting = Betting::new(betting, &seats)?;

        // Same derivation as chunk 0 of a run with this seed.
        let env_seed = derive_chunk_seed(seed, 0);
        let seat_rngs = (0..seats.len())
            .map(|i| Xoshiro256PlusPlus::seed_from_u64(splitmix64(env_seed.wrapping_add(i as u64 + 1))))
            .collect();
        let mut shoe_rng = Xoshiro256PlusPlus::seed_from_u64(env_seed);
        let mut table = Table::new(rules);
        table.shuffle_and_burn(&mut shoe_rng, &mut ());

        Ok(AgentEnv {
            table,
            shoe_rng,
            seat_rngs,
            strategies,
            betting,
            agent_seat,
            pending: None,
            skipped_rounds: 0,
            skipped_net: 0.0,
        })
    }

    pub fn agent_seat(&self) -> usize {
        self.agent_seat
    }

    pub fn rules(&self) -> &Rules {
        self.table.rules()
    }

    /// Start rounds until the agent has a decision, and return it.
    ///
    /// A round in progress is abandoned: its bets go back to the seats' bankrolls
    /// and it does not count toward a session. Rounds the agent sits out, ruined,
    /// are played without it until the session ends. [FR-BET-006]
    ///
    /// Rounds that end without an agent
    /// decision are counted in `skipped_rounds` / `skipped_net`.
    pub fn reset(&mut self) -> AgentObs {
        self.pending = None;
        loop {
            self.betting.shuffle_if_due(&mut self.table, &mut self.shoe_rng, &mut ());
            let step = self.betting.begin_round(&mut self.table, &mut ());
            match self.advance(step) {
                EnvStep::Decision(obs) => return obs,
                EnvStep::Done { reward, result } => {
                    if !result.seats[self.agent_seat].hands.is_empty() {
                        self.skipped_rounds += 1;
                        self.skipped_net += reward;
                    }
                }
            }
        }
    }

    /// Apply the agent's action to its pending decision.
    pub fn step(&mut self, action: Action) -> Result<EnvStep, SimError> {
        let view = self
            .pending
            .as_ref()
            .ok_or_else(|| SimError::Config("no pending decision; call reset()".into()))?;
        if !view.allowed.is_allowed(action) {
            return Err(SimError::Config(format!(
                "action {action:?} is not legal here (allowed mask {:#07b})",
                view.allowed.bits()
            )));
        }
        self.pending = None;
        let step = self.table.apply(Decision::Play(action), &mut ());
        Ok(self.advance(step))
    }

    /// Drive the state machine until the agent must act or the round ends.
    fn advance(&mut self, mut step: Step) -> EnvStep {
        loop {
            step = match step {
                Step::NeedDecision { seat, hand_idx, view } => {
                    if seat == self.agent_seat {
                        let obs = AgentObs::from_view(hand_idx, &view);
                        self.pending = Some(view);
                        return EnvStep::Decision(obs);
                    }
                    let strat = self.strategies[seat].as_mut().expect("non-agent seat has a strategy");
                    let a = strat.decide(&view, &mut self.seat_rngs[seat]);
                    self.table.apply(Decision::Play(a), &mut ())
                }
                Step::NeedInsurance { seat, view } => {
                    // The agent declines insurance; only play decisions are exposed.
                    let take = match self.strategies[seat].as_mut() {
                        None => false,
                        Some(s) => s.insurance(&view, &mut self.seat_rngs[seat]),
                    };
                    self.table.apply(Decision::Insurance(take), &mut ())
                }
                Step::NeedEvenMoney { seat, view } => {
                    let take = match self.strategies[seat].as_mut() {
                        None => false,
                        Some(s) => s.even_money(&view, &mut self.seat_rngs[seat]),
                    };
                    self.table.apply(Decision::EvenMoney(take), &mut ())
                }
                Step::RoundComplete(result) => {
                    self.betting.round_ended(&result);
                    let reward = result.seats[self.agent_seat].total_net;
                    return EnvStep::Done { reward, result };
                }
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn seat(s: &str) -> SeatConfig {
        SeatConfig { strategy: s.into(), params: HashMap::new() }
    }

    fn first_legal(mask: u8) -> Action {
        Action::ALL
            .into_iter()
            .find(|a| mask & bj_core::AllowedActions::flag_for(*a) != 0)
            .unwrap()
    }

    #[test]
    fn requires_exactly_one_agent() {
        assert!(AgentEnv::new(Rules::default(), vec![seat("book_card")], 1).is_err());
        assert!(AgentEnv::new(Rules::default(), vec![seat("agent"), seat("agent")], 1).is_err());
        assert!(AgentEnv::new(Rules::default(), vec![seat("agent"), seat("book_card")], 1).is_ok());
    }

    #[test]
    fn rejects_oracle_shoe_neighbour() {
        assert!(AgentEnv::new(Rules::default(), vec![seat("agent"), seat("oracle_shoe")], 1).is_err());
    }

    /// Its draws would tell the agent about the hole card. [FR-RUN-013]
    #[test]
    fn rejects_neighbours_that_see_the_hole_card() {
        let wrap = |strategy: &str, base: &str| {
            let mut s = seat(strategy);
            s.params.insert("base".into(), toml::Value::String(base.into()));
            if strategy == "noisy" {
                s.params.insert("error_rate".into(), toml::Value::Float(0.1));
            }
            s
        };
        for neighbour in
            [seat("oracle_hole"), wrap("noisy", "oracle_hole"), wrap("explore", "oracle_hole")]
        {
            let name = format!("{} {:?}", neighbour.strategy, neighbour.params);
            let error = AgentEnv::new(Rules::default(), vec![seat("agent"), neighbour], 1).err();
            let error = error.unwrap_or_else(|| panic!("accepted {name}")).to_string();
            assert!(error.contains("hole card"), "{name}: {error}");
        }
        let ordinary = wrap("noisy", "book_card");
        assert!(AgentEnv::new(Rules::default(), vec![seat("agent"), ordinary], 1).is_ok());
    }

    /// [FR-RUN-013]
    #[test]
    fn agent_seat_rejects_unknown_options() {
        let mut agent = seat("agent");
        agent.params.insert("base".into(), toml::Value::String("book_card".into()));
        let error = AgentEnv::new(Rules::default(), vec![agent], 1).err().unwrap().to_string();
        assert!(error.contains("'base'") && error.contains("agent"), "{error}");
    }

    #[test]
    fn step_before_reset_errors() {
        let mut env = AgentEnv::new(Rules::default(), vec![seat("agent")], 1).unwrap();
        assert!(env.step(Action::Stand).is_err());
    }

    #[test]
    fn illegal_action_errors_and_keeps_decision() {
        let mut env = AgentEnv::new(Rules::default(), vec![seat("agent")], 3).unwrap();
        let obs = env.reset();
        let illegal = Action::ALL
            .into_iter()
            .find(|a| obs.allowed_mask & bj_core::AllowedActions::flag_for(*a) == 0)
            .expect("some action is always illegal on a fresh hand (split or surrender)");
        assert!(env.step(illegal).is_err());
        assert!(env.step(Action::Stand).is_ok());
    }

    #[test]
    fn episodes_terminate_with_bounded_reward() {
        let mut env =
            AgentEnv::new(Rules::default(), vec![seat("book_card"), seat("agent"), seat("dealer_mimic")], 9)
                .unwrap();
        for _ in 0..2_000 {
            let mut obs = env.reset();
            assert!(obs.total >= 4 && obs.total <= 21);
            loop {
                match env.step(first_legal(obs.allowed_mask)).unwrap() {
                    EnvStep::Decision(o) => obs = o,
                    EnvStep::Done { reward, .. } => {
                        // Splits up to 4 hands, each doubled: |net| <= 8.
                        assert!(reward.abs() <= 8.0, "reward {reward}");
                        break;
                    }
                }
            }
        }
    }

    #[test]
    fn same_seed_same_trajectory() {
        let run = |seed| {
            let mut env = AgentEnv::new(Rules::default(), vec![seat("agent"), seat("book_card")], seed).unwrap();
            let mut log = Vec::new();
            for _ in 0..200 {
                let mut obs = env.reset();
                log.push(obs.cards.clone());
                loop {
                    let a = if obs.total < 17 { Action::Hit } else { Action::Stand };
                    match env.step(a).unwrap() {
                        EnvStep::Decision(o) => obs = o,
                        EnvStep::Done { reward, .. } => {
                            log.push(vec![(reward * 2.0 + 100.0) as u8]);
                            break;
                        }
                    }
                }
            }
            log
        };
        assert_eq!(run(5), run(5));
        assert_ne!(run(5), run(6));
    }

    #[test]
    fn reset_mid_round_starts_fresh() {
        let mut env = AgentEnv::new(Rules::default(), vec![seat("agent")], 11).unwrap();
        let _ = env.reset();
        let obs = env.reset();
        assert!(obs.cards.len() == 2 && obs.hand_idx == 0);
        assert!(env.step(Action::Stand).is_ok());
    }
}
