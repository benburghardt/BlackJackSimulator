//! A pair at the split limit is played by its total, and the book reference
//! agrees. [FR-STRAT-003] [FR-IO-007] [FR-IO-009]

use bj_core::{AllowedActions, Rules};
use bj_sim::chunk::run_chunk;
use bj_sim::collector::RoundCollector;
use bj_sim::rows::DecisionKind;
use bj_sim::excel_aggregator::ExcelAccumulator;
use bj_sim::{Betting, ReferenceCharts};
use bj_strategy::{book_card, ChartStrategy, Strategy};

const STAND: u8 = 1;

#[test]
fn book_card_agrees_with_itself_when_pairs_cannot_be_split() {
    let rules = Rules { max_split_hands: 1, ..Rules::default() };
    let das = rules.double_after_split;
    let strategies: Vec<Box<dyn Strategy>> = vec![Box::new(ChartStrategy::new(book_card(), das))];
    let refs = ReferenceCharts::for_rules(&rules);
    let mut coll = RoundCollector::new(0, refs.clone(), rules.shoe_size());
    let mut excel = vec![ExcelAccumulator::new(false)];
    let result = run_chunk(
        &rules, &strategies, &Betting::one_unit(1), 11, 0, 5_000, Some(&mut coll), 1, Some(&mut excel), Some(&refs),
    );

    let seat = &result.seat_accumulators[0];
    assert!(seat.book_comparisons > 4_000);
    assert_eq!(seat.book_agreements, seat.book_comparisons);

    let mut nines = 0;
    for row in coll.decision_rows.iter().filter(|r| r.decision_kind == DecisionKind::Play) {
        assert_eq!(row.allowed_mask & AllowedActions::SPLIT as u16, 0);
        assert_eq!(row.action, row.book_action);
        if row.p_cards == [9, 9] {
            nines += 1;
            assert_eq!(row.action, STAND, "9-9 is hard 18");
        }
    }
    assert!(nines > 0);
}
