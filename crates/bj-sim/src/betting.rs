//! Bettors, bankrolls and sessions of one table. Every driver deals through
//! this, so a run, its replay and the agent environment bet alike. [FR-BET-001]

use rand::Rng;

use bj_core::{GameEvent, Observer, RoundResult, Rules, Stake, Step, Table};
use bj_strategy::{
    BetLimits, BetView, Bettor, FlatBettor, OracleContext, RoundMoney, SeatRng, Strategy,
};

use crate::aggregator::SeatAccumulator;
use crate::config::{BankrollConfig, BettingConfig, ExperimentConfig, SeatConfig};
use crate::error::SimError;
use crate::resolve::resolve_bettor;

/// One seat's current session.
#[derive(Debug, Clone, Copy)]
struct Session {
    bankroll: f64,
    peak: f64,
    /// Largest fall from an earlier peak.
    drawdown: f64,
    net: f64,
    /// Total initial bets.
    bets: f64,
    /// Rounds with a bet, and those sat out by choice.
    rounds: u64,
    sat_out: u64,
}

impl Session {
    fn new(bankroll: f64) -> Self {
        Session { bankroll, peak: bankroll, drawdown: 0.0, net: 0.0, bets: 0.0, rounds: 0, sat_out: 0 }
    }

    fn settle(&mut self, net: f64, bet: f64) {
        self.bankroll = bankroll_after(self.bankroll, net);
        self.peak = self.peak.max(self.bankroll);
        self.drawdown = self.drawdown.max(self.peak - self.bankroll);
        self.net += net;
        self.bets += bet;
        self.rounds += 1;
    }
}

/// Payouts are tenths of a unit at the finest (6:5 on whole units). Going to the
/// nearest one keeps float error from ruining a seat that has exactly the minimum
/// bet left.
pub(crate) fn bankroll_after(bankroll: f64, net: f64) -> f64 {
    ((bankroll + net) * 10.0).round() / 10.0
}

/// The money side of a table. The driver calls `shuffle_if_due`, `plan_round`,
/// `begin_round` and `round_ended` once each per round, in that order (`AgentEnv`,
/// which takes no oracle, has nothing to plan). A copy taken before play starts
/// is what each chunk begins with. [NFR-BET-001]
#[derive(Clone)]
pub struct Betting {
    bettors: Vec<Box<dyn Bettor>>,
    limits: BetLimits,
    /// The table lets seats sit out. [FR-BET-015]
    sit_out: bool,
    /// Whether each seat may do so, by its bettor or its agent. The others always
    /// play while they can pay for it.
    may_sit_out: Vec<bool>,
    bankroll: Option<BankrollConfig>,
    sessions: Vec<Session>,
    stakes: Vec<Stake>,
    /// The next bet of each seat that chose it itself, not by its bettor: an
    /// oracle, or an agent. [FR-BET-011] [FR-RUN-021]
    chosen: Vec<Option<u32>>,
    scheduled: u64,
    session_over: bool,
}

impl Betting {
    /// Resolve each seat's bettor. `config` must have been validated.
    pub fn new(config: BettingConfig, seats: &[SeatConfig], rules: &Rules) -> Result<Self, SimError> {
        let bettors =
            seats.iter().map(|s| resolve_bettor(s, &config, rules)).collect::<Result<Vec<_>, _>>()?;
        let betting = Self::with_bettors(config, bettors);
        betting.check_someone_plays()?;
        Ok(betting)
    }

    /// With nobody betting there is no deal, the count stays as it is, and a seat
    /// that waits for a better one would wait for ever. So one seat must always
    /// play. [FR-BET-015]
    fn check_someone_plays(&self) -> Result<(), SimError> {
        match self.may_sit_out.iter().position(|&may| may) {
            Some(seat) if !self.may_sit_out.contains(&false) => Err(SimError::Config(format!(
                "betting: sit_out = true lets seat {seat} bet nothing, but no other seat always plays, so no \
                 cards would be dealt while it waits. Add a seat that bets every round, such as strategy = \
                 \"basic_computed\" with the \"flat\" bettor, or remove sit_out"
            ))),
            _ => Ok(()),
        }
    }

