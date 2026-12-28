// [FR-STRAT-016]

use std::sync::Arc;

use bj_core::action::{Action, Decision};
use bj_core::view::{DecisionView, InsuranceView};
use bj_core::{Step, Table};

use crate::money_plan::{tenths, BetRange, MoneyPlan};
use crate::shoe_plan::{Bets, Lookahead, RoundLines, ShoePlan};
use crate::strategy::{
    look_ahead_play, visible_hole_card, OracleContext, Privileges, RoundMoney, SeatRng, Strategy,
};

/// What the oracle plays for. [FR-STRAT-025]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum OracleObjective {
    /// The best net for the round in progress, whatever it leaves behind.
    #[default]
    Round,
    /// The best total net from here to the cut card, less `round_cost` for each
    /// round played: both per unit of the initial bet, or in units if the oracle
    /// chooses its bets. Needs `Strategy::needs_predictable_table`.
    ///
    /// With a bankroll, the most money at the cut card, at the end of the session
    /// or when ruined. The oracle must then play alone, without a `round_cost`,
    /// and with bets that are its own or fixed. [FR-BET-011]
    Shoe { round_cost: f64 },
}

/// Oracle that knows the exact shoe order and searches its own decision tree
/// via table cloning. At most one per table (enforced by the config loader).
#[derive(Default)]
pub struct OracleShoeStrategy {
    /// Set before every question, and used up by `decide`.
    context: Option<OracleContext>,
    objective: OracleObjective,
    /// The solved shoe, for the shoe objective. Shared, because every look-ahead
    /// context clones the strategies.
    plan: Option<Arc<ShoePlan>>,
    /// Whether it sets its own bets, for the shoe objective. [FR-BET-011]
    choose_bets: bool,
    /// The solved shoe when there is a bankroll.
    money_plan: Option<MoneyPlan>,
    /// The round in progress, from `plan_round`.
    round: Option<RoundPlan>,
}

/// The stake of the round in progress.
#[derive(Clone, Copy)]
struct RoundPlan {
    money: RoundMoney,
    bet: u32,
}

/// A copy gets no context. Contexts hold copies of every strategy, so one left
/// unused (`explore` can play without asking its base) would otherwise be nested
/// inside the next, and that inside the one after, without end.
///
/// Nor does it get the money plan, which grows as it is used and so cannot be
/// shared: a copy asked to play solves its own.
impl Clone for OracleShoeStrategy {
    fn clone(&self) -> Self {
        Self {
            context: None,
            objective: self.objective,
            plan: self.plan.clone(),
            choose_bets: self.choose_bets,
            money_plan: None,
            round: self.round,
        }
    }
}

impl std::fmt::Debug for OracleShoeStrategy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OracleShoeStrategy")
            .field("has_context", &self.context.is_some())
            .field("objective", &self.objective)
            .field("choose_bets", &self.choose_bets)
            .finish()
    }
}

impl OracleShoeStrategy {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_objective(objective: OracleObjective) -> Self {
        Self { objective, ..Self::default() }
    }

    /// Set its own bets within the table limits. Only for the shoe objective;
    /// `round` leaves them to the seat's bettor. [FR-BET-011]
    pub fn choosing_bets(self) -> Self {
        Self { choose_bets: true, ..self }
    }

    fn range(&self, money: &RoundMoney) -> BetRange {
        if self.choose_bets {
            BetRange { min: money.limits.min, max: money.limits.max, fixed: false }
        } else {
            BetRange { min: money.limits.min, max: money.bettor_units, fixed: true }
        }
    }

    /// What the plan for unlimited funds counts a round as.
    fn bets(&self) -> Bets {
        match self.round {
            Some(round) if self.choose_bets => Bets::Chosen(round.money.limits),
            _ => Bets::PerUnit,
        }
    }

