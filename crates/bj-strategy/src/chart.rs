// [FR-STRAT-003]

use bj_core::action::{Action, AllowedActions};
use bj_core::card::Card;
use bj_core::rules::{HoleCardRule, Rules, SurrenderRule};
use bj_core::view::DecisionView;
use bj_core::Hand;
use serde::{Deserialize, Serialize};

use crate::cell::CellCode;
use crate::strategy::{Privileges, SeatRng, Strategy};

/// Dealer up-card column index: value 2–10 → 0–8, Ace(1) → 9.
#[inline]
fn dealer_col(up_value: u8) -> usize {
    match up_value {
        2..=10 => (up_value - 2) as usize,
        1 => 9, // Ace
        _ => unreachable!(),
    }
}

/// Compiled strategy chart with flat array lookup.
///
/// - `hard[i][j]`: hard total (4..=21) → i = total - 4, j = dealer_col
/// - `soft[i][j]`: soft total (12..=21, with ace counted as 11) → i = total - 12, j = dealer_col
///   Note: soft 12 = A+A (can't split), included as index 0
/// - `pairs[i][j]`: pair value (1..=10, where 1=Ace) → i = value - 1, j = dealer_col
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompiledChart {
    pub id: String,
    pub name: String,
    /// hard[18][10]: rows for hard 4–21
    pub hard: [[CellCode; 10]; 18],
    /// soft[10][10]: rows for soft 12–21
    pub soft: [[CellCode; 10]; 10],
    /// pairs[10][10]: rows for pair value 1(A)–10
    pub pairs: [[CellCode; 10]; 10],
}

/// One of the three tables of a chart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum ChartTable {
    Hard,
    Soft,
    Pairs,
}

/// Which cell of a chart a hand is played from, indexed as in [`CompiledChart`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct CellRef {
    pub table: ChartTable,
    pub row: usize,
    pub col: usize,
}

/// What a chart needs to know about a hand.
struct ChartHand {
    /// Card value of a two-card pair.
    pair: Option<u8>,
    /// Best total, if it is soft.
    soft: Option<u8>,
    hard: u8,
    up: Card,
    allowed: AllowedActions,
}

impl CompiledChart {
    /// The action this chart takes in the given state. [FR-STRAT-003]
    ///
    /// The one place charts are read: playing a seat and scoring other seats
    /// against a reference chart must not differ.
    pub fn action(&self, view: &DecisionView, das: bool) -> Action {
        self.action_at(self.locate(view), view.allowed, das)
    }

    /// The action a cell gives when only `allowed` can be played.
    pub fn action_at(&self, cell: CellRef, allowed: AllowedActions, das: bool) -> Action {
        let action = self.cell(cell).resolve(allowed, das);
        // Hitting is barred only on a split ace, which then stands. [FR-ENGINE-007]
        if allowed.is_allowed(action) { action } else { Action::Stand }
    }

    /// Look up the cell code for a given hand state.
    pub fn lookup(&self, view: &DecisionView) -> CellCode {
        self.cell(self.locate(view))
    }

    pub fn cell(&self, at: CellRef) -> CellCode {
        match at.table {
            ChartTable::Hard => self.hard[at.row][at.col],
            ChartTable::Soft => self.soft[at.row][at.col],
            ChartTable::Pairs => self.pairs[at.row][at.col],
        }
    }

    fn locate(&self, view: &DecisionView) -> CellRef {
        self.find(ChartHand {
            pair: (view.is_pair && view.num_cards == 2).then(|| view.cards[0].value()),
            soft: view.is_soft.then_some(view.best_total),
            hard: view.hard_total,
            up: view.dealer_up,
            allowed: view.allowed,
        })
    }

    /// The cell a hand is played from against `up` when only `allowed` can be
    /// played. For a viewer, which has the cards but no `DecisionView`.
    /// [FR-VIZ-008]
    pub fn locate_hand(&self, hand: &Hand, up: Card, allowed: AllowedActions) -> CellRef {
        self.find(ChartHand {
            pair: (hand.is_pair() && hand.num_cards() == 2).then(|| hand.cards[0].value()),
            soft: hand.is_soft().then(|| hand.best_total()),
            hard: hand.hard_total(),
            up,
            allowed,
        })
    }

