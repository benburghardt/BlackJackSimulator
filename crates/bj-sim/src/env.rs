//! Step-wise environment for an external agent (SPEC §11). [FR-RUN-013]
//!
//! One seat is driven by the caller; every other seat is played by its
//! configured strategy. This is the engine underneath `bjsim.Env` in Python,
//! kept here so it can be tested without a Python interpreter.

use rand_xoshiro::Xoshiro256PlusPlus;

use bj_core::{Action, AllowedActions, Decision, RoundResult, Rules, Step, Table};
use bj_strategy::{check_play, BetLimits, BetView, Privileges, SeatRng, Strategy};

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

/// What the agent sees when it must bet: what a bettor would. [FR-RUN-021]
#[derive(Debug, Clone, Copy)]
pub struct BetOffer {
    pub view: BetView,
    /// The most units the table and the bankroll allow; the least is the table's.
    pub highest: u32,
    /// Whether a bet of 0 is legal too. [FR-RUN-022]
    pub may_sit_out: bool,
    /// Rounds left of the session, this one included.
    pub rounds_left: u32,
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
    asks_bets: bool,
    /// The most the agent may bet, while its bet is awaited. [FR-RUN-021]
    pending_bet: Option<u32>,
    /// Whether the agent has bet in this session and can still play on in it.
    in_session: bool,
    /// Rounds that ended before the agent had any decision (a blackjack on
    /// either side), and their summed agent net. Cumulative since `new`.
    pub skipped_rounds: u64,
    pub skipped_net: f64,
    /// The same per initial bet of each round. [FR-RUN-017]
    pub skipped_return: f64,
    /// Rounds the agent's bettor sat out by choice. Cumulative since `new`.
    /// [FR-RUN-022]
    pub sat_out_rounds: u64,
}

