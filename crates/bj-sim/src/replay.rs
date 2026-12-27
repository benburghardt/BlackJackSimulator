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

use crate::config::ExperimentConfig;
use crate::error::SimError;
use crate::event_log::RecordedLog;
use crate::live::{parse_single_table, LiveEvent, LiveTable, TableView};
use crate::manifest::Manifest;
use crate::resolve::{chart_file, locate_charts};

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
        Self::new(manifest_config(text)?)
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

fn manifest_config(text: &str) -> Result<ExperimentConfig, SimError> {
    let manifest = Manifest::from_json(text).map_err(|e| {
        SimError::Config(format!(
            "not a run's manifest.json ({e}); for a sweep, use the one in a point-NNN directory"
        ))
    })?;
    manifest.config()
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
    /// Where the chart was read from, if it came from a file. [FR-VIZ-012]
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
                let mut config = manifest_config(text)?;
                names = strategy_names(&config);
                locate_charts(&mut config.seats, folders)?;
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
        let mut files = match &source {
            Source::Run(run) => run.config.seats.iter().map(chart_file).collect::<Result<Vec<_>, _>>()?,
            Source::Log { .. } => vec![None; names.len()],
        };
        let shared = match &charts {
            Some(charts) => charts.iter().map(|c| c.clone().map(Arc::new)).collect(),
            None => vec![None; names.len()],
        };
        let empty_view = TableView::new(names.len(), source.rules()).with_charts(shared);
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
            round: 0,
            played: self.played,
            source: self.source.clone(),
            view: self.view.clone(),
            log: self.log.clone(),
        };
        let (from_chunk, from_checkpoints) = (self.chunk, self.checkpoints.clone());
        if chunk == self.chunk {
            self.restore(|c| c.round <= round);
        } else {
            self.enter_chunk(self.source.at_chunk(chunk)?, chunk, VecDeque::new());
        }
        let mut events = Vec::new();
        while self.view.round_over || self.view.round != round {
            if self.source.chunk_done(chunk) {
                let played = self.view.round + 1;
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
        let frame = |p: &mut Player| {
            p.goto(0, 80).unwrap();
            p.step(40).unwrap();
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

    #[test]
    fn open_reports_files_it_cannot_play() {
        // [FR-VIZ-001] [FR-VIZ-007]
        let err = |name: &str, text: &str| Player::open(name, text).err().unwrap().to_string();
        assert!(err("notes.txt", "").contains("manifest.json"));
        assert!(err("sweep.json", r#"{"name": "s", "points": []}"#).contains("point-NNN"));
        let mut old: serde_json::Value = serde_json::from_str(&manifest_text()).unwrap();
        old.as_object_mut().unwrap().remove("config_toml");
        assert!(err("manifest.json", &old.to_string()).contains("stores no config"));
        // Two of these would look ahead into each other without end.
        let oracle = "\n[[seats]]\nstrategy = \"oracle_shoe\"\n";
        assert!(err("two.toml", &format!("{RUN}{oracle}{oracle}")).contains("at most one oracle_shoe"));
    }
}