    /// The action that starts the best line from here to the cut card. The plan
    /// is solved once per shoe, and again if play is somewhere it does not
    /// cover. [FR-STRAT-025]
    fn decide_for_shoe(
        &mut self,
        mut ctx: OracleContext,
        view: &DecisionView,
        round_cost: f64,
    ) -> Action {
        let round = self.round;
        let legal = TIE_BREAK_ORDER.into_iter().filter(|&a| view.allowed.is_allowed(a)).map(Decision::Play);
        if view.extra_bets.is_finite() {
            let round = round.expect("oracle_shoe: no plan_round() before a round with a bankroll");
            return play(self.decide_for_money(ctx, legal, round));
        }
        assert!(round.is_some() || !self.choose_bets, "oracle_shoe: no plan_round() before the deal");
        let bets = self.bets();
        let mut ahead = Lookahead::new(ctx.my_seat, &mut ctx.strategies, &mut ctx.seat_rngs);
        let mut lines = RoundLines::from(&ctx.table, legal, &mut ahead);

        let shoe = ctx.table.shoe();
        let plan = match self.plan.take() {
            Some(plan)
                if plan.is_for(shoe, bets)
                    && lines.covered_by(|p| plan.best_from(Some(p)).is_some()) =>
            {
                plan
            }
            _ => Arc::new(ShoePlan::solve(shoe, lines.take_ends(), &mut ahead, bets, round_cost)),
        };
        let bet = round.filter(|_| self.choose_bets).map_or(1.0, |r| r.bet as f64);
        let best = lines
            .best_decision(|l| l.net * bet + plan.best_from(l.end).expect("a plan for every line"))
            .expect("a legal action");
        self.plan = Some(plan);
        play(best)
    }

    /// The best of `options` with a bankroll, from what the seat really has and
    /// has left to play. Ties go to the earlier option. [FR-BET-011]
    fn decide_for_money(
        &mut self,
        mut ctx: OracleContext,
        options: impl Iterator<Item = Decision>,
        round: RoundPlan,
    ) -> Decision {
        let mut ahead = Lookahead::with_bankroll(ctx.my_seat, &mut ctx.strategies, &mut ctx.seat_rngs);
        // The table holds the seat's funds, so these are lines it can pay for.
        let mut lines = RoundLines::from(&ctx.table, options, &mut ahead);

        let (shoe, range) = (ctx.table.shoe(), self.range(&round.money));
        let mut plan = match self.money_plan.take() {
            Some(plan) if plan.is_for(shoe, range) && lines.covered_by(|p| plan.covers(p)) => plan,
            _ => MoneyPlan::new(shoe, lines.take_ends(), &mut ahead, range),
        };
        let (money, left) = (tenths(round.money.bankroll), rounds_left(&round.money) - 1);
        let best = lines
            .best_decision(|l| {
                plan.final_money(l.end, left, money + tenths(l.net * round.bet as f64)) as f64
            })
            .expect("a decision to make");
        self.money_plan = Some(plan);
        best
    }

    /// Answer insurance or even money. Taking it exactly when the dealer has a
    /// blackjack wins the most, but with a bankroll that can end worse, as more
    /// money sometimes does. [FR-BET-011]
    fn answer_offer(&mut self, view: &InsuranceView, offer: fn(bool) -> Decision) -> bool {
        let wins = dealer_has_blackjack(view);
        let Some(round) = self.round.filter(|r| r.money.bankroll.is_finite()) else { return wins };
        let ctx = self.context.take().expect("oracle_shoe: no context set before an offer");
        self.decide_for_money(ctx, [offer(wins), offer(!wins)].into_iter(), round) == offer(true)
    }

