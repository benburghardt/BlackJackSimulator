//! Regenerating a run's rounds, and a player that moves through them in both
//! directions. Shared by `bjsim replay`, the event-log writer and the Phase 2
//! visualizer, so all three show the same rounds.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;

use serde::Serialize;

use bj_core::rules::HoleCardRule;
use bj_core::{GameEvent, RoundResult, Rules};
use bj_strategy::CompiledChart;

use crate::balance::{BalanceChart, BalanceHistory};
use crate::config::ExperimentConfig;
use crate::error::SimError;
use crate::event_log::RecordedLog;
use crate::live::{parse_single_table, LiveEvent, LiveTable, TableView};
use crate::manifest::Manifest;
use crate::model_file::check_unchanged;
use crate::resolve::{bet_model_file, chart_file, locate_charts};

/// Every round of a run, regenerated from its config in chunk order.
/// [FR-IO-005] [FR-VIZ-007]
#[derive(Clone)]
pub struct RunReplay {
    config: Arc<ExperimentConfig>,
    /// Keep dealing chunk 0 past its last round, as a live table does.
    endless: bool,
    table: LiveTable,
}

impl RunReplay {
    /// The rounds a run of `config` plays, from chunk 0 to the last.
    pub fn new(config: ExperimentConfig) -> Result<Self, SimError> {
        Self::build(Arc::new(config), false, 0)
    }

    /// The rounds of the run that wrote this `manifest.json`.
    pub fn from_manifest(text: &str) -> Result<Self, SimError> {
        let (manifest, config) = parse_manifest(text)?;
        check_models(&manifest, &config)?;
        Self::new(config)
    }

    /// Chunk 0 of an experiment, dealt without end. [FR-VIZ-001]
    pub fn live(config: ExperimentConfig) -> Result<Self, SimError> {
        Self::build(Arc::new(config), true, 0)
    }

    /// The same run from the start of `chunk`.
    pub fn at_chunk(&self, chunk: u64) -> Result<Self, SimError> {
        Self::build(self.config.clone(), self.endless, chunk)
    }

    fn build(config: Arc<ExperimentConfig>, endless: bool, chunk: u64) -> Result<Self, SimError> {
        let chunks = if endless { 1 } else { config.num_chunks() };
        if chunk >= chunks {
            return Err(SimError::Config(format!(
                "chunk {chunk} is out of range (last chunk is {})",
                chunks - 1
            )));
        }
        let table = LiveTable::at_chunk(&config, chunk)?;
        Ok(RunReplay { config, endless, table })
    }

    pub fn config(&self) -> &ExperimentConfig {
        &self.config
    }

    /// The chart each seat plays from, if it has one. [FR-VIZ-008]
    pub fn charts(&self) -> Vec<Option<CompiledChart>> {
        self.table.charts()
    }

    /// The next event, or `None` after the run's last round.
    pub fn next_event(&mut self) -> Result<Option<LiveEvent>, SimError> {
        if self.chunk_done() {
            if self.at_end() {
                return Ok(None);
            }
            *self = self.at_chunk(self.table.chunk() + 1)?;
        }
        Ok(Some(self.table.next_event()))
    }

    /// The result of the last round whose `RoundEnd` has been handed out.
    pub fn last_result(&self) -> Option<&RoundResult> {
        self.table.last_result()
    }

    /// Whether the run's chunk is over. A bankroll makes its length known only
    /// now. An endless table plays on. [FR-BET-006]
    fn chunk_done(&self) -> bool {
        !self.endless && self.table.has_played(self.config.rounds_in_chunk(self.table.chunk()))
    }

    fn at_end(&self) -> bool {
        self.chunk_done() && self.table.chunk() + 1 >= self.config.num_chunks()
    }
}

fn parse_manifest(text: &str) -> Result<(Manifest, ExperimentConfig), SimError> {
    let manifest = Manifest::from_json(text).map_err(|e| {
        SimError::Config(format!(
            "not a run's manifest.json ({e}); for a sweep, use the one in a point-NNN directory"
        ))
    })?;
    let config = manifest.config()?;
    Ok((manifest, config))
}

/// Refuse a run whose model files have changed since. [FR-STRAT-030]
fn check_models(manifest: &Manifest, config: &ExperimentConfig) -> Result<(), SimError> {
    for (recorded, seat) in manifest.seats.iter().zip(&config.seats) {
        if let (Some(model), Some(file)) = (&recorded.model, chart_file(seat)?) {
            check_unchanged(&file, &model.sha256)?;
        }
        if let (Some(model), Some(file)) = (&recorded.bet_model, bet_model_file(seat)) {
            check_unchanged(file, &model.sha256)?;
        }
    }
    Ok(())
}

/// Where a [`Player`]'s events come from.
#[derive(Clone)]
enum Source {
    Run(Box<RunReplay>),
    Log { log: Arc<RecordedLog>, next: usize },
}

impl Source {
    fn next_event(&mut self) -> Result<Option<LiveEvent>, SimError> {
        match self {
            Source::Run(run) => run.next_event(),
            Source::Log { log, next } => {
                let event = log.events.get(*next).cloned();
                *next += event.is_some() as usize;
                Ok(event)
            }
        }
    }

    fn at_chunk(&self, chunk: u64) -> Result<Self, SimError> {
        Ok(match self {
            Source::Run(run) => Source::Run(Box::new(run.at_chunk(chunk)?)),
            Source::Log { log, .. } => {
                Source::Log { log: log.clone(), next: log.events.partition_point(|e| e.chunk < chunk) }
            }
        })
    }

