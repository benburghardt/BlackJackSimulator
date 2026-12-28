//! What each seat had after every round of a chunk, and the line a viewer draws
//! of it. Kept apart from `TableView`, which is copied on every step. [FR-VIZ-010]

use serde::Serialize;

use crate::live::{SessionView, TableView};

/// Every seat's balance after each round played, for one chunk.
#[derive(Debug, Clone, Default)]
pub(crate) struct BalanceHistory {
    seats: usize,
    /// Round by round, one value per seat; `None` for a seat that sat out, ruined.
    after: Vec<Option<f64>>,
    /// The first round of each session, with its bankroll and the least a seat can
    /// go on with. Empty with unlimited funds.
    sessions: Vec<(u64, f64, f64)>,
}

/// One unbroken stretch of the line: a session, or a whole chunk without them.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BalanceStretch {
    /// The session, numbered as in `SessionView`; `None` with unlimited funds.
    pub session: Option<u64>,
    /// Rounds of the chunk played by then, and the balance.
    pub points: Vec<(u64, f64)>,
    /// The seat was ruined at the last point.
    pub ruined: bool,
}

/// A seat's balance over the rounds played, ready to draw. [FR-VIZ-010]
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BalanceChart {
    /// What a session starts with; `None` with unlimited funds, where the
    /// balance is what the seat has won since the chunk began.
    pub bankroll: Option<f64>,
    /// Rounds of the chunk played before the first and at the last point.
    pub from: u64,
    pub to: u64,
    pub stretches: Vec<BalanceStretch>,
}

impl BalanceHistory {
    pub(crate) fn new(seats: usize) -> Self {
        BalanceHistory { seats, ..Self::default() }
    }

    pub(crate) fn rounds(&self) -> u64 {
        (self.after.len() / self.seats) as u64
    }

    /// Add the round `view` has just finished.
    pub(crate) fn push(&mut self, view: &TableView) {
        if let Some(s) = view.session.as_ref().filter(|s| s.round == 0) {
            self.sessions.push((self.rounds(), s.bankroll, s.min_bet));
        }
        // A seat that sits out and can bet again has a line that goes on, level: one
        // out by choice, and any without sessions, which an old log leaves out.
        // [FR-BET-016]
        let on = view.session.is_none();
        self.after.extend(view.seats.iter().map(|s| (on || s.bet > 0.0 || !s.ruined).then_some(s.balance)));
    }

    /// Forget all but the first `rounds` rounds.
    pub(crate) fn truncate(&mut self, rounds: u64) {
        self.after.truncate(rounds as usize * self.seats);
        self.sessions.retain(|&(start, ..)| start < rounds);
    }

    /// The line of one seat, over the chunk so far or its latest session. A
    /// long one is thinned to a few points for each of `width` columns, which
    /// keep the highest and the lowest. `now` is the session on the table, which
    /// may not have finished a round yet.
    pub(crate) fn chart(
        &self,
        seat: usize,
        latest_session: bool,
        width: u32,
        now: Option<&SessionView>,
    ) -> BalanceChart {
        let to = self.rounds();
        let mut starts = self.sessions.clone();
        if let Some(s) = now.filter(|s| s.number >= starts.len() as u64) {
            starts.push((to, s.bankroll, s.min_bet));
        }
        let bankroll = starts.last().map(|&(_, b, _)| b);
        if starts.is_empty() {
            starts.push((0, 0.0, f64::NEG_INFINITY));
        }
        let first = if latest_session { starts.len() - 1 } else { 0 };
        starts.drain(..first);
        let from = starts[0].0;
        let per_column = ((to - from) / width.max(1) as u64).max(1);
        let stretches = starts.iter().enumerate().map(|(i, &(start, balance, min_bet))| {
            let end = starts.get(i + 1).map_or(to, |s| s.0);
            let mut points = vec![(start, balance)];
            // A ruined seat sits out for the rest of the session.
            points.extend((start..end).map_while(|round| {
                self.after[round as usize * self.seats + seat].map(|after| (round + 1, after))
            }));
            let ruined = points.last().is_some_and(|p| p.1 < min_bet);
            BalanceStretch { session: bankroll.map(|_| (first + i) as u64), points: thin(points, from, per_column), ruined }
        });
        BalanceChart { bankroll, from, to, stretches: stretches.collect() }
    }
}