    /// Lookup order (§6.2):
    /// 1. If pair + split allowed + pair cell is a split code → use pair cell
    /// 2. Else soft hand → soft table
    /// 3. Else → hard table
    ///
    /// A pair the table will not let split (`allowed`) is looked up by its
    /// total, except that `Rp` still surrenders if it can.
    #[inline]
    fn find(&self, hand: ChartHand) -> CellRef {
        let col = dealer_col(hand.up.value());

        // Check pair table first.
        if let Some(pair_value) = hand.pair {
            let row = (pair_value - 1) as usize; // value 1(A)→0, 2→1, ..., 10→9
            let cell = self.pairs[row][col];
            let can_split = hand.allowed.is_allowed(Action::Split);
            let surrenders = cell == CellCode::Rp && hand.allowed.is_allowed(Action::Surrender);
            if (can_split && cell.is_split()) || surrenders {
                return CellRef { table: ChartTable::Pairs, row, col };
            }
            // Fall through to soft/hard if pair cell is not a split code
            // or the pair can't be split.
        }

        // Soft hand → soft table.
        if let Some(total @ 12..=21) = hand.soft {
            return CellRef { table: ChartTable::Soft, row: (total - 12) as usize, col };
        }

        // Hard table.
        let total = hand.hard.clamp(4, 21);
        CellRef { table: ChartTable::Hard, row: (total - 4) as usize, col }
    }

    /// Whether both charts hit and stand on the same totals once a hand can do
    /// nothing else. [FR-IO-012]
    pub fn hits_and_stands_like(&self, other: &Self) -> bool {
        let allowed = AllowedActions::new(AllowedActions::HIT | AllowedActions::STAND);
        let plays = |chart: &Self| -> Vec<Action> {
            let cells = chart.hard.iter().chain(&chart.soft).flatten();
            cells.map(|cell| cell.resolve(allowed, true)).collect()
        };
        plays(self) == plays(other)
    }

    /// The first play on two cards of these values, with a chart column for the
    /// up-card. [FR-IO-012]
    pub fn first_play(&self, values: [u8; 2], col: usize, rules: &Rules) -> Action {
        let allowed = allowed_on_two_cards(&values, col, rules);
        let mut hand = Hand::new();
        for value in values {
            hand.push(Card::new(value - 1));
        }
        let up = Card::new(if col == 9 { 0 } else { col as u8 + 1 });
        self.action_at(self.locate_hand(&hand, up, allowed), allowed, rules.double_after_split)
    }

    /// One message per play the chart asks for in cells where these rules never
    /// allow it, naming the cells. They play their fallback. `Ph` without
    /// double-after-split is not one of them: it says what to do then.
    /// [FR-ENGINE-007]
    pub fn unplayable_cells(&self, rules: &Rules) -> Vec<String> {
        let hard = (4..=21).map(|total| (format!("hard {total}"), &self.hard[total as usize - 4], hard_hand(total)));
        let soft = (12..=21).map(|total| {
            (format!("soft {total}"), &self.soft[total as usize - 12], vec![1, total - 11])
        });
        let pairs = (1..=10).map(|value| {
            let name = if value == 1 { "A".into() } else { value.to_string() };
            (format!("pairs {name}"), &self.pairs[value as usize - 1], vec![value, value])
        });
        let rows: Vec<_> = hard.chain(soft).chain(pairs).collect();

        let mut out = Vec::new();
        for (action, verb) in
            [(Action::Double, "double"), (Action::Split, "split"), (Action::Surrender, "surrender")]
        {
            let mut cells = Vec::new();
            for (name, row, cards) in &rows {
                let is_pair_row = name.starts_with("pairs");
                let ups: Vec<&str> = (0..10)
                    .filter(|&col| {
                        // Any other code in a pair row is never looked up.
                        (!is_pair_row || row[col].is_split())
                            && first_choice(row[col]) == action
                            && !(allowed_on_two_cards(cards, col, rules).is_allowed(action)
                                && (action != Action::Split || is_pair_row))
                    })
                    .map(|col| ["2", "3", "4", "5", "6", "7", "8", "9", "T", "A"][col])
                    .collect();
                if !ups.is_empty() {
                    cells.push(format!("{name} vs {}", ups.join(",")));
                }
            }
            if !cells.is_empty() {
                out.push(format!(
                    "the rules never allow these cells to {verb}, so they play their fallback: {}",
                    cells.join("; ")
                ));
            }
        }
        out
    }
}

