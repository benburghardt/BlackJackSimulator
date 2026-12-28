//! Step-wise environment for an external agent (SPEC §11). [FR-RUN-013]
//!
//! One seat is driven by the caller; every other seat is played by its
//! configured strategy. This is the engine underneath `bjsim.Env` in Python,
//! kept here so it can be tested without a Python interpreter.

use rand_xoshiro::Xoshiro256PlusPlus;

use bj_core::{Action, AllowedActions, Decision, RoundResult, Rules, Step, Table};
use bj_strategy::{check_play, Privileges, SeatRng, Strategy};

use crate::betting::Betting;
use crate::config::{BettingConfig, SeatConfig};
use crate::error::SimError;
use crate::resolve::resolve_strategy;
use crate::collector::{insurance_features, play_features};
use crate::rows::{action_to_u8, DecisionKind, DecisionRow, EARLY_SURRENDER_DECLINED};
use crate::seed::{chunk_rngs, derive_chunk_seed};

/// Strategy name that marks the caller-driven seat.
pub const AGENT_STRATEGY: &str = "agent";

/// What the agent sees at one of its decisions.
#[derive(Debug, Clone)]
pub struct AgentObs {
    /// The decision's feature columns, as the decisions table has them. The other
    /// columns are empty. [FR-RUN-017]
    pub features: DecisionRow,
    /// Plays that `step` takes. At an early surrender offer, any but `Surrender`
    /// declines, and the hand's first play is asked for afterwards.
    pub plays: AllowedActions,
}

/// The question the table is waiting for the agent to answer.
#[derive(Debug, Clone, Copy)]
struct Pending {
    kind: DecisionKind,
    /// Empty for insurance and even money.
    plays: AllowedActions,
    /// By action code, as in the decisions table.
    allowed_mask: u16,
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
    pending: Option<Pending>,
    asks_insurance: bool,
    /// Rounds that ended before the agent had any decision (a blackjack on
    /// either side), and their summed agent net. Cumulative since `new`.
    pub skipped_rounds: u64,
    pub skipped_net: f64,
    /// The same per initial bet of each round. [FR-RUN-017]
    pub skipped_return: f64,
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
        let betting = Betting::new(betting, &seats, &rules)?;