    /// The most rounds `chunk` can have; 0 when there is no such chunk. Only an
    /// experiment with a bankroll can play fewer.
    fn rounds_in_chunk(&self, chunk: u64) -> u64 {
        match self {
            // A live table's later rounds are in no run, so they have no address.
            Source::Run(run) if run.endless && chunk == 0 => run.config.chunk_rounds,
            Source::Run(run) if run.endless => 0,
            Source::Run(run) => run.config.rounds_in_chunk(chunk),
            Source::Log { log, .. } => {
                let end = log.events.partition_point(|e| e.chunk <= chunk);
                log.events[..end].last().filter(|e| e.chunk == chunk).map_or(0, |e| e.round + 1)
            }
        }
    }

    /// Whether the last round of `chunk`, which is being played, is over.
    fn chunk_done(&self, chunk: u64) -> bool {
        match self {
            Source::Run(run) => run.chunk_done(),
            Source::Log { log, next } => log.events.get(*next).is_none_or(|e| e.chunk != chunk),
        }
    }

    fn at_end(&self) -> bool {
        match self {
            Source::Run(run) => run.at_end(),
            Source::Log { log, next } => *next >= log.events.len(),
        }
    }

    fn rules(&self) -> &Rules {
        match self {
            Source::Run(run) => &run.config.rules,
            Source::Log { log, .. } => &log.rules,
        }
    }

    /// What each session starts with, and the minimum bet, if funds are limited.
    fn bankroll(&self) -> Option<(f64, f64)> {
        match self {
            Source::Run(run) => {
                let betting = &run.config.betting;
                betting.bankroll.map(|b| (b.units as f64, betting.limits.min as f64))
            }
            Source::Log { log, .. } => log.bankroll,
        }
    }

    fn dollars_per_unit(&self) -> Option<f64> {
        match self {
            Source::Run(run) => run.config.betting.dollars_per_unit,
            Source::Log { log, .. } => log.dollars_per_unit,
        }
    }

    fn bankrolls_known(&self) -> bool {
        match self {
            Source::Run(_) => true,
            Source::Log { log, .. } => log.bankrolls_known,
        }
    }

    /// The chart each seat plays from; `None` for a log that does not say.
    fn charts(&self) -> Option<Vec<Option<CompiledChart>>> {
        match self {
            Source::Run(run) => Some(run.charts()),
            Source::Log { log, .. } => log.charts.clone(),
        }
    }
}

/// Rounds between checkpoints: the most that stepping back has to replay.
const CHECKPOINT_ROUNDS: u64 = 100;

/// Events kept for [`Player::log`].
const LOG_EVENTS: usize = 200;

/// The state between two rounds of the current chunk.
#[derive(Clone)]
struct Checkpoint {
    /// The round dealt next.
    round: u64,
    /// Events of the chunk applied so far.
    played: u64,
    source: Source,
    view: TableView,
    /// The events before it, as in `Player::log`.
    log: VecDeque<LiveEvent>,
}

/// What a seat plays from. [FR-VIZ-008]
#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum SeatChart {
    Chart(Box<CompiledChart>),
    NoChart,
    /// An event log from before logs held charts.
    NotRecorded,
}

/// What does not change about a seat while a file is played.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SeatInfo {
    /// The strategy as the file names it.
    pub strategy: String,
    pub chart: SeatChart,
    /// The chart or model file it plays from, if any. [FR-VIZ-012]
    pub chart_file: Option<String>,
}

/// What a viewer needs to draw the current position.
#[derive(Debug, Clone, Serialize)]
pub struct Frame {
    pub chunk: u64,
    pub view: TableView,
    /// No event comes before this position.
    pub at_start: bool,
    /// No event comes after this position.
    pub at_end: bool,
}

/// Plays a live table, a finished run or an event log through a [`TableView`]:
/// forwards, backwards or straight to a round. [FR-VIZ-006] [FR-VIZ-007]
///
/// Moving back restores the nearest checkpoint and replays from it, since
/// neither the engine nor the view can undo an event.
pub struct Player {
    source: Source,
    view: TableView,
    chunk: u64,
    /// Events of the current chunk applied so far.
    played: u64,
    /// Checkpoints of the current chunk, oldest first; the first is its start.
    checkpoints: Vec<Checkpoint>,
    /// The last events applied, oldest first.
    log: VecDeque<LiveEvent>,
    /// Balances after each round of the current chunk that is over.
    balances: BalanceHistory,
    seats: Vec<SeatInfo>,
    /// The view of an empty table.
    empty_view: TableView,
}

impl Player {
    /// Open a file by what its extension says it is: an experiment (`.toml`),
    /// a run's manifest (`.json`) or an event log (`.jsonl`).
    /// Relative chart paths start at the current directory, as for `bjsim run`.
    pub fn open(file_name: &str, text: &str) -> Result<Self, SimError> {
        Self::open_with_charts_in(file_name, text, &[PathBuf::from(".")])
    }