    /// The bet that starts the best plan from here. [FR-BET-011]
    fn best_bet(&mut self, mut ctx: OracleContext, money: &RoundMoney, round_cost: f64) -> u32 {
        let position = ctx.table.shoe().cards_dealt();
        let shoe = ctx.table.shoe().clone();
        let starts = [(position, ctx.table)].into();
        if money.bankroll.is_finite() {
            let range = self.range(money);
            let mut ahead =
                Lookahead::with_bankroll(ctx.my_seat, &mut ctx.strategies, &mut ctx.seat_rngs);
            let mut plan = match self.money_plan.take() {
                Some(plan) if plan.is_for(&shoe, range) && plan.covers(position) => plan,
                _ => MoneyPlan::new(&shoe, starts, &mut ahead, range),
            };
            let bet = plan.best_bet(position, rounds_left(money), tenths(money.bankroll));
            self.money_plan = Some(plan);
            return bet;
        }
        let mut ahead = Lookahead::new(ctx.my_seat, &mut ctx.strategies, &mut ctx.seat_rngs);
        let bets = Bets::Chosen(money.limits);
        let plan = match self.plan.take() {
            Some(plan) if plan.is_for(&shoe, bets) && plan.best_bet(position).is_some() => plan,
            _ => Arc::new(ShoePlan::solve(&shoe, starts, &mut ahead, bets, round_cost)),
        };
        let bet = plan.best_bet(position).expect("the plan starts here");
        self.plan = Some(plan);
        bet
    }
}

/// Rounds left in the session, this one included. No shoe lasts `u32::MAX`.
fn rounds_left(money: &RoundMoney) -> u32 {
    money.rounds_left.min(u32::MAX as u64) as u32
}

/// Tie-break order: Stand > Hit > Double > Split > Surrender.
/// Iterating in this order with strict `>` gives the right priority.
pub(crate) const TIE_BREAK_ORDER: [Action; 5] = [
    Action::Stand,
    Action::Hit,
    Action::Double,
    Action::Split,
    Action::Surrender,
];

/// Recursive mini-driver: plays out a round from the given step, searching
/// all legal actions at the oracle's own decision points, using other seats'
/// real strategies for their decisions. Returns the best achievable net for
/// the oracle's seat.
fn best_net_for_oracle(
    mut table: Table,
    mut strategies: Vec<Box<dyn Strategy>>,
    mut seat_rngs: Vec<SeatRng>,
    oracle_seat: usize,
    step: Step,
) -> f64 {
    match step {
        Step::NeedDecision { seat, hand_idx, mut view } => {
            if seat == oracle_seat {
                let mut best = f64::NEG_INFINITY;
                for &action in &TIE_BREAK_ORDER {
                    if !view.allowed.is_allowed(action) {
                        continue;
                    }
                    let t2 = table.clone();
                    let s2 = strategies.clone();
                    let r2 = seat_rngs.clone();
                    let mut t2 = t2;
                    let next = t2.apply(Decision::Play(action), &mut ());
                    let net = best_net_for_oracle(t2, s2, r2, oracle_seat, next);
                    if net > best {
                        best = net;
                    }
                }
                best
            } else {
                view.hole_card = visible_hole_card(&*strategies[seat], &table);
                let action =
                    look_ahead_play(&mut *strategies[seat], &table, seat, hand_idx, &view, &mut seat_rngs[seat]);
                let next = table.apply(Decision::Play(action), &mut ());
                best_net_for_oracle(table, strategies, seat_rngs, oracle_seat, next)
            }
        }
        Step::NeedInsurance { seat, mut view } => {
            // The oracle's own seat too: a seat can override its oracle's answer.
            view.hole_card = visible_hole_card(&*strategies[seat], &table);
            let take = strategies[seat].insurance(&view, &mut seat_rngs[seat]);
            let next = table.apply(Decision::Insurance(take), &mut ());
            best_net_for_oracle(table, strategies, seat_rngs, oracle_seat, next)
        }
        Step::NeedEvenMoney { seat, mut view } => {
            view.hole_card = visible_hole_card(&*strategies[seat], &table);
            let take = strategies[seat].even_money(&view, &mut seat_rngs[seat]);
            let next = table.apply(Decision::EvenMoney(take), &mut ());
            best_net_for_oracle(table, strategies, seat_rngs, oracle_seat, next)
        }
        Step::RoundComplete(result) => result.seats[oracle_seat].total_net,
    }
}