    /// The caller chooses this seat's bets, and may choose none if the table lets it.
    /// [FR-RUN-022]
    pub(crate) fn hand_over_bets(&mut self, seat: usize) -> Result<(), SimError> {
        self.may_sit_out[seat] = self.sit_out;
        self.check_someone_plays()
    }

    pub fn allows_sitting_out(&self) -> bool {
        self.sit_out
    }

    /// Whether a seat may sit out the next round: only while one that always plays
    /// can pay for it. After that everyone with money must bet, or nothing would be
    /// dealt until the session ends. [FR-BET-015]
    pub(crate) fn may_sit_out_now(&self) -> bool {
        let min = self.limits.min as f64;
        self.sit_out && self.may_sit_out.iter().zip(&self.sessions).any(|(may, s)| !may && s.bankroll >= min)
    }

    /// Every seat bets one unit from unlimited funds.
    pub fn one_unit(num_seats: usize) -> Self {
        let bettors = (0..num_seats).map(|_| Box::new(FlatBettor::new(1)) as Box<dyn Bettor>).collect();
        Self::with_bettors(BettingConfig::default(), bettors)
    }

    fn with_bettors(config: BettingConfig, bettors: Vec<Box<dyn Bettor>>) -> Self {
        let start = config.bankroll.map_or(f64::INFINITY, |b| b.units as f64);
        Betting {
            limits: config.limits,
            sit_out: config.sit_out,
            may_sit_out: bettors.iter().map(|b| config.sit_out && b.may_sit_out()).collect(),
            bankroll: config.bankroll,
            sessions: vec![Session::new(start); bettors.len()],
            stakes: vec![Stake::SIT_OUT; bettors.len()],
            chosen: vec![None; bettors.len()],
            bettors,
            scheduled: 0,
            session_over: false,
        }
    }

    pub fn from_config(config: &ExperimentConfig) -> Result<Self, SimError> {
        Self::new(config.betting, &config.seats, &config.rules)
    }

    /// Rounds used up of a chunk's length: those played, and those left of the
    /// sessions that ended early. A chunk is over when this reaches its length,
    /// so its number of sessions is fixed. [FR-BET-006]
    pub fn scheduled_rounds(&self) -> u64 {
        self.scheduled
    }

    /// The bets and bankrolls of the round last begun. [FR-IO-019]
    pub fn stakes(&self) -> &[Stake] {
        &self.stakes
    }

    /// The session of the round about to be played, counted within the chunk, and
    /// the round's place in it. `None` without a bankroll. [FR-IO-019]
    pub fn session_position(&self) -> Option<(u32, u32)> {
        let rounds = self.bankroll?.session_rounds;
        Some(((self.scheduled / rounds) as u32, (self.scheduled % rounds) as u32))
    }