/// A bettor that has sat out so many rounds in a row waits for a count that does
/// not come. [FR-RUN-022]
const MAX_SAT_OUT_IN_A_ROW: u64 = 1_000_000;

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
            asks_bets: false,
            pending_bet: None,
            in_session: false,
            skipped_rounds: 0,
            skipped_net: 0.0,
            skipped_return: 0.0,
            sat_out_rounds: 0,
        })
    }

    /// Leave insurance and even money to the agent, who otherwise declines both.
    /// Answer with `answer`. [FR-RUN-017]
    pub fn asking_insurance(mut self) -> Self {
        self.asks_insurance = true;
        self
    }

    /// Leave the agent's bets to it too. It then plays sessions, by `start_session`,
    /// `bet` and `next_bet`, and not `reset`. It needs a bankroll, and a seat
    /// without a bettor. [FR-RUN-021]
    pub fn asking_bets(mut self, seats: &[SeatConfig]) -> Result<Self, SimError> {
        if seats[self.agent_seat].params.contains_key("bettor") {
            return Err(SimError::Config(
                "the agent chooses its bets, so its seat cannot have a 'bettor' as well".into(),
            ));
        }
        let Some(bankroll) = self.betting.bankroll_config() else {
            return Err(SimError::Config("an agent that chooses its bets needs a bankroll".into()));
        };
        // The agent is told the rounds left, as a `u32`.
        if bankroll.session_rounds > u32::MAX as u64 {
            return Err(SimError::Config(format!(
                "bankroll: session_rounds must be at most {} for an agent that chooses its bets, got {}",
                u32::MAX,
                bankroll.session_rounds
            )));
        }
        self.betting.hand_over_bets(self.agent_seat)?;
        self.asks_bets = true;
        Ok(self)
    }

    /// Whether the table lets seats sit out rounds. [FR-RUN-022]
    pub fn allows_sitting_out(&self) -> bool {
        self.betting.allows_sitting_out()
    }

    /// The table's bet limits.
    pub fn limits(&self) -> BetLimits {
        self.betting.limits()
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
    /// are played without it until the session ends. So are those its bettor sits out
    /// by choice, which are counted in `sat_out_rounds`. [FR-BET-006] [FR-RUN-022]
    ///
    /// Rounds that end without an agent
    /// decision are counted in `skipped_rounds` / `skipped_net`.
    /// An illegal play by another seat is an error. [FR-ENGINE-012]
    pub fn reset(&mut self) -> Result<AgentObs, SimError> {
        if self.asks_bets {
            return Err(SimError::Config("the agent chooses its bets; call start_session()".into()));
        }
        self.pending = None;
        let mut sat_out = 0;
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
                        sat_out = 0;
                    } else if self.betting.stakes()[self.agent_seat].sits_out_by_choice() {
                        self.sat_out_rounds += 1;
                        sat_out += 1;
                        if sat_out == MAX_SAT_OUT_IN_A_ROW {
                            return Err(SimError::Config(format!(
                                "the agent's bettor sat out {sat_out} rounds in a row, so it may never bet; \
                                 give it settings that find an edge at this table, or remove sit_out"
                            )));
                        }
                    }
                }
            }
        }
    }

    /// Start a session and ask for its first bet. A session begun and not finished
    /// is given up. One that the agent left ruined is first played out by the other
    /// seats, so that sessions follow each other as in a run. [FR-RUN-021]
    pub fn start_session(&mut self) -> Result<BetOffer, SimError> {
        if !self.asks_bets {
            return Err(SimError::Config("the seat's bettor sets the bets; call reset()".into()));
        }
        self.pending = None;
        if std::mem::take(&mut self.in_session) {
            self.betting.abandon_session();
        }
        self.ask_bet()
    }

    /// Ask for the next round's bet, or return `None` if the session is over for
    /// the agent. Call it when a round is done. [FR-RUN-021]
    pub fn next_bet(&mut self) -> Result<Option<BetOffer>, SimError> {
        if self.pending.is_some() {
            return Err(SimError::Config("the round is not over".into()));
        }
        if self.in_session { self.ask_bet().map(Some) } else { Ok(None) }
    }

    fn ask_bet(&mut self) -> Result<BetOffer, SimError> {
        loop {
            self.betting.shuffle_if_due(&mut self.table, &mut self.shoe_rng, &mut ());
            if let Some((view, highest)) = self.betting.offer(&self.table, self.agent_seat) {
                self.pending_bet = Some(highest);
                let (_, round) = self.betting.session_position().expect("checked in asking_bets");
                let rounds = self.betting.session_rounds().expect("checked in asking_bets");
                let may_sit_out = self.betting.may_sit_out_now();
                return Ok(BetOffer { view, highest, may_sit_out, rounds_left: rounds - round });
            }
            let step = self.betting.begin_round(&mut self.table, &mut ());
            self.advance(step)?;
        }
    }

    /// Place the bet asked for and deal. An illegal one leaves the question open.
    /// The round can be over at once. A bet of 0, where it is legal, sits the round
    /// out: the others play it. [FR-RUN-021] [FR-RUN-022]
    pub fn bet(&mut self, units: u32) -> Result<EnvStep, SimError> {
        let highest = self.pending_bet.ok_or_else(|| {
            SimError::Config(format!("a bet of {units} is not legal now: no bet is asked for"))
        })?;
        let lowest = self.limits().min;
        let may_sit_out = self.betting.may_sit_out_now();
        if !(lowest..=highest).contains(&units) && !(units == 0 && may_sit_out) {
            let none = match (may_sit_out, self.betting.allows_sitting_out()) {
                (true, _) => ", or 0 to sit out",
                (false, true) => "; no other seat has the money to play on, so sitting out is not possible now",
                (false, false) => "",
            };
            return Err(SimError::Config(format!(
                "a bet of {units} is not legal here; legal: {lowest} to {highest} units{none}"
            )));
        }
        self.pending_bet = None;
        self.in_session = true;
        self.betting.choose(self.agent_seat, units);
        let step = self.betting.begin_round(&mut self.table, &mut ());
        self.advance(step)
    }

    /// The agent's money after the last finished round; infinite without a bankroll.
    pub fn bankroll(&self) -> f64 {
        self.betting.bankroll(self.agent_seat)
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
        self.pending.ok_or_else(|| {
            SimError::Config(match self.pending_bet {
                Some(_) => "not legal here: a bet is asked for".into(),
                None => "no pending decision; call reset()".into(),
            })
        })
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
                    let session_over = self.betting.round_ended(&result);
                    let ruined = self.bankroll() < self.limits().min as f64;
                    self.in_session &= !(session_over || ruined);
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

    /// Drive the environment with the bets and answers a run recorded, at a table
    /// where both seats go broke at times. Every session must be the run's: what is
    /// shown before each bet, what each round pays, and when it ends.
    /// [FR-RUN-021] [FR-BET-006] [FR-BET-007]
    #[test]
    fn an_agent_that_bets_plays_the_sessions_of_a_run() {
        use crate::chunk::run_chunk;
        use crate::rows::remaining_by_value_to_rank;
        use crate::{ExperimentConfig, ReferenceCharts, RoundCollector};
        let text = "[experiment]\nname = \"env\"\nrounds = 4000\nseed = 8\n[rules]\nsurrender = \"early_all\"\n\
                    even_money_offered = true\n[betting]\nmin_bet = 2\n[bankroll]\nunits = 30\nsession_rounds = 40\n\
                    [[seats]]\nstrategy = \"book_card\"\nbettor = \"martingale\"\n\
                    [[seats]]\nstrategy = \"random\"\nbettor = \"spread\"\n";
        let config = ExperimentConfig::from_toml(text).unwrap();
        let refs = ReferenceCharts::for_rules(&config.rules);
        let mut rows = RoundCollector::new(0, refs, config.rules.shoe_size()).with_bets(None);
        let strategies = crate::resolve::resolve_seats(&config).unwrap();
        let betting = Betting::from_config(&config).unwrap();
        run_chunk(
            &config.rules, &strategies, &betting, config.seed, 0, config.rounds, Some(&mut rows), 1, None, None,
        );
        let mut answers = rows.decision_rows.iter().filter(|d| d.seat == 1).map(|d| d.action);
        let mut bets = rows.bet_rows.iter().filter(|b| b.seat == 1).peekable();

        let mut seats = config.seats.clone();
        seats[1] = seat(AGENT_STRATEGY);
        let mut env = AgentEnv::with_betting(config.rules.clone(), seats.clone(), config.betting, config.seed)
            .unwrap()
            .asking_insurance()
            .asking_bets(&seats)
            .unwrap();
        let (mut session, mut ruined) = (0, 0);
        while bets.peek().is_some() {
            let mut offer = Some(env.start_session().unwrap());
            while let Some(shown) = offer {
                let row = bets.next().expect("the run bet no more");
                assert_eq!(row.session_in_chunk, Some(session));
                assert_eq!(row.rounds_left, Some(shown.rounds_left));
                assert_eq!(row.bankroll_start, Some(shown.view.bankroll));
                assert_eq!((row.rc_start, row.tc_start), (shown.view.running_count, shown.view.true_count));
                assert_eq!(row.cards_remaining_start as usize, shown.view.cards_remaining);
                assert_eq!(row.remaining_by_rank, remaining_by_value_to_rank(&shown.view.remaining_by_value));
                assert_eq!(shown.highest, 12.min(shown.view.bankroll as u32));
                for illegal in [0, 1, shown.highest + 1] {
                    assert!(env.bet(illegal).is_err());
                }
                assert!(env.answer(1).is_err(), "a play in place of a bet");
                let mut step = env.bet(row.initial_bet as u32).unwrap();
                while let EnvStep::Decision(_) = step {
                    assert!(env.bet(2).is_err() && env.next_bet().is_err(), "a bet in place of a play");
                    step = env.answer(answers.next().unwrap()).unwrap();
                }
                let EnvStep::Done { reward, .. } = step else { unreachable!() };
                assert_eq!(reward as f32, row.net);
                offer = env.next_bet().unwrap();
                assert_eq!(offer.is_none(), env.bankroll() < 2.0 || shown.rounds_left == 1);
            }
            ruined += (env.bankroll() < 2.0) as u32;
            session += 1;
        }
        assert_eq!((session, answers.next()), (100, None));
        assert!((10..90).contains(&ruined), "{ruined} ruined");
    }

    /// [FR-RUN-021]
    #[test]
    fn starting_a_session_gives_up_the_one_in_play() {
        let bankroll = Some(crate::BankrollConfig::default());
        let config = BettingConfig { bankroll, ..BettingConfig::default() };
        let seats = vec![seat("agent")];
        let env = || AgentEnv::with_betting(Rules::default(), seats.clone(), config, 4).unwrap();
        let mut env = env().asking_bets(&seats).unwrap();
        assert!(env.reset().is_err());
        let shown = |o: BetOffer| format!("{o:?}");
        let first = shown(env.start_session().unwrap());
        assert_eq!(shown(env.start_session().unwrap()), first, "nothing was dealt in between");
        for rounds in [0, 3] {
            for _ in 0..rounds {
                let mut step = env.bet(12).unwrap();
                while let EnvStep::Decision(_) = step {
                    step = env.step(Action::Stand).unwrap();
                }
                env.next_bet().unwrap().unwrap();
            }
            while let EnvStep::Done { .. } = env.bet(12).unwrap() {
                env.next_bet().unwrap().unwrap();
            }
            // In mid-round.
            assert_eq!(shown(env.start_session().unwrap()), first, "a full shoe and bankroll");
        }
    }

    /// Betting 0 plays the round without the agent, and the session still ends.
    /// [FR-RUN-022] [FR-BET-015]
    #[test]
    fn an_agent_may_sit_out_while_another_seat_plays() {
        let bankroll = Some(crate::BankrollConfig { units: 20, session_rounds: 60 });
        let config = BettingConfig { bankroll, sit_out: true, ..BettingConfig::default() };
        let make = |others: &[SeatConfig], config| {
            let seats = [&[seat("agent")], others].concat();
            AgentEnv::with_betting(Rules::default(), seats.clone(), config, 4).and_then(|e| e.asking_bets(&seats))
        };
        let error = make(&[], config).err().unwrap().to_string();
        assert!(error.contains("no other seat always plays"), "{error}");
        make(&[], BettingConfig { sit_out: false, ..config }).unwrap();

        let mut other = seat("random");
        other.params.insert("bettor".into(), toml::from_str::<toml::Value>("type = 'flat'\nunits = 2").unwrap());
        let mut env = make(&[other], config).unwrap();
        let (mut watched, mut forced) = (0, 0);
        for _ in 0..50 {
            let mut offer = Some(env.start_session().unwrap());
            let mut rounds = 0;
            while let Some(shown) = offer {
                rounds += 1;
                let before = env.bankroll();
                let step = if shown.may_sit_out {
                    watched += 1;
                    let EnvStep::Done { reward, result, .. } = env.bet(0).unwrap() else { panic!("asked for a play") };
                    assert_eq!((reward, env.bankroll()), (0.0, before));
                    assert!(result.seats[0].hands.is_empty() && !result.seats[1].hands.is_empty());
                    assert!(result.dealer_cards.len() >= 2);
                    None
                } else {
                    forced += 1;
                    let error = env.bet(0).unwrap_err().to_string();
                    assert!(error.contains("no other seat has the money"), "{error}");
                    Some(env.bet(1).unwrap())
                };
                if let Some(mut step) = step {
                    while let EnvStep::Decision(_) = step {
                        step = env.step(Action::Stand).unwrap();
                    }
                }
                offer = env.next_bet().unwrap();
            }
            assert!(rounds == 60 || env.bankroll() < 1.0);
        }
        assert!(watched > 100 && forced > 100, "{watched} watched, {forced} forced");
    }

    /// Without `asking_bets` the seat's own bettor may sit out. [FR-RUN-022]
    #[test]
    fn rounds_the_agents_bettor_sits_out_are_counted() {
        let config = BettingConfig { sit_out: true, ..BettingConfig::default() };
        let env = |first: i64| {
            let mut agent = seat("agent");
            let bettor = format!("type = 'spread'\nunits = 0\nsteps = [[{first}, 3]]");
            agent.params.insert("bettor".into(), toml::from_str::<toml::Value>(&bettor).unwrap());
            AgentEnv::with_betting(Rules::default(), vec![agent, seat("basic_computed")], config, 4).unwrap()
        };
        let mut patient = env(2);
        for _ in 0..200 {
            let obs = patient.reset().unwrap();
            assert!(obs.features.initial_bet == 3.0);
            while let EnvStep::Decision(_) = patient.step(Action::Stand).unwrap() {}
        }
        assert!(patient.sat_out_rounds > 400, "{}", patient.sat_out_rounds);
        let error = env(1000).reset().err().unwrap().to_string();
        assert!(error.contains("1000000 rounds in a row"), "{error}");
    }

    /// [FR-RUN-021]
    #[test]
    fn choosing_bets_needs_a_bankroll_of_countable_rounds_and_no_bettor() {
        let with = |params: &[(&str, &str)], bankroll| {
            let mut agent = seat("agent");
            agent.params.extend(params.iter().map(|(k, v)| (k.to_string(), toml::Value::String(v.to_string()))));
            let config = BettingConfig { bankroll, ..BettingConfig::default() };
            let seats = vec![agent];
            AgentEnv::with_betting(Rules::default(), seats.clone(), config, 1).unwrap().asking_bets(&seats).err()
        };
        let bankroll = Some(crate::BankrollConfig::default());
        assert!(with(&[], bankroll).is_none());
        assert!(with(&[], None).unwrap().to_string().contains("bankroll"));
        assert!(with(&[("bettor", "spread")], bankroll).unwrap().to_string().contains("bettor"));
        // Its rounds left must fit what the agent is told.
        let rounds = |session_rounds| Some(crate::BankrollConfig { session_rounds, ..Default::default() });
        assert!(with(&[], rounds(u32::MAX as u64)).is_none());
        let error = with(&[], rounds(1 << 32)).unwrap().to_string();
        assert!(error.contains("session_rounds must be at most 4294967295"), "{error}");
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