fn play(decision: Decision) -> Action {
    match decision {
        Decision::Play(action) => action,
        offer => unreachable!("{offer:?} is not a play"),
    }
}

/// Whether the hole card in the view gives the dealer a blackjack.
fn dealer_has_blackjack(view: &InsuranceView) -> bool {
    view.hole_card.is_some_and(|hole| {
        matches!((view.dealer_up.value(), hole.value()), (1, 10) | (10, 1))
    })
}

impl Strategy for OracleShoeStrategy {
    fn id(&self) -> &str {
        "oracle_shoe"
    }

    fn decide(&mut self, view: &DecisionView, _rng: &mut SeatRng) -> Action {
        let ctx = self.context.take().expect("oracle_shoe: no context set before decide()");
        if let OracleObjective::Shoe { round_cost } = self.objective {
            return self.decide_for_shoe(ctx, view, round_cost);
        }

        let mut best_action = Action::Stand;
        let mut best_net = f64::NEG_INFINITY;

        for &action in &TIE_BREAK_ORDER {
            if !view.allowed.is_allowed(action) {
                continue;
            }
            let mut t = ctx.table.clone();
            let s = ctx.strategies.clone();
            let r = ctx.seat_rngs.clone();
            let next = t.apply(Decision::Play(action), &mut ());
            let net = best_net_for_oracle(t, s, r, ctx.my_seat, next);
            if net > best_net {
                best_net = net;
                best_action = action;
            }
        }

        best_action
    }

    fn insurance(&mut self, view: &InsuranceView, _rng: &mut SeatRng) -> bool {
        self.answer_offer(view, Decision::Insurance)
    }

    fn even_money(&mut self, view: &InsuranceView, _rng: &mut SeatRng) -> bool {
        self.answer_offer(view, Decision::EvenMoney)
    }

    fn needs_predictable_table(&self) -> bool {
        matches!(self.objective, OracleObjective::Shoe { .. })
    }

    fn plan_round(&mut self, ctx: OracleContext, money: &RoundMoney) -> Option<u32> {
        let OracleObjective::Shoe { round_cost } = self.objective else { return None };
        let limited = money.bankroll.is_finite();
        // The config loader keeps other tables out.
        assert!(!limited || (ctx.strategies.len() == 1 && round_cost == 0.0));
        let bet = if self.choose_bets {
            self.best_bet(ctx, money, round_cost)
        } else if limited {
            money.bettor_units.min(money.bankroll as u32)
        } else {
            money.bettor_units
        };
        self.round = Some(RoundPlan { money: *money, bet });
        self.choose_bets.then_some(bet)
    }

    fn privileges(&self) -> Privileges {
        Privileges::HOLE_CARD.union(Privileges::SHOE_ORDER)
    }