/// Keep the first, lowest, highest and last point of every `per_column` rounds.
fn thin(points: Vec<(u64, f64)>, from: u64, per_column: u64) -> Vec<(u64, f64)> {
    if per_column == 1 {
        return points;
    }
    let mut out = Vec::new();
    for column in points.chunk_by(|a, b| (a.0 - from) / per_column == (b.0 - from) / per_column) {
        let by_balance = |a: &&(u64, f64), b: &&(u64, f64)| a.1.total_cmp(&b.1);
        let mut kept = vec![column[0], column[column.len() - 1]];
        kept.extend(column.iter().min_by(by_balance));
        kept.extend(column.iter().max_by(by_balance));
        kept.sort_by_key(|p| p.0);
        kept.dedup();
        out.extend(kept);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One seat, with sessions as (first round, bankroll, minimum bet).
    fn history(after: &[Option<f64>], sessions: &[(u64, f64, f64)]) -> BalanceHistory {
        BalanceHistory { seats: 1, after: after.to_vec(), sessions: sessions.to_vec() }
    }

    #[test]
    fn sessions_and_ruin_break_the_line() {
        // [FR-VIZ-010] Ruined and sitting out, ruined with nothing left to sit
        // out, and still playing.
        let after = [Some(3.0), Some(0.5), None, Some(2.0), Some(0.0), Some(5.0)];
        let h = history(&after, &[(0, 4.0, 1.0), (3, 4.0, 1.0), (5, 4.0, 1.0)]);
        let c = h.chart(0, false, 500, None);
        assert_eq!((c.bankroll, c.from, c.to), (Some(4.0), 0, 6));
        let stretch = |session, points: &[(u64, f64)], ruined| BalanceStretch {
            session: Some(session),
            points: points.to_vec(),
            ruined,
        };
        assert_eq!(
            c.stretches,
            [
                stretch(0, &[(0, 4.0), (1, 3.0), (2, 0.5)], true),
                stretch(1, &[(3, 4.0), (4, 2.0), (5, 0.0)], true),
                stretch(2, &[(5, 4.0), (6, 5.0)], false),
            ]
        );
        let latest = h.chart(0, true, 500, None);
        assert_eq!((latest.from, latest.to), (5, 6));
        assert_eq!(latest.stretches, c.stretches[2..]);
    }

    #[test]
    fn unlimited_funds_chart_starts_at_nothing_won() {
        // [FR-VIZ-010]
        let c = history(&[Some(-1.0), Some(0.5)], &[]).chart(0, true, 500, None);
        assert_eq!((c.bankroll, c.from, c.to), (None, 0, 2));
        assert_eq!(c.stretches, [BalanceStretch { session: None, points: vec![(0, 0.0), (1, -1.0), (2, 0.5)], ruined: false }]);
        // Before the first round is over there is only the starting point.
        assert_eq!(BalanceHistory::new(2).chart(1, false, 500, None).stretches[0].points, [(0, 0.0)]);
    }

    #[test]
    fn sitting_out_without_a_session_keeps_the_line_level() {
        // [FR-VIZ-010] As in an old log of a run with a bankroll.
        let mut view = TableView::new(1, &bj_core::Rules::default());
        let mut h = BalanceHistory::new(1);
        for (bet, balance) in [(1.0, -1.0), (0.0, -1.0), (1.0, 0.5)] {
            (view.seats[0].bet, view.seats[0].balance) = (bet, balance);
            h.push(&view);
        }
        assert_eq!(h.chart(0, false, 500, None).stretches[0].points, [(0, 0.0), (1, -1.0), (2, -1.0), (3, 0.5)]);
    }

    #[test]
    fn a_long_line_keeps_its_extremes() {
        // [FR-VIZ-010]
        let after: Vec<_> = (0..100_000u64).map(|i| Some(((i * 7919) % 1000) as f64)).collect();
        let mut spiked = after.clone();
        spiked[54_321] = Some(5000.0);
        spiked[54_322] = Some(-5000.0);
        let c = history(&spiked, &[]).chart(0, false, 200, None);
        let points = &c.stretches[0].points;
        assert!(points.len() <= 4 * 202, "{}", points.len());
        assert!(points.windows(2).all(|w| w[0].0 < w[1].0));
        assert!(points.contains(&(54_322, 5000.0)) && points.contains(&(54_323, -5000.0)));
        assert_eq!((points[0], points[points.len() - 1].0), ((0, 0.0), 100_000));
    }
}