    /// Each seat's net and total initial bets in the current session. [FR-IO-010]
    pub(crate) fn session_totals(&self) -> impl Iterator<Item = (f64, f64)> + '_ {
        self.sessions.iter().map(|s| (s.net, s.bets))
    }

    pub fn limits(&self) -> BetLimits {
        self.limits
    }

    /// How many rounds a session lasts at most.
    pub fn session_rounds(&self) -> Option<u32> {
        self.bankroll.map(|b| b.session_rounds as u32)
    }

    pub(crate) fn bankroll_config(&self) -> Option<BankrollConfig> {
        self.bankroll
    }

    pub fn has_bankroll(&self) -> bool {
        self.bankroll.is_some()
    }

    /// What a seat had after the last round.
    pub(crate) fn bankroll(&self, seat: usize) -> f64 {
        self.sessions[seat].bankroll
    }

    /// What each seat had after the last round.
    #[cfg(test)]
    pub(crate) fn bankrolls(&self) -> Vec<f64> {
        self.sessions.iter().map(|s| s.bankroll).collect()
    }

    /// Shuffle if the cut card is out or a session starts. The first session
    /// uses the table's opening shuffle. Returns whether it shuffled. [FR-BET-006]
    pub fn shuffle_if_due<R: Rng>(
        &mut self,
        table: &mut Table,
        rng: &mut R,
        obs: &mut dyn Observer,
    ) -> bool {
        let new_session = std::mem::take(&mut self.session_over);
        if let (true, Some(b)) = (new_session, self.bankroll) {
            self.sessions.fill(Session::new(b.units as f64));
            for bettor in &mut self.bettors {
                bettor.session_started();
            }
        }
        let due = new_session || table.needs_shuffle();
        if due {
            table.shuffle_and_burn(rng, obs);
        }
        due
    }

    /// Let every strategy that plans rounds ahead do so, and take the bets of those
    /// that choose their own. Call it right before `begin_round`. It alone passes
    /// on the card order; a bettor sees a `BetView`. [FR-BET-011]
    pub fn plan_round(&mut self, table: &Table, strats: &mut [Box<dyn Strategy>], rngs: &[SeatRng]) {
        for seat in 0..strats.len() {
            if strats[seat].needs_predictable_table() {
                self.plan_seat(seat, table, strats, rngs);
            }
        }
    }

    /// Kept out of the round loop, which is a few percent slower with this
    /// inlined even when no seat plans.
    #[inline(never)]
    fn plan_seat(
        &mut self,
        seat: usize,
        table: &Table,
        strats: &mut [Box<dyn Strategy>],
        rngs: &[SeatRng],
    ) {
        let bankroll = self.sessions[seat].bankroll;
        if bankroll < self.limits.min as f64 {
            return;
        }
        let ctx = OracleContext {
            table: table.clone(),
            strategies: strats.to_vec(),
            seat_rngs: rngs.to_vec(),
            my_seat: seat,
        };
        let money = RoundMoney {
            limits: self.limits,
            bankroll,
            // A bettor whose bets vary is only allowed without a bankroll, where
            // the plan does not depend on them.
            bettor_units: self.bettors[seat].fixed_units().unwrap_or(self.limits.min),
            rounds_left: self
                .bankroll
                .map_or(u64::MAX, |b| b.session_rounds - self.scheduled % b.session_rounds),
        };
        self.chosen[seat] = strats[seat].plan_round(ctx, &money);
    }

    /// What a seat with this much money knows before the deal. [FR-BET-001]
    fn bet_view(&self, table: &Table, bankroll: f64) -> BetView {
        let cards_remaining = table.shoe().cards_remaining();
        BetView {
            bankroll,
            limits: self.limits,
            running_count: table.counter().running_count(),
            true_count: table.counter().true_count(cards_remaining),
            cards_remaining,
            remaining_by_value: *table.shoe().remaining_by_value(),
        }
    }

    /// What a bettor at this seat would be shown now, and the most it may bet.
    /// `None` for a ruined seat, which sits out. [FR-RUN-021]
    pub(crate) fn offer(&self, table: &Table, seat: usize) -> Option<(BetView, u32)> {
        let bankroll = self.sessions[seat].bankroll;
        let highest = (self.limits.max as f64).min(bankroll.floor()) as u32;
        (bankroll >= self.limits.min as f64).then(|| (self.bet_view(table, bankroll), highest))
    }

    /// Bet this in the next round instead of what the seat's bettor would.
    /// [FR-RUN-021]
    pub(crate) fn choose(&mut self, seat: usize, units: u32) {
        self.chosen[seat] = Some(units);
    }

    /// Give up the session being played: the next shuffle starts a new one.
    /// [FR-RUN-021]
    pub(crate) fn abandon_session(&mut self) {
        if let Some(b) = self.bankroll {
            self.scheduled = self.scheduled.next_multiple_of(b.session_rounds);
            self.session_over = true;
        }
    }

    /// Ask every bettor for its bet and deal. A seat that cannot cover the
    /// minimum bet sits out, without being asked. [FR-BET-001] [FR-BET-006] [FR-BET-015]
    pub fn begin_round(&mut self, table: &mut Table, obs: &mut dyn Observer) -> Step {
        if self.sit_out {
            self.place_bets::<true>(table);
        } else {
            self.place_bets::<false>(table);
        }
        // [FR-VIZ-009]
        if let Some(b) = self.bankroll.filter(|b| self.scheduled.is_multiple_of(b.session_rounds)) {
            obs.observe(&GameEvent::SessionStart {
                bankroll: b.units as f64,
                min_bet: self.limits.min as f64,
            });
        }
        table.begin_round_with(&self.stakes, obs)
    }

    /// Whether seats may sit out is a constant so that it costs nothing where they may
    /// not. [FR-BET-015]
    #[inline]
    fn place_bets<const SIT_OUT: bool>(&mut self, table: &Table) {
        let mut view = self.bet_view(table, 0.0);
        let may_sit_out = SIT_OUT && self.may_sit_out_now();
        let seats = self.bettors.iter_mut().zip(&self.sessions).zip(&mut self.chosen);
        for (((bettor, session), chosen), stake) in seats.zip(&mut self.stakes) {
            view.bankroll = session.bankroll;
            *stake = if session.bankroll < self.limits.min as f64 {
                Stake::SIT_OUT
            } else {
                let wanted = chosen.take().unwrap_or_else(|| bettor.bet(&view));
                if wanted == 0 && may_sit_out {
                    Stake { bet: 0.0, bankroll: session.bankroll }
                } else {
                    let wanted = wanted.clamp(self.limits.min, self.limits.max);
                    Stake { bet: (wanted as f64).min(session.bankroll.floor()), bankroll: session.bankroll }
                }
            };
        }
    }

    /// Settle a finished round. Returns whether it ended the session: at full
    /// length, or because every seat is ruined. [FR-BET-006]
    pub fn round_ended(&mut self, result: &RoundResult) -> bool {
        self.scheduled += 1;
        for ((bettor, session), seat) in self.bettors.iter_mut().zip(&mut self.sessions).zip(&result.seats) {
            if !seat.hands.is_empty() {
                bettor.round_ended(seat.total_net);
                if self.bankroll.is_some() {
                    session.settle(seat.total_net, seat.bet);
                }
            }
        }
        if self.sit_out {
            for (session, stake) in self.sessions.iter_mut().zip(&self.stakes) {
                session.sat_out += stake.sits_out_by_choice() as u64;
            }
        }
        let Some(BankrollConfig { session_rounds, .. }) = self.bankroll else {
            return false;
        };
        let min = self.limits.min as f64;
        if self.sessions.iter().all(|s| s.bankroll < min) {
            self.scheduled = self.scheduled.next_multiple_of(session_rounds);
        }
        self.session_over = self.scheduled.is_multiple_of(session_rounds);
        self.session_over
    }

    /// Add the session just ended to each seat's results. [FR-BET-009]
    pub(crate) fn record_session(&self, seats: &mut [SeatAccumulator]) {
        for (acc, s) in seats.iter_mut().zip(&self.sessions) {
            acc.sessions.per_bet.push(s.net, s.bets);
            acc.sessions.per_round.push(s.net, (s.rounds + s.sat_out) as f64);
            if self.sit_out {
                acc.sessions.per_round_played.push(s.net, s.rounds as f64);
            }
            acc.sessions.ruined += (s.bankroll < self.limits.min as f64) as u64;
            acc.sessions.drawdown.push(s.drawdown);
        }
    }
}