    fn set_oracle_context(&mut self, ctx: OracleContext) {
        self.context = Some(ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bj_core::card::*;
    use bj_core::rules::Rules;
    use bj_core::Shoe;
    use rand::SeedableRng;

    /// Helper: build a 1-seat table with a stacked shoe and run oracle_shoe
    /// through a full round via manual driver loop.
    fn run_oracle_shoe_round(shoe_order: Vec<Card>, rules: Rules) -> f64 {
        let shoe = Shoe::from_order(shoe_order);
        let mut table = Table::with_shoe(rules.clone(), shoe);
        let mut oracle = OracleShoeStrategy::new();
        let strategies: Vec<Box<dyn Strategy>> = vec![Box::new(oracle.clone())];
        let mut seat_rngs = vec![SeatRng::seed_from_u64(42)];

        let mut step = table.begin_round(&mut ());

        loop {
            match step {
                Step::NeedDecision { seat, ref view, .. } => {
                    let ctx = OracleContext {
                        table: table.clone(),
                        strategies: strategies.clone(),
                        seat_rngs: seat_rngs.clone(),
                        my_seat: seat,
                    };
                    oracle.set_oracle_context(ctx);
                    let action = oracle.decide(view, &mut seat_rngs[seat]);
                    step = table.apply(Decision::Play(action), &mut ());
                }
                Step::NeedInsurance { seat, ref view } => {
                    let ctx = OracleContext {
                        table: table.clone(),
                        strategies: strategies.clone(),
                        seat_rngs: seat_rngs.clone(),
                        my_seat: seat,
                    };
                    oracle.set_oracle_context(ctx);
                    let take = oracle.insurance(view, &mut seat_rngs[seat]);
                    step = table.apply(Decision::Insurance(take), &mut ());
                }
                Step::NeedEvenMoney { seat, ref view } => {
                    let ctx = OracleContext {
                        table: table.clone(),
                        strategies: strategies.clone(),
                        seat_rngs: seat_rngs.clone(),
                        my_seat: seat,
                    };
                    oracle.set_oracle_context(ctx);
                    let take = oracle.even_money(view, &mut seat_rngs[seat]);
                    step = table.apply(Decision::EvenMoney(take), &mut ());
                }
                Step::RoundComplete(result) => {
                    return result.seats[0].total_net;
                }
            }
        }
    }

    #[test]
    fn oracle_shoe_stands_when_dealer_busts() {
        // Player: T+6=16, Dealer: 6 up + T hole = 16, next card = T → dealer busts.
        // Standing wins (+1); hitting draws T and busts (-1).
        // Oracle should stand.
        let shoe = vec![
            Card::new(TEN),   // P card 1
            Card::new(SIX),   // D up
            Card::new(SIX),   // P card 2
            Card::new(TEN),   // D hole
            Card::new(TEN),   // next card (dealer draw or player hit)
        ];
        let rules = Rules { seats: 1, ..Rules::default() };
        let net = run_oracle_shoe_round(shoe, rules);
        assert!(net > 0.0, "oracle should win by standing, net={net}");
    }

    #[test]
    fn oracle_shoe_hits_when_stand_loses() {
        // Player: T+2=12, Dealer: T up + 7 hole = 17. Next card = 9.
        // Standing: 12 vs 17 → lose (-1).
        // Hitting: 12+9=21 vs 17 → win (+1).
        // Oracle should hit.
        let shoe = vec![
            Card::new(TEN),   // P card 1
            Card::new(TEN),   // D up (value 10)
            Card::new(TWO),   // P card 2
            Card::new(SEVEN), // D hole
            Card::new(NINE),  // P hit card → 21
        ];
        let rules = Rules { seats: 1, ..Rules::default() };
        let net = run_oracle_shoe_round(shoe, rules);
        assert!(net > 0.0, "oracle should win by hitting, net={net}");
    }

    #[test]
    fn oracle_shoe_tie_break_prefers_stand() {
        // Player: T+T=20, Dealer: T up + T hole = 20.
        // Standing pushes (net=0). Every other action is worse (hit/double bust,
        // split loses cards). Extra cards for the Split branch's tree search.
        let shoe = vec![
            Card::new(TEN),   // P card 1
            Card::new(TEN),   // D up
            Card::new(TEN),   // P card 2
            Card::new(TEN),   // D hole
            Card::new(FIVE),  // spare cards for oracle tree search
            Card::new(TWO),
            Card::new(THREE),
            Card::new(FOUR),
            Card::new(SIX),
            Card::new(SEVEN),
            Card::new(EIGHT),
            Card::new(NINE),
        ];
        let rules = Rules { seats: 1, ..Rules::default() };
        let net = run_oracle_shoe_round(shoe, rules);
        assert!((net - 0.0).abs() < 1e-9, "oracle should push by standing, net={net}");
    }
}