    /// The same, with relative chart paths looked up in `folders`, in order.
    /// [FR-VIZ-012]
    pub fn open_with_charts_in(file_name: &str, text: &str, folders: &[PathBuf]) -> Result<Self, SimError> {
        let extension = file_name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
        let strategy_names =
            |c: &ExperimentConfig| c.seats.iter().map(|s| s.strategy.clone()).collect::<Vec<_>>();
        let names;
        let source = match extension.as_deref() {
            Some("toml") => {
                let mut config = parse_single_table(text)?;
                names = strategy_names(&config);
                locate_charts(&mut config.seats, folders)?;
                Source::Run(Box::new(RunReplay::live(config)?))
            }
            Some("json") => {
                let (manifest, mut config) = parse_manifest(text)?;
                names = strategy_names(&config);
                locate_charts(&mut config.seats, folders)?;
                check_models(&manifest, &config)?;
                Source::Run(Box::new(RunReplay::new(config)?))
            }
            Some("jsonl") => {
                let log = RecordedLog::parse(text)?;
                names = log.seats.clone();
                Source::Log { log: Arc::new(log), next: 0 }
            }
            _ => {
                return Err(SimError::Config(
                    "expected an experiment (.toml), a run's manifest.json or an event log (.jsonl)".into(),
                ))
            }
        };

        let charts = source.charts();
        let num_seats = names.len();
        let mut files = match &source {
            Source::Run(run) => run.config.seats.iter().map(chart_file).collect::<Result<Vec<_>, _>>()?,
            Source::Log { .. } => vec![None; names.len()],
        };
        let shared = match &charts {
            Some(charts) => charts.iter().map(|c| c.clone().map(Arc::new)).collect(),
            None => vec![None; names.len()],
        };
        let empty_view =
            TableView::new(names.len(), source.rules()).with_charts(shared).with_bankroll(source.bankroll());
        let seats = names.into_iter().enumerate().map(|(i, strategy)| SeatInfo {
            strategy,
            chart: match &charts {
                None => SeatChart::NotRecorded,
                Some(charts) => {
                    charts[i].clone().map_or(SeatChart::NoChart, |c| SeatChart::Chart(Box::new(c)))
                },
            },
            chart_file: files[i].take(),
        });
        let mut player = Player {
            source: source.clone(),
            view: empty_view.clone(),
            chunk: 0,
            played: 0,
            checkpoints: Vec::new(),
            log: VecDeque::new(),
            balances: BalanceHistory::new(num_seats),
            seats: seats.collect(),
            empty_view,
        };
        player.enter_chunk(source, 0, VecDeque::new());
        Ok(player)
    }

    pub fn seats(&self) -> &[SeatInfo] {
        &self.seats
    }

    /// Whether the hole card is dealt face down, so that a log of events must
    /// not name it before it is revealed.
    pub fn hole_card_face_down(&self) -> bool {
        self.source.rules().hole_card == HoleCardRule::UsPeek
    }

    /// The last events before this position, oldest first: up to 200, and after
    /// a jump to another chunk none from before that chunk. [FR-VIZ-013]
    pub fn log(&self) -> Vec<LiveEvent> {
        self.log.iter().cloned().collect()
    }

    /// Set when amounts are to be shown in dollars as well. [FR-BET-010]
    pub fn dollars_per_unit(&self) -> Option<f64> {
        self.source.dollars_per_unit()
    }

    /// False for an old event log, which does not say whether there was a
    /// bankroll. Its balances are what each seat won. [FR-VIZ-009]
    pub fn bankrolls_known(&self) -> bool {
        self.source.bankrolls_known()
    }

    /// A seat's balance over the rounds of this chunk, or of its latest session,
    /// for a drawing `width` columns wide. `None` if there is no such seat.
    /// [FR-VIZ-010]
    pub fn balance_chart(&self, seat: usize, latest_session: bool, width: u32) -> Option<BalanceChart> {
        (seat < self.seats.len()).then(|| self.balances.chart(seat, latest_session, width, self.view.session.as_ref()))
    }

    pub fn frame(&self) -> Frame {
        Frame {
            chunk: self.chunk,
            view: self.view.clone(),
            at_start: self.chunk == 0 && self.played == 0,
            at_end: self.source.at_end(),
        }
    }

    /// Apply up to `count` more events; fewer come back at the end. [FR-VIZ-002]
    pub fn step(&mut self, count: usize) -> Result<Vec<LiveEvent>, SimError> {
        let mut events = Vec::with_capacity(count);
        while events.len() < count {
            match self.advance()? {
                Some(e) => events.push(e),
                None => break,
            }
        }
        Ok(events)
    }

    /// Undo the last event. Does nothing at the start. [FR-VIZ-006]
    pub fn back(&mut self) -> Result<(), SimError> {
        if self.played > 1 || self.chunk == 0 {
            let target = self.played.saturating_sub(1);
            self.restore(|c| c.played <= target);
            while self.played < target {
                self.advance()?;
            }
            return Ok(());
        }
        // The chunk's first event: the one before it ended the previous chunk.
        let chunk = self.chunk - 1;
        self.enter_chunk(self.source.at_chunk(chunk)?, chunk, VecDeque::new());
        while !self.source.chunk_done(chunk) {
            self.advance()?;
        }
        Ok(())
    }

    /// Show a round from its first card, addressed as in the output tables
    /// (`chunk_id`, `round_in_chunk`). Returns the round's events so far.
    /// [FR-VIZ-006]
    pub fn goto(&mut self, chunk: u64, round: u64) -> Result<Vec<LiveEvent>, SimError> {
        let rounds = self.source.rounds_in_chunk(chunk);
        if rounds == 0 {
            return Err(SimError::Config(format!("there is no chunk {chunk} here")));
        }
        let out_of_range = |rounds: u64| {
            Err(SimError::Config(format!(
                "round {round} is out of range for chunk {chunk} (last round is {})",
                rounds - 1
            )))
        };
        if round >= rounds {
            return out_of_range(rounds);
        }
        // The chunk may still turn out to be shorter; then nothing moves.
        let position = Checkpoint {
            round: self.balances.rounds(),
            played: self.played,
            source: self.source.clone(),
            view: self.view.clone(),
            log: self.log.clone(),
        };
        let (from_chunk, from_checkpoints) = (self.chunk, self.checkpoints.clone());
        // Leaving the chunk empties the history; within it, `restore` cuts it back.
        let mut from_balances = None;
        if chunk == self.chunk {
            self.restore(|c| c.round <= round);
        } else {
            let empty = BalanceHistory::new(self.seats.len());
            from_balances = Some(std::mem::replace(&mut self.balances, empty));
            self.enter_chunk(self.source.at_chunk(chunk)?, chunk, VecDeque::new());
        }
        let mut events = Vec::new();
        while self.view.round_over || self.view.round != round {
            if self.source.chunk_done(chunk) {
                let played = self.view.round + 1;
                if let Some(balances) = from_balances {
                    self.balances = balances;
                }
                self.checkpoints = vec![position];
                self.restore(|_| true);
                (self.chunk, self.checkpoints) = (from_chunk, from_checkpoints);
                return out_of_range(played);
            }
            let Some(e) = self.advance()? else { break };
            if e.round == round {
                events.push(e);
            }
        }
        Ok(events)
    }

