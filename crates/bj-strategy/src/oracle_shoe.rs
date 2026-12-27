// [FR-STRAT-016]

use std::sync::Arc;

use bj_core::action::{Action, Decision};
use bj_core::view::{DecisionView, InsuranceView};
use bj_core::{Step, Table};

use crate::shoe_plan::{Lookahead, RoundLines, ShoePlan};
use crate::strategy::{visible_hole_card, OracleContext, Privileges, SeatRng, Strategy};

/// What the oracle plays for. [FR-STRAT-025]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum OracleObjective {
    /// The best net for the round in progress, whatever it leaves behind.
    #[default]
    Round,
    /// The best total net from here to the cut card, less `round_cost` for each
    /// round played, both per unit of the initial bet. Needs unlimited funds and
    /// `Strategy::needs_predictable_table`.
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
}

/// A copy gets no context. Contexts hold copies of every strategy, so one left
/// unused (`explore` can play without asking its base) would otherwise be nested
/// inside the next, and that inside the one after, without end.
impl Clone for OracleShoeStrategy {
    fn clone(&self) -> Self {
        Self { context: None, objective: self.objective, plan: self.plan.clone() }
    }
}

impl std::fmt::Debug for OracleShoeStrategy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OracleShoeStrategy")
            .field("has_context", &self.context.is_some())
            .field("objective", &self.objective)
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

    /// The action that starts the best line from here to the cut card. The plan
    /// is solved once per shoe, and again if play is somewhere it does not
    /// cover. [FR-STRAT-025]
    fn decide_for_shoe(
        &mut self,
        mut ctx: OracleContext,
        view: &DecisionView,
        round_cost: f64,
    ) -> Action {
        debug_assert_eq!(view.extra_bets, f64::INFINITY, "a plan does not follow the bankroll");
        let mut ahead = Lookahead::new(ctx.my_seat, &mut ctx.strategies, &mut ctx.seat_rngs);
        let legal = TIE_BREAK_ORDER.into_iter().filter(|&a| view.allowed.is_allowed(a));
        let mut lines = RoundLines::from(&ctx.table, legal, &mut ahead);

        let shoe = ctx.table.shoe();
        let plan = match self.plan.take() {
            Some(plan) if plan.is_for(shoe) && lines.covered_by(&plan) => plan,
            _ => Arc::new(ShoePlan::solve(shoe, lines.take_ends(), &mut ahead, round_cost)),
        };
        let action = lines.best_action(&plan).expect("a legal action and a plan for every line");
        self.plan = Some(plan);
        action
    }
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
        Step::NeedDecision { seat, mut view, .. } => {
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
                let action = strategies[seat].decide(&view, &mut seat_rngs[seat]);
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
        dealer_has_blackjack(view)
    }

    fn even_money(&mut self, view: &InsuranceView, _rng: &mut SeatRng) -> bool {
        dealer_has_blackjack(view)
    }

    fn needs_predictable_table(&self) -> bool {
        matches!(self.objective, OracleObjective::Shoe { .. })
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
