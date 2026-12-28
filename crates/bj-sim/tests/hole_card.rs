//! The hole card must not leak through the shoe composition into recorded
//! decisions or the agent environment. [FR-ENGINE-002]

use std::collections::HashMap;

use bj_core::{Action, Rules};
use bj_sim::chunk::run_chunk;
use bj_sim::collector::RoundCollector;
use bj_sim::config::SeatConfig;
use bj_sim::env::{AgentEnv, EnvStep};
use bj_sim::{Betting, ReferenceCharts};
use bj_strategy::{book_card, ChartStrategy, Strategy};

/// Under US peek every decision is made with one burn card and the hole card
/// unseen, so the recorded composition holds two more cards than the shoe.
const UNSEEN_OUTSIDE_SHOE: u16 = 2;

#[test]
fn decision_rows_count_the_hole_card_as_unseen() {
    let rules = Rules::default();
    let strategies: Vec<Box<dyn Strategy>> =
        vec![Box::new(ChartStrategy::new(book_card(), rules.double_after_split))];
    let mut coll =
        RoundCollector::new(0, ReferenceCharts::for_rules(&rules), rules.shoe_size());
    run_chunk(&rules, &strategies, &Betting::one_unit(1), 5, 0, 500, Some(&mut coll), 1, None, None);
    assert!(coll.decision_rows.len() > 400);
    for row in &coll.decision_rows {
        let unseen: u16 = row.remaining_by_rank.iter().sum();
        assert_eq!(unseen, row.cards_remaining + UNSEEN_OUTSIDE_SHOE);
    }
}

#[test]
fn agent_observations_count_the_hole_card_as_unseen() {
    let seat = SeatConfig { strategy: "agent".into(), params: HashMap::new() };
    let mut env = AgentEnv::new(Rules::default(), vec![seat], 5).unwrap();
    for _ in 0..500 {
        let mut obs = env.reset().unwrap();
        loop {
            let unseen: u16 = obs.features.remaining_by_rank.iter().sum();
            assert_eq!(unseen, obs.features.cards_remaining + UNSEEN_OUTSIDE_SHOE);
            let action = if obs.features.p_total < 17 { Action::Hit } else { Action::Stand };
            match env.step(action).unwrap() {
                EnvStep::Decision(next) => obs = next,
                EnvStep::Done { .. } => break,
            }
        }
    }
}