        // Same derivation as chunk 0 of a run with this seed.
        let (mut shoe_rng, seat_rngs) = chunk_rngs(derive_chunk_seed(seed, 0), seats.len());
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
            asks_insurance: false,
            skipped_rounds: 0,
            skipped_net: 0.0,
            skipped_return: 0.0,
        })
    }

    /// Leave insurance and even money to the agent, who otherwise declines both.
    /// Answer with `answer`. [FR-RUN-017]
    pub fn asking_insurance(mut self) -> Self {
        self.asks_insurance = true;
        self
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
    /// An illegal play by another seat is an error. [FR-ENGINE-012]
    pub fn reset(&mut self) -> Result<AgentObs, SimError> {
        self.pending = None;
        loop {
            self.betting.shuffle_if_due(&mut self.table, &mut self.shoe_rng, &mut ());
            let step = self.betting.begin_round(&mut self.table, &mut ());
            match self.advance(step)? {
                EnvStep::Decision(obs) => return Ok(obs),
                EnvStep::Done { reward, result } => {
                    if !result.seats[self.agent_seat].hands.is_empty() {
                        self.skipped_rounds += 1;
                        self.skipped_net += reward;
                        self.skipped_return += reward / result.seats[self.agent_seat].bet;
                    }
                }
            }
        }
    }

    /// Apply the agent's play to its pending decision.
    pub fn step(&mut self, action: Action) -> Result<EnvStep, SimError> {
        let pending = self.pending()?;
        if !pending.plays.is_allowed(action) {
            return Err(SimError::Config(format!(
                "action {action:?} is not legal here (allowed mask {:#07b})",
                pending.plays.bits()
            )));
        }
        self.apply(Decision::Play(action))
    }

    /// Answer the pending decision, whatever its kind, by the action codes of the
    /// decisions table. [FR-RUN-017]
    pub fn answer(&mut self, code: u8) -> Result<EnvStep, SimError> {
        let pending = self.pending()?;
        if code >= 16 || pending.allowed_mask & (1 << code) == 0 {
            return Err(SimError::Config(format!(
                "action code {code} is not legal at this {} decision; legal: {:?}",
                pending.kind.name(),
                (0..16).filter(|c| pending.allowed_mask & (1 << c) != 0).collect::<Vec<u8>>()
            )));
        }
        let taken = code == 6 || code == 8;
        self.apply(match pending.kind {
            DecisionKind::Insurance => Decision::Insurance(taken),
            DecisionKind::EvenMoney => Decision::EvenMoney(taken),
            // Any play but surrender declines, and standing is always legal.
            DecisionKind::EarlySurrender if code == EARLY_SURRENDER_DECLINED => {
                Decision::Play(Action::Stand)
            }
            DecisionKind::EarlySurrender | DecisionKind::Play => {
                let action = Action::ALL.into_iter().find(|a| action_to_u8(*a) == code);
                Decision::Play(action.expect("the mask has only known codes"))
            }
        })
    }

    fn pending(&self) -> Result<Pending, SimError> {
        self.pending.ok_or_else(|| SimError::Config("no pending decision; call reset()".into()))
    }

    fn apply(&mut self, decision: Decision) -> Result<EnvStep, SimError> {
        self.pending = None;
        let step = self.table.apply(decision, &mut ());
        self.advance(step)
    }

    /// Show the agent a decision and wait for its answer.
    fn ask(&mut self, features: DecisionRow, plays: AllowedActions) -> EnvStep {
        self.pending = Some(Pending {
            kind: features.decision_kind,
            plays,
            allowed_mask: features.allowed_mask,
        });
        EnvStep::Decision(AgentObs { features, plays })
    }

    /// Drive the state machine until the agent must act or the round ends.
    fn advance(&mut self, mut step: Step) -> Result<EnvStep, SimError> {
        loop {
            step = match step {
                Step::NeedDecision { seat, hand_idx, view } => {
                    if seat == self.agent_seat {
                        let early = self.table.is_early_surrender_offer();
                        let stake = self.betting.stakes()[seat];
                        return Ok(self.ask(play_features(hand_idx, &view, early, stake), view.allowed));
                    }
                    let strat = self.strategies[seat].as_mut().expect("non-agent seat has a strategy");
                    let a = strat.decide(&view, &mut self.seat_rngs[seat]);
                    check_play(&**strat, &self.table, seat, hand_idx, &view, a)
                        .map_err(|play| SimError::IllegalPlay { play, place: String::new() })?;
                    self.table.apply(Decision::Play(a), &mut ())
                }
                Step::NeedInsurance { seat, view } => {
                    if seat == self.agent_seat && self.asks_insurance {
                        let stake = self.betting.stakes()[seat];
                        return Ok(self.ask(insurance_features(&view, false, stake), AllowedActions::EMPTY));
                    }
                    let take = match self.strategies[seat].as_mut() {
                        None => false,
                        Some(s) => s.insurance(&view, &mut self.seat_rngs[seat]),
                    };
                    self.table.apply(Decision::Insurance(take), &mut ())
                }
                Step::NeedEvenMoney { seat, view } => {
                    if seat == self.agent_seat && self.asks_insurance {
                        let stake = self.betting.stakes()[seat];
                        return Ok(self.ask(insurance_features(&view, true, stake), AllowedActions::EMPTY));
                    }
                    let take = match self.strategies[seat].as_mut() {
                        None => false,
                        Some(s) => s.even_money(&view, &mut self.seat_rngs[seat]),
                    };
                    self.table.apply(Decision::EvenMoney(take), &mut ())
                }
                Step::RoundComplete(result) => {
                    self.betting.round_ended(&result);
                    let reward = result.seats[self.agent_seat].total_net;
                    return Ok(EnvStep::Done { reward, result });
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

    /// [FR-ENGINE-012]
    #[test]
    fn an_illegal_play_by_another_seat_is_an_error() {
        #[derive(Clone)]
        struct Surrenders;
        impl Strategy for Surrenders {
            fn id(&self) -> &str {
                "surrenders"
            }
            fn decide(&mut self, _: &bj_core::DecisionView, _: &mut SeatRng) -> Action {
                Action::Surrender
            }
        }
        let mut env = AgentEnv::new(Rules::default(), vec![seat("book_card"), seat("agent")], 1).unwrap();
        env.strategies[0] = Some(Box::new(Surrenders));
        let error = env.reset().unwrap_err().to_string();
        assert!(error.contains("strategy surrenders at seat 0") && error.contains("chose Surrender"), "{error}");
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

    /// Drive the environment with the answers a run recorded. Every observation
    /// must be the row's features, and every round must pay what it paid in the
    /// run. Early surrender, insurance, even money and a bankroll that runs out
    /// are all in it. [FR-RUN-017] [FR-IO-020]
    #[test]
    fn observations_are_the_features_of_the_decisions_table() {
        use crate::chunk::run_chunk;
        use crate::{ExperimentConfig, ReferenceCharts, RoundCollector};
        for extra in ["", "[bankroll]\nunits = 30\nsession_rounds = 50"] {
            let text = format!(
                "[experiment]\nname = \"env\"\nrounds = 5000\nseed = 8\n[rules]\nsurrender = \"early_all\"\n\
                 even_money_offered = true\nresplit_aces = true\n{extra}\n[[seats]]\nstrategy = \"book_card\"\n\
                 [[seats]]\nstrategy = \"random\"\nbettor = \"spread\"\n[[seats]]\nstrategy = \"random\"\n"
            );
            let config = ExperimentConfig::from_toml(&text).unwrap();
            let refs = ReferenceCharts::for_rules(&config.rules);
            let mut rows = RoundCollector::new(0, refs, config.rules.shoe_size());
            let strategies = crate::resolve::resolve_seats(&config).unwrap();
            let betting = Betting::from_config(&config).unwrap();
            run_chunk(
                &config.rules, &strategies, &betting, config.seed, 0, config.rounds, Some(&mut rows), 1, None, None,
            );
            let mut expected = rows.decision_rows.iter().filter(|d| d.seat == 1).peekable();

            let mut seats = config.seats.clone();
            seats[1].strategy = AGENT_STRATEGY.into();
            let mut env = AgentEnv::with_betting(config.rules.clone(), seats, config.betting, config.seed)
                .unwrap()
                .asking_insurance();
            let mut kinds = std::collections::HashSet::new();
            while expected.peek().is_some() {
                let mut obs = env.reset().unwrap();
                loop {
                    let row = expected.next().expect("the run asked no more here");
                    let shown = DecisionRow {
                        decision_kind: row.decision_kind,
                        p_total: row.p_total,
                        p_soft: row.p_soft,
                        p_pair: row.p_pair,
                        p_num_cards: row.p_num_cards,
                        p_cards: row.p_cards.clone(),
                        is_split_hand: row.is_split_hand,
                        split_depth: row.split_depth,
                        num_hands: row.num_hands,
                        dealer_up: row.dealer_up,
                        allowed_mask: row.allowed_mask,
                        initial_bet: row.initial_bet,
                        bankroll_start: row.bankroll_start,
                        extra_bets: row.extra_bets,
                        rc: row.rc,
                        tc: row.tc,
                        cards_remaining: row.cards_remaining,
                        remaining_by_rank: row.remaining_by_rank,
                        hand_idx: row.hand_idx,
                        ..DecisionRow::default()
                    };
                    // Everything else, the outcomes above all, is left empty.
                    assert_eq!(format!("{:?}", obs.features), format!("{shown:?}"));
                    kinds.insert(row.decision_kind);
                    assert!(env.answer(9).is_err() && env.answer(200).is_err());
                    match env.answer(row.action).unwrap() {
                        EnvStep::Decision(next) => obs = next,
                        EnvStep::Done { reward, .. } => {
                            assert!(row.out_round_done);
                            assert_eq!(reward as f32, row.out_seat_net);
                            break;
                        }
                    }
                }
            }
            assert_eq!(kinds.len(), 4, "{kinds:?}");
        }
    }

    #[test]
    fn step_before_reset_errors() {
        let mut env = AgentEnv::new(Rules::default(), vec![seat("agent")], 1).unwrap();
        assert!(env.step(Action::Stand).is_err());
    }

    #[test]
    fn illegal_action_errors_and_keeps_decision() {
        let mut env = AgentEnv::new(Rules::default(), vec![seat("agent")], 3).unwrap();
        let obs = env.reset().unwrap();
        let illegal = Action::ALL
            .into_iter()
            .find(|a| obs.plays.bits() & bj_core::AllowedActions::flag_for(*a) == 0)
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
            let mut obs = env.reset().unwrap();
            assert!(obs.features.p_total >= 4 && obs.features.p_total <= 21);
            loop {
                match env.step(first_legal(obs.plays.bits())).unwrap() {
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
                let mut obs = env.reset().unwrap();
                log.push(obs.features.p_cards.clone());
                loop {
                    let a = if obs.features.p_total < 17 { Action::Hit } else { Action::Stand };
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
        let _ = env.reset().unwrap();
        let obs = env.reset().unwrap();
        assert!(obs.features.p_cards.len() == 2 && obs.features.hand_idx == 0);
        assert!(env.step(Action::Stand).is_ok());
    }
}
