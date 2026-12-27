//! Bettors, bankrolls and sessions of one table. Every driver deals through
//! this, so a run, its replay and the agent environment bet alike. [FR-BET-001]

use rand::Rng;

use bj_core::{Observer, RoundResult, Stake, Step, Table};
use bj_strategy::{BetLimits, BetView, Bettor, FlatBettor};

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
    rounds: u64,
}

impl Session {
    fn new(bankroll: f64) -> Self {
        Session { bankroll, peak: bankroll, drawdown: 0.0, net: 0.0, bets: 0.0, rounds: 0 }
    }

    fn settle(&mut self, net: f64, bet: f64) {
        // Payouts are tenths of a unit at the finest (6:5 on whole units). Going
        // to the nearest one keeps float error from ruining a seat that has
        // exactly the minimum bet left.
        self.bankroll = ((self.bankroll + net) * 10.0).round() / 10.0;
        self.peak = self.peak.max(self.bankroll);
        self.drawdown = self.drawdown.max(self.peak - self.bankroll);
        self.net += net;
        self.bets += bet;
        self.rounds += 1;
    }
}

/// The money side of a table. The driver calls `shuffle_if_due`, `begin_round`
/// and `round_ended` once each per round, in that order. A copy taken before
/// play starts is what each chunk begins with. [NFR-BET-001]
#[derive(Clone)]
pub struct Betting {
    bettors: Vec<Box<dyn Bettor>>,
    limits: BetLimits,
    bankroll: Option<BankrollConfig>,
    sessions: Vec<Session>,
    stakes: Vec<Stake>,
    scheduled: u64,
    session_over: bool,
}

impl Betting {
    /// Resolve each seat's bettor. `config` must have been validated.
    pub fn new(config: BettingConfig, seats: &[SeatConfig]) -> Result<Self, SimError> {
        let bettors =
            seats.iter().map(|s| resolve_bettor(s, &config)).collect::<Result<Vec<_>, _>>()?;
        Ok(Self::with_bettors(config, bettors))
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
            bankroll: config.bankroll,
            sessions: vec![Session::new(start); bettors.len()],
            stakes: vec![Stake::SIT_OUT; bettors.len()],
            bettors,
            scheduled: 0,
            session_over: false,
        }
    }

    pub fn from_config(config: &ExperimentConfig) -> Result<Self, SimError> {
        Self::new(config.betting, &config.seats)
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

    pub fn has_bankroll(&self) -> bool {
        self.bankroll.is_some()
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

    /// Ask every bettor for its bet and deal. A seat that cannot cover the
    /// minimum bet sits out, without being asked. [FR-BET-001] [FR-BET-006]
    pub fn begin_round(&mut self, table: &mut Table, obs: &mut dyn Observer) -> Step {
        let cards_remaining = table.shoe().cards_remaining();
        let mut view = BetView {
            bankroll: 0.0,
            limits: self.limits,
            running_count: table.counter().running_count(),
            true_count: table.counter().true_count(cards_remaining),
            cards_remaining,
        };
        for ((bettor, session), stake) in self.bettors.iter_mut().zip(&self.sessions).zip(&mut self.stakes) {
            view.bankroll = session.bankroll;
            *stake = if session.bankroll < self.limits.min as f64 {
                Stake::SIT_OUT
            } else {
                let wanted = bettor.bet(&view).clamp(self.limits.min, self.limits.max);
                Stake { bet: (wanted as f64).min(session.bankroll.floor()), bankroll: session.bankroll }
            };
        }
        table.begin_round_with(&self.stakes, obs)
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
            acc.sessions.per_round.push(s.net, s.rounds as f64);
            acc.sessions.ruined += (s.bankroll < self.limits.min as f64) as u64;
            acc.sessions.drawdown.push(s.drawdown);
        }
    }
}