    fn advance(&mut self) -> Result<Option<LiveEvent>, SimError> {
        let Some(e) = self.source.next_event()? else {
            return Ok(None);
        };
        if e.chunk != self.chunk {
            // Each chunk is a fresh table, so its view starts empty.
            let after_event = self.source.clone();
            let log = std::mem::take(&mut self.log);
            self.enter_chunk(self.source.at_chunk(e.chunk)?, e.chunk, log);
            self.source = after_event;
        }
        self.view.apply(&e.event)?;
        self.played += 1;
        if matches!(e.event, GameEvent::RoundEnd) {
            self.balances.push(&self.view);
        }
        if self.log.len() == LOG_EVENTS {
            self.log.pop_front();
        }
        self.log.push_back(e.clone());
        if matches!(e.event, GameEvent::RoundEnd)
            && (e.round + 1) % CHECKPOINT_ROUNDS == 0
            && self.checkpoints.last().is_some_and(|c| c.played < self.played)
        {
            self.checkpoints.push(Checkpoint {
                round: e.round + 1,
                played: self.played,
                source: self.source.clone(),
                view: self.view.clone(),
                log: self.log.clone(),
            });
        }
        Ok(Some(e))
    }

    /// Move to the start of `chunk`, where `source` already is. `log` holds the
    /// events before it, if they were played.
    fn enter_chunk(&mut self, source: Source, chunk: u64, log: VecDeque<LiveEvent>) {
        self.chunk = chunk;
        self.checkpoints = vec![Checkpoint { round: 0, played: 0, source, view: self.empty_view.clone(), log }];
        self.balances.truncate(0);
        self.restore(|_| true);
    }