/// The play a cell asks for when everything is allowed.
fn first_choice(cell: CellCode) -> Action {
    match cell {
        CellCode::H => Action::Hit,
        CellCode::S => Action::Stand,
        CellCode::Dh | CellCode::Ds => Action::Double,
        CellCode::P | CellCode::Ph => Action::Split,
        CellCode::Rh | CellCode::Rs | CellCode::Rp => Action::Surrender,
    }
}

/// Card values of a hard total, in two cards where that is possible.
fn hard_hand(total: u8) -> Vec<u8> {
    match total {
        21 => vec![7, 7, 7],
        _ => vec![total / 2, total - total / 2],
    }
}

/// What the engine allows as the first play on a hand of these card values. An
/// early surrender offer and the play after it count as one.
pub fn allowed_on_two_cards(values: &[u8], col: usize, rules: &Rules) -> AllowedActions {
    let mut hand = Hand::new();
    for &value in values {
        hand.push(Card::new(value - 1));
    }
    let surrender = match rules.surrender {
        SurrenderRule::None => false,
        // Offered only after a peek.
        SurrenderRule::Late => rules.hole_card == HoleCardRule::UsPeek,
        SurrenderRule::EarlyAll => true,
        SurrenderRule::EarlyExceptAce => col != 9,
    };
    AllowedActions::compute(&hand, rules, surrender, 1)
}

/// Default chart: Stand on hard 17+ and soft 19+, Hit otherwise.
impl Default for CompiledChart {
    fn default() -> Self {
        let mut hard = [[CellCode::H; 10]; 18];
        // Hard 17–21 → Stand (indices 13–17)
        for row in &mut hard[13..] {
            *row = [CellCode::S; 10];
        }

        let mut soft = [[CellCode::H; 10]; 10];
        // Soft 19–21 → Stand (indices 7–9, since soft 12 is index 0)
        for row in &mut soft[7..] {
            *row = [CellCode::S; 10];
        }

        let pairs = [[CellCode::H; 10]; 10];

        CompiledChart {
            id: String::new(),
            name: String::new(),
            hard,
            soft,
            pairs,
        }
    }
}

/// A strategy backed by a compiled chart.
#[derive(Debug, Clone)]
pub struct ChartStrategy {
    chart: CompiledChart,
    das: bool,
}

impl ChartStrategy {
    pub fn new(chart: CompiledChart, das: bool) -> Self {
        Self { chart, das }
    }

    pub fn chart(&self) -> &CompiledChart {
        &self.chart
    }
}

impl Strategy for ChartStrategy {
    fn id(&self) -> &str {
        &self.chart.id
    }

    fn decide(&mut self, view: &DecisionView, _rng: &mut SeatRng) -> Action {
        self.chart.action(view, self.das)
    }

    fn privileges(&self) -> Privileges {
        Privileges::NONE
    }

    fn chart(&self) -> Option<&CompiledChart> {
        Some(&self.chart)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bj_core::action::AllowedActions;
    use bj_core::card::Card;

    fn make_view(
        cards: &[u8],
        dealer_up: u8,
        allowed_bits: u8,
    ) -> DecisionView {
        let card_objs: Vec<Card> = cards.iter().map(|&r| Card::new(r)).collect();
        let mut hand = bj_core::Hand::new();
        for &c in &card_objs {
            hand.push(c);
        }
        DecisionView {
            cards: card_objs.into(),
            best_total: hand.best_total(),
            hard_total: hand.hard_total(),
            is_soft: hand.is_soft(),
            is_pair: hand.is_pair(),
            num_cards: hand.num_cards(),
            is_split_hand: false,
            split_depth: 0,
            num_hands: 1,
            extra_bets: f64::INFINITY,
            dealer_up: Card::new(dealer_up),
            allowed: AllowedActions::new(allowed_bits),
            cards_remaining: 312,
            remaining_by_value: [0; 11],
            running_count: 0,
            true_count: 0.0,
            hole_card: None,
        }
    }

    #[test]
    fn default_chart_hard_stand_17_plus() {
        let chart = CompiledChart::default();
        // Hard 17 vs dealer 2 should be Stand
        let view = make_view(
            &[bj_core::card::TEN, bj_core::card::SEVEN],
            bj_core::card::TWO,
            AllowedActions::HIT | AllowedActions::STAND,
        );
        assert_eq!(chart.lookup(&view), CellCode::S);
    }

    #[test]
    fn default_chart_hard_hit_below_17() {
        let chart = CompiledChart::default();
        // Hard 12 vs dealer 2 should be Hit
        let view = make_view(
            &[bj_core::card::TEN, bj_core::card::TWO],
            bj_core::card::TWO,
            AllowedActions::HIT | AllowedActions::STAND,
        );
        assert_eq!(chart.lookup(&view), CellCode::H);
    }

    #[test]
    fn default_chart_soft_stand_19_plus() {
        let chart = CompiledChart::default();
        // Soft 19 (A+8) vs dealer 2 should be Stand
        let view = make_view(
            &[bj_core::card::ACE, bj_core::card::EIGHT],
            bj_core::card::TWO,
            AllowedActions::HIT | AllowedActions::STAND,
        );
        assert_eq!(chart.lookup(&view), CellCode::S);
    }

    #[test]
    fn default_chart_soft_hit_below_19() {
        let chart = CompiledChart::default();
        // Soft 17 (A+6) vs dealer 2 should be Hit
        let view = make_view(
            &[bj_core::card::ACE, bj_core::card::SIX],
            bj_core::card::TWO,
            AllowedActions::HIT | AllowedActions::STAND,
        );
        assert_eq!(chart.lookup(&view), CellCode::H);
    }

    #[test]
    fn dealer_col_mapping() {
        assert_eq!(dealer_col(2), 0);
        assert_eq!(dealer_col(10), 8);
        assert_eq!(dealer_col(1), 9); // Ace
    }

    #[test]
    fn pair_lookup_split_code() {
        let mut chart = CompiledChart::default();
        // Set pair 8s to P
        chart.pairs[7] = [CellCode::P; 10]; // value 8 → index 7
        let view = make_view(
            &[bj_core::card::EIGHT, bj_core::card::EIGHT],
            bj_core::card::TWO,
            AllowedActions::HIT | AllowedActions::STAND | AllowedActions::SPLIT,
        );
        assert_eq!(chart.lookup(&view), CellCode::P);
    }

    #[test]
    fn pair_fallthrough_non_split_code() {
        let mut chart = CompiledChart::default();
        // Set pair 5s to Dh (not a split code)
        chart.pairs[4] = [CellCode::Dh; 10]; // value 5 → index 4
        // Should fall through to hard table (hard 10)
        let view = make_view(
            &[bj_core::card::FIVE, bj_core::card::FIVE],
            bj_core::card::TWO,
            AllowedActions::HIT | AllowedActions::STAND | AllowedActions::DOUBLE,
        );
        // Hard 10 is index 6, default is H
        assert_eq!(chart.lookup(&view), CellCode::H);
    }

    /// A pair that cannot be split is played by its total. [FR-STRAT-003]
    #[test]
    fn unsplittable_pair_plays_by_total() {
        use bj_core::card::*;
        let hit_stand = AllowedActions::HIT | AllowedActions::STAND;
        let with_double = hit_stand | AllowedActions::DOUBLE;
        let mut s = ChartStrategy::new(crate::loader::book_card(), true);
        let mut rng: SeatRng = rand::SeedableRng::seed_from_u64(0);
        for (rank, up, allowed, expected) in [
            (NINE, TWO, hit_stand, Action::Stand),   // hard 18
            (NINE, NINE, with_double, Action::Stand),
            (EIGHT, SIX, with_double, Action::Stand), // hard 16
            (EIGHT, TEN, hit_stand, Action::Hit),
            (SEVEN, FIVE, hit_stand, Action::Stand), // hard 14
            (SIX, FOUR, hit_stand, Action::Stand),   // hard 12
            (SIX, TWO, hit_stand, Action::Hit),
            (ACE, SIX, hit_stand, Action::Hit),      // soft 12
        ] {
            let view = make_view(&[rank, rank], up, allowed);
            assert_eq!(s.decide(&view, &mut rng), expected, "{rank}-{rank} vs {up}");
        }
    }

    /// [FR-ENGINE-007]
    #[test]
    fn names_the_cells_the_rules_cannot_play() {
        use bj_core::rules::DoubleOn;
        let book = crate::loader::book_card();
        assert!(book.unplayable_cells(&Rules::default()).is_empty());

        let no_split = book.unplayable_cells(&Rules { max_split_hands: 1, ..Rules::default() });
        assert_eq!(no_split.len(), 1);
        assert!(no_split[0].contains("to split"), "{no_split:?}");
        assert!(no_split[0].contains("pairs A vs 2,3,4,5,6,7,8,9,T,A; pairs 2 vs 4,5,6,7;"), "{no_split:?}");

        let doubles = book.unplayable_cells(&Rules { double_on: DoubleOn::TenEleven, ..Rules::default() });
        assert_eq!(doubles.len(), 1);
        assert!(doubles[0].contains("to double") && doubles[0].contains("hard 9 vs 3,4,5,6;"), "{doubles:?}");
        assert!(!doubles[0].contains("hard 10") && !doubles[0].contains("hard 11"), "{doubles:?}");
    }

    /// [FR-ENGINE-007]
    #[test]
    fn names_surrender_cells_by_when_surrender_is_offered() {
        let mut chart = CompiledChart::default();
        chart.hard[16 - 4] = [CellCode::Rh; 10];
        chart.pairs[7] = [CellCode::Rp; 10];
        let cells = |surrender, hole_card| {
            chart.unplayable_cells(&Rules { surrender, hole_card, ..Rules::default() })
        };
        let every = "hard 16 vs 2,3,4,5,6,7,8,9,T,A; pairs 8 vs 2,3,4,5,6,7,8,9,T,A";
        for (surrender, hole_card, named) in [
            (SurrenderRule::None, HoleCardRule::UsPeek, Some(every)),
            (SurrenderRule::Late, HoleCardRule::UsPeek, None),
            (SurrenderRule::Late, HoleCardRule::Enhc, Some(every)),
            (SurrenderRule::EarlyAll, HoleCardRule::Enhc, None),
            (SurrenderRule::EarlyExceptAce, HoleCardRule::UsPeek, Some("hard 16 vs A; pairs 8 vs A")),
        ] {
            let warnings = cells(surrender, hole_card);
            assert_eq!(warnings.len(), usize::from(named.is_some()), "{surrender:?} {warnings:?}");
            if let Some(named) = named {
                assert!(warnings[0].ends_with(&format!("fallback: {named}")), "{warnings:?}");
            }
        }
    }

    /// `Rp` still surrenders when the pair cannot be split. [FR-STRAT-003]
    #[test]
    fn unsplittable_rp_pair_surrenders_if_it_can() {
        let mut chart = CompiledChart::default();
        chart.pairs[7] = [CellCode::Rp; 10];
        let eights = [bj_core::card::EIGHT, bj_core::card::EIGHT];
        let hit_stand = AllowedActions::HIT | AllowedActions::STAND;
        let mut rng: SeatRng = rand::SeedableRng::seed_from_u64(0);
        let mut s = ChartStrategy::new(chart, true);
        let view = make_view(&eights, bj_core::card::TEN, hit_stand | AllowedActions::SURRENDER);
        assert_eq!(s.decide(&view, &mut rng), Action::Surrender);
        let view = make_view(&eights, bj_core::card::TEN, hit_stand);
        assert_eq!(s.decide(&view, &mut rng), Action::Hit); // hard 16, default chart
    }
}