    /// Return to the latest checkpoint of this chunk that `usable` accepts.
    /// The chunk's start is always usable.
    fn restore(&mut self, usable: impl Fn(&Checkpoint) -> bool) {
        let c = self.checkpoints.iter().rev().find(|c| usable(c)).unwrap_or(&self.checkpoints[0]).clone();
        self.source = c.source;
        self.view = c.view;
        self.played = c.played;
        self.log = c.log;
        self.balances.truncate(c.round);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::betting::Betting;
    use crate::chunk::run_chunk;
    use crate::collector::RoundCollector;
    use crate::event_log::write_event_log;
    use crate::resolve::resolve_seats;
    use crate::seed::derive_point_seed;
    use bj_core::{Action, AllowedActions};

    /// 650 rounds in chunks of 250, 250 and 150.
    const RUN: &str = r#"
        [experiment]
        name = "replay_test"
        rounds = 650
        seed = 11
        chunk_rounds = 250

        [rules]
        decks = 2
        surrender = "late"

        [[seats]]
        strategy = "random"
        p_insurance = 0.5

        [[seats]]
        strategy = "book_card"
    "#;

    fn log_text(rounds: u64) -> String {
        let mut out = Vec::new();
        write_event_log(&ExperimentConfig::from_toml(RUN).unwrap(), rounds, &mut out).unwrap();
        String::from_utf8(out).unwrap()
    }

    fn manifest_text() -> String {
        let config = ExperimentConfig::from_toml(RUN).unwrap();
        let result = crate::run_experiment(&config, None).unwrap();
        let now = chrono::Utc::now();
        Manifest::build(&config, &result, now, now, 1, RUN.into()).to_json()
    }

    /// Everything drawn at a position, except `at_end`, where a log may stop
    /// before its run does.
    fn drawn(p: &Player) -> String {
        let f = p.frame();
        serde_json::to_string(&(f.chunk, f.view, f.at_start)).unwrap()
    }

    #[test]
    fn run_replay_matches_recorded_rows() {
        // [FR-IO-005] [FR-VIZ-007] Every round of every chunk, at a sweep
        // point's seed, with oracles, which need their privileges wired.
        let oracles = r#"
            [[seats]]
            strategy = "oracle_hole"
            [[seats]]
            strategy = "oracle_shoe"
        "#;
        let mut config = ExperimentConfig::from_toml(&format!("{RUN}{oracles}")).unwrap();
        config.config_id = 3;
        let seed = derive_point_seed(config.seed, config.config_id);
        let strategies = resolve_seats(&config).unwrap();
        let betting = Betting::from_config(&config).unwrap();
        let mut replay = RunReplay::new(config.clone()).unwrap();
        for (chunk, rounds) in [(0, 250), (1, 250), (2, 150)] {
            assert_eq!(config.rounds_in_chunk(chunk), rounds);
            let mut collector = RoundCollector::new(chunk as u32, crate::ReferenceCharts::for_rules(&config.rules), 104);
            run_chunk(
                &config.rules, &strategies, &betting, seed, chunk, rounds, Some(&mut collector), 1, None, None,
            );

            let mut replayed = Vec::new();
            for round in 0..rounds {
                loop {
                    let e = replay.next_event().unwrap().unwrap();
                    assert_eq!((e.chunk, e.round), (chunk, round));
                    if matches!(e.event, GameEvent::RoundEnd) {
                        break;
                    }
                }
                for (seat, s) in replay.last_result().unwrap().seats.iter().enumerate() {
                    replayed.extend(s.hands.iter().map(|h| (round as u32, seat as u8, h.net as f32)));
                }
            }
            let recorded: Vec<_> =
                collector.hand_rows.iter().map(|r| (r.round_in_chunk, r.seat, r.net)).collect();
            assert_eq!(replayed, recorded);
        }
        assert!(replay.next_event().unwrap().is_none());
        assert!(replay.at_chunk(3).is_err());
    }

    #[test]
    fn log_and_manifest_play_the_same_frames() {
        // [FR-VIZ-007] 300 rounds cross from chunk 0 into chunk 1.
        let mut log = Player::open("events.jsonl", &log_text(300)).unwrap();
        let mut run = Player::open("manifest.json", &manifest_text()).unwrap();
        assert_eq!(log.seats(), run.seats());
        while !log.frame().at_end {
            assert_eq!(log.step(1).unwrap().len(), 1);
            assert!(!run.frame().at_end);
            run.step(1).unwrap();
            assert_eq!(drawn(&log), drawn(&run));
        }
        assert_eq!((log.chunk, log.view.round), (1, 49));
        assert!(log.step(5).unwrap().is_empty());
    }

    #[test]
    fn back_undoes_each_step() {
        // [FR-VIZ-006]
        for (name, text) in [("events.jsonl", log_text(300)), ("manifest.json", manifest_text())] {
            let mut p = Player::open(name, &text).unwrap();
            let mut check = |from: Option<(u64, u64)>, to: (u64, u64)| {
                if let Some((chunk, round)) = from {
                    p.goto(chunk, round).unwrap();
                }
                let mut frames = vec![drawn(&p)];
                while (p.chunk, p.view.round) != to {
                    p.step(1).unwrap();
                    frames.push(drawn(&p));
                }
                let first = frames.remove(0);
                while frames.pop().is_some() {
                    p.back().unwrap();
                    assert_eq!(&drawn(&p), frames.last().unwrap_or(&first));
                }
                p.frame().at_start
            };
            // From the start, where going back stops.
            assert!(check(None, (0, 3)));
            // Over a checkpoint and a chunk boundary.
            assert!(!check(Some((0, 195)), (1, 2)));

            let mut fresh = Player::open(name, &text).unwrap();
            let start = drawn(&fresh);
            fresh.back().unwrap();
            assert_eq!(drawn(&fresh), start);
        }
    }

    #[test]
    fn goto_shows_the_round_stepping_reaches() {
        // [FR-VIZ-006] Forwards, backwards, and across chunks.
        for (name, text) in [("events.jsonl", log_text(650)), ("manifest.json", manifest_text())] {
            let mut jumper = Player::open(name, &text).unwrap();
            for (chunk, round) in [(0, 130), (0, 7), (2, 149), (1, 100), (1, 99), (0, 0)] {
                let events = jumper.goto(chunk, round).unwrap();
                assert!(events.iter().all(|e| (e.chunk, e.round) == (chunk, round)));
                assert!(matches!(events.last().unwrap().event, GameEvent::Deal { .. }));

                let mut stepper = Player::open(name, &text).unwrap();
                while (stepper.chunk, stepper.view.round) != (chunk, round) || stepper.view.round_over {
                    stepper.step(1).unwrap();
                }
                assert_eq!(drawn(&jumper), drawn(&stepper));
            }
        }
    }

    #[test]
    fn goto_rejects_rounds_that_do_not_exist() {
        // [FR-VIZ-006] The position is kept.
        let mut log = Player::open("events.jsonl", &log_text(300)).unwrap();
        let mut run = Player::open("manifest.json", &manifest_text()).unwrap();
        let mut live = Player::open("experiment.toml", RUN).unwrap();
        for (p, bad) in [
            (&mut log, [(1, 50), (2, 0)]),
            (&mut run, [(2, 150), (3, 0)]),
            (&mut live, [(0, 250), (1, 0)]),
        ] {
            p.goto(0, 5).unwrap();
            let before = drawn(p);
            for (chunk, round) in bad {
                assert!(p.goto(chunk, round).is_err());
                assert_eq!(drawn(p), before);
            }
        }
    }

    #[test]
    fn live_table_plays_past_its_chunk() {
        // [FR-VIZ-001] Stepping back works there too, though `goto` has no address for it.
        let mut p = Player::open("experiment.toml", RUN).unwrap();
        while p.view.round < 260 {
            p.step(1).unwrap();
        }
        assert_eq!(p.chunk, 0);
        let before = drawn(&p);
        p.step(1).unwrap();
        p.back().unwrap();
        assert_eq!(drawn(&p), before);
    }

    /// `drawn`, and the log beside it.
    fn drawn_with_log(p: &Player) -> String {
        format!("{} {:?}", drawn(p), p.log())
    }

    #[test]
    fn log_survives_moving_back_and_jumping() {
        // [FR-VIZ-013] It is a function of the position: the last 200 events.
        for (name, text) in [("events.jsonl", log_text(300)), ("manifest.json", manifest_text())] {
            let mut stepper = Player::open(name, &text).unwrap();
            let mut all = Vec::new();
            let mut at = Vec::new(); // what is shown after each number of events
            while (stepper.chunk, stepper.view.round) != (1, 5) {
                at.push(drawn_with_log(&stepper));
                all.extend(stepper.step(1).unwrap().iter().map(|e| format!("{e:?}")));
                let log: Vec<_> = stepper.log().iter().map(|e| format!("{e:?}")).collect();
                assert_eq!(log, all[all.len().saturating_sub(200)..]);
            }

            // Back over the chunk boundary, where the log starts afresh in chunk 0.
            for expected in at.iter().rev().take(300) {
                stepper.back().unwrap();
                assert_eq!(&drawn_with_log(&stepper), expected);
            }

            // Back just after a jump: before, at and after a checkpoint.
            for round in [0, 1, 99, 100, 101, 230] {
                let mut p = Player::open(name, &text).unwrap();
                p.goto(0, round).unwrap();
                let n = at.iter().position(|a| *a == drawn_with_log(&p)).expect("a position stepping reaches");
                for expected in at[..n].iter().rev().take(5) {
                    p.back().unwrap();
                    assert_eq!(&drawn_with_log(&p), expected);
                }
            }

            // Into another chunk, whose own events are all there is.
            let mut p = Player::open(name, &text).unwrap();
            let events = p.goto(1, 0).unwrap().len();
            assert_eq!(p.log().len(), events);
            p.back().unwrap();
            assert_eq!(p.log().len(), events - 1);
        }
    }

    #[test]
    fn a_log_shows_the_same_charts_as_its_run() {
        // [FR-VIZ-008]
        let mut log = Player::open("events.jsonl", &log_text(100)).unwrap();
        let mut run = Player::open("manifest.json", &manifest_text()).unwrap();
        let charts = |p: &Player| p.seats().iter().map(|s| s.chart.clone()).collect::<Vec<_>>();
        assert_eq!(charts(&log), charts(&run));
        assert_eq!(charts(&log), [SeatChart::NoChart, SeatChart::Chart(Box::new(bj_strategy::book_card()))]);
        // Far enough that a play from a chart is on the table.
        run.goto(0, 80).unwrap();
        let mut steps = 0;
        while !drawn(&run).contains("\"cell\":{\"table\":") {
            run.step(1).unwrap();
            steps += 1;
        }
        let frame = |p: &mut Player| {
            p.goto(0, 80).unwrap();
            p.step(steps).unwrap();
            drawn(p)
        };
        let shown = frame(&mut log);
        assert_eq!(shown, frame(&mut run));
        assert!(shown.contains("\"cell\":{\"table\":"), "{shown}");

        // A log from before charts and legal plays were recorded still plays.
        let old: String = log_text(100)
            .lines()
            .map(|line| {
                let mut v: serde_json::Value = serde_json::from_str(line).unwrap();
                v.as_object_mut().unwrap().remove("charts");
                if let Some(d) = v.pointer_mut("/event/PlayerDecision") {
                    d.as_object_mut().unwrap().remove("allowed").unwrap();
                }
                format!("{v}\n")
            })
            .collect();
        let mut old = Player::open("events.jsonl", &old).unwrap();
        assert_eq!(charts(&old), [SeatChart::NotRecorded, SeatChart::NotRecorded]);
        assert!(frame(&mut old).contains("\"chart_plays\":[null"));
    }

    /// A new folder with a chart that always stands.
    fn chart_folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("bjsim-{name}-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("strategies/deep")).unwrap();
        let rows: String = (4..=21).map(|t| format!("{t} = [{}]\n", ["'S'"; 10].join(","))).collect();
        std::fs::write(dir.join("strategies/stand.toml"), format!("[meta]\nid = 'stand'\n[hard]\n{rows}")).unwrap();
        dir
    }

    #[test]
    fn relative_chart_paths_are_found_in_the_given_folders() {
        // [FR-VIZ-012] In an experiment and in a manifest, wrapped or not, the
        // chart is the one a run in that folder plays.
        let dir = chart_folder("charts");
        let seats = |path: &str| {
            format!(
                "[[seats]]\nstrategy = '{path}'\n[[seats]]\nstrategy = 'noisy'\nbase = 'explore'\n\
                 error_rate = 0.1\nbase_params = {{ base = '{path}', scope = 'all' }}\n"
            )
        };
        let head = "[experiment]\nname = 'charts'\nrounds = 40\nseed = 2\n";
        let relative = format!("{head}{}", seats("strategies/stand.toml"));
        let absolute = format!("{head}{}", seats(&dir.join("strategies/stand.toml").display().to_string()));

        let config = ExperimentConfig::from_toml(&absolute).unwrap();
        let result = crate::run_experiment(&config, None).unwrap();
        let now = chrono::Utc::now();
        let manifest = Manifest::build(&config, &result, now, now, 1, relative.clone()).to_json();

        // Folders are tried in order, so one that lacks the file is passed over.
        let folders: Vec<_> = dir.join("strategies/deep").ancestors().map(PathBuf::from).collect();
        for (name, text) in [("a.toml", &relative), ("manifest.json", &manifest)] {
            let mut p = Player::open_with_charts_in(name, text, &folders).unwrap();
            let file = p.seats()[0].chart_file.clone().unwrap();
            assert_eq!(PathBuf::from(&file), dir.join("strategies").join("stand.toml"));
            assert_eq!(p.seats()[1].chart_file, Some(file));
            assert_eq!(p.seats()[0].strategy, "strategies/stand.toml");
            assert_eq!(p.seats()[1].strategy, "noisy");
            assert!(matches!(&p.seats()[1].chart, SeatChart::Chart(c) if c.id == "stand"));

            let mut run = Player::open("a.toml", &absolute).unwrap();
            for _ in 0..500 {
                p.step(1).unwrap();
                run.step(1).unwrap();
                if p.frame().at_end {
                    break;
                }
                assert_eq!(drawn(&p), drawn(&run));
            }

            let missing = [dir.join("strategies")];
            let err = Player::open_with_charts_in(name, text, &missing).err().unwrap();
            assert!(matches!(&err, SimError::ChartNotFound { chart, .. } if chart == "strategies/stand.toml"));
            assert!(err.to_string().contains(&missing[0].display().to_string()), "{err}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Two chunks of up to 200 rounds, in sessions of up to 50. The seats bet
    /// 2, 4 and rising after losses, and are ruined at different times; when all
    /// are, the session ends early.
    const BANKROLL_RUN: &str = r#"
        [experiment]
        name = "bankrolls"
        rounds = 400
        seed = 5
        chunk_rounds = 200

        [rules]
        decks = 2
        surrender = "late"

        [betting]
        max_bet = 8
        dollars_per_unit = 25

        [bankroll]
        units = 15
        session_rounds = 50

        [[seats]]
        strategy = "random"
        p_insurance = 0.5
        bettor = { type = "flat", units = 2 }

        [[seats]]
        strategy = "book_card"
        bettor = { type = "flat", units = 4 }

        [[seats]]
        strategy = "book_card"
        bettor = "martingale"
    "#;

    fn bankroll_files() -> [(&'static str, String); 2] {
        let config = ExperimentConfig::from_toml(BANKROLL_RUN).unwrap();
        let result = crate::run_experiment(&config, None).unwrap();
        let now = chrono::Utc::now();
        let mut log = Vec::new();
        write_event_log(&config, 400, &mut log).unwrap();
        [
            ("events.jsonl", String::from_utf8(log).unwrap()),
            ("manifest.json", Manifest::build(&config, &result, now, now, 1, BANKROLL_RUN.into()).to_json()),
        ]
    }

    #[test]
    fn bankrolls_shown_are_the_ones_the_run_kept() {
        // [FR-VIZ-009] [FR-BET-006] [FR-BET-007] In a run and in its event log.
        let mut run = RunReplay::new(ExperimentConfig::from_toml(BANKROLL_RUN).unwrap()).unwrap();
        let mut players = bankroll_files().map(|(name, text)| Player::open(name, &text).unwrap());
        let (mut sat_out, mut short, mut starts, mut insured) = (0, 0, 0, 0);
        while let Some(e) = run.next_event().unwrap() {
            for p in &mut players {
                assert_eq!((p.dollars_per_unit(), p.bankrolls_known()), (Some(25.0), true));
                let played = &p.step(1).unwrap()[0].event;
                assert_eq!(serde_json::to_string(played).unwrap(), serde_json::to_string(&e.event).unwrap());
                for seat in &p.view.seats {
                    // Nothing on the table is more than the seat has.
                    let bets: f64 = seat.hands.iter().map(|h| h.bet).sum();
                    let staked = bets + seat.insurance_bet.unwrap_or(0.0);
                    assert!(seat.total_net.is_some() || staked <= seat.balance, "{staked} of {}", seat.balance);
                }
                if let GameEvent::RoundEnd = e.event {
                    let shown: Vec<_> = p.view.seats.iter().map(|s| s.balance).collect();
                    assert_eq!(shown, run.table.bankrolls());
                    for (seat, result) in p.view.seats.iter().zip(&run.last_result().unwrap().seats) {
                        assert_eq!((seat.bet, seat.ruined), (result.bet, seat.balance < 1.0));
                        assert_eq!(seat.hands.is_empty(), result.bet == 0.0);
                        sat_out += seat.hands.is_empty() as u32;
                        insured += seat.insurance_bet.is_some() as u32;
                    }
                }
            }
            match e.event {
                GameEvent::SessionStart { .. } => starts += 1,
                GameEvent::PlayerDecision { seat, hand_idx, allowed, action } if action != Action::Double => {
                    let seat = &players[0].view.seats[seat as usize];
                    let hand = &seat.hands[hand_idx as usize];
                    let bets: f64 = seat.hands.iter().map(|h| h.bet).sum();
                    let left = seat.balance - bets - seat.insurance_bet.unwrap_or(0.0);
                    if left < hand.bet && hand.actions.len() == 1 && hand.cards.len() == 2 {
                        assert!(!allowed.contains(AllowedActions::DOUBLE), "{left} left of {}", seat.balance);
                        short += 1;
                    }
                }
                _ => {}
            }
        }
        assert_eq!(starts, 8);
        assert!(sat_out > 0 && short > 0 && insured > 0, "{sat_out} {short} {insured}");
    }

    #[test]
    fn balance_charts_are_the_same_however_a_round_is_reached() {
        // [FR-VIZ-010] [FR-VIZ-006]
        let charts = |p: &Player| -> Vec<_> {
            (0..3).flat_map(|s| [p.balance_chart(s, false, 600), p.balance_chart(s, true, 600)]).collect()
        };
        for (name, text) in bankroll_files() {
            let mut stepper = Player::open(name, &text).unwrap();
            let mut at = Vec::new();
            while !stepper.frame().at_end {
                stepper.step(1).unwrap();
                at.push(((stepper.chunk, stepper.view.round), charts(&stepper)));
            }
            let last = stepper.balance_chart(0, false, 600).unwrap();
            assert_eq!((last.bankroll, last.stretches.len()), (Some(15.0), 4));
            assert!(at.iter().any(|(_, c)| c[0].as_ref().unwrap().stretches.iter().any(|s| s.ruined)));
            assert_eq!(stepper.balance_chart(3, false, 600), None);

            for i in (0..at.len()).rev() {
                assert_eq!(charts(&stepper), at[i].1, "back to event {i}");
                stepper.back().unwrap();
            }

            let mut jumper = Player::open(name, &text).unwrap();
            for to in [(0, 105), (0, 7), (1, 60), (1, 10), (0, 0)] {
                jumper.goto(to.0, to.1).unwrap();
                let expected = at.iter().find(|(address, _)| *address == to).unwrap();
                assert_eq!(charts(&jumper), expected.1, "{to:?}");
                // A round past the chunk's end leaves everything where it was.
                for chunk in [0, 1] {
                    assert!(jumper.goto(chunk, 199).is_err());
                    assert_eq!(charts(&jumper), expected.1, "{to:?}");
                }
            }
        }
    }

    #[test]
    fn a_session_shows_from_the_first_screen_of_a_chunk() {
        // [FR-VIZ-009] [FR-VIZ-010] Before any card, live and replayed.
        let live = ("live.toml", BANKROLL_RUN.to_string());
        for (name, text) in bankroll_files().into_iter().chain([live]) {
            let mut p = Player::open(name, &text).unwrap();
            for chunk in [0, 1] {
                if chunk == 1 && name == "live.toml" {
                    break;
                }
                while p.chunk < chunk {
                    p.step(1).unwrap();
                }
                let mut before = 0;
                while p.view.dealer.is_empty() && p.view.seats.iter().all(|s| s.hands.is_empty()) {
                    let session = p.view.session.as_ref().unwrap();
                    assert_eq!((session.number, session.round, session.bankroll, session.min_bet), (0, 0, 15.0, 1.0));
                    assert!(p.view.seats.iter().all(|s| s.balance == 15.0 && !s.ruined));
                    let chart = p.balance_chart(0, true, 600).unwrap();
                    assert_eq!((chart.bankroll, chart.from, chart.to), (Some(15.0), 0, 0));
                    assert_eq!(chart.stretches[0].points, [(0, 15.0)]);
                    p.step(1).unwrap();
                    before += 1;
                }
                assert!(before > 1, "{name}");
                assert_eq!(p.view.session.as_ref().unwrap().number, 0);
            }
        }
    }

    #[test]
    fn the_chart_numbers_sessions_as_the_table_does() {
        // [FR-VIZ-010] Also in a session's first round, when none of its rounds
        // is over yet.
        for (name, text) in bankroll_files() {
            let mut p = Player::open(name, &text).unwrap();
            let mut first_rounds = 0;
            while !p.frame().at_end {
                p.step(1).unwrap();
                let session = p.view.session.clone().unwrap();
                let all = p.balance_chart(0, false, 600).unwrap();
                let numbers: Vec<_> = all.stretches.iter().map(|s| s.session).collect();
                assert_eq!(numbers, (0..=session.number).map(Some).collect::<Vec<_>>());
                let latest = p.balance_chart(0, true, 600).unwrap();
                assert_eq!(latest.stretches, all.stretches[session.number as usize..]);
                if session.round == 0 && !p.view.round_over && session.number > 0 {
                    assert_eq!(latest.stretches[0].points, [(all.to, 15.0)]);
                    first_rounds += 1;
                }
            }
            assert!(first_rounds > 0);
        }
    }

    #[test]
    fn without_a_bankroll_the_balance_is_what_was_won() {
        // [FR-VIZ-009] [FR-VIZ-010] It starts from zero in every chunk.
        let mut p = Player::open("events.jsonl", &log_text(300)).unwrap();
        let mut won = [0.0; 2];
        while !p.frame().at_end {
            let e = p.step(1).unwrap().remove(0);
            if e.round == 0 && matches!(e.event, GameEvent::RoundEnd) {
                won = [0.0; 2];
            }
            if let GameEvent::RoundEnd = e.event {
                for (won, seat) in won.iter_mut().zip(&p.view.seats) {
                    *won += seat.total_net.unwrap();
                    assert_eq!((seat.balance, seat.ruined), (*won, false));
                }
            }
        }
        assert!(p.view.session.is_none());
        let chart = p.balance_chart(1, true, 600).unwrap();
        assert_eq!((chart.bankroll, chart.from, chart.to, chart.stretches.len()), (None, 0, 50, 1));
        assert_eq!(chart.stretches[0].points.last(), Some(&(50, won[1])));
    }

    #[test]
    fn open_reports_files_it_cannot_play() {
        // [FR-VIZ-001] [FR-VIZ-007]
        let err = |name: &str, text: &str| Player::open(name, text).err().unwrap().to_string();
        assert!(err("notes.txt", "").contains("manifest.json"));
        assert!(err("sweep.json", r#"{"name": "s", "points": []}"#).contains("point-NNN"));
        let mut old: serde_json::Value = serde_json::from_str(&manifest_text()).unwrap();
        old.as_object_mut().unwrap().remove("config_toml");
        assert!(err("manifest.json", &old.to_string()).contains("stores no config"));
        // One from before chunk seeds changed would deal other cards. [FR-IO-005]
        let mut old: serde_json::Value = serde_json::from_str(&manifest_text()).unwrap();
        old.as_object_mut().unwrap().remove("chunk_seeding").unwrap();
        assert!(err("manifest.json", &old.to_string()).contains("cannot be dealt again"));
        assert!(RunReplay::from_manifest(&old.to_string()).is_err());
        // Two of these would look ahead into each other without end.
        let oracle = "\n[[seats]]\nstrategy = \"oracle_shoe\"\n";
        assert!(err("two.toml", &format!("{RUN}{oracle}{oracle}")).contains("at most one oracle_shoe"));
    }
}
