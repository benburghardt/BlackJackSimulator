//! Regenerating a run's rounds, and a player that moves through them in both
//! directions. Shared by `bjsim replay`, the event-log writer and the Phase 2
//! visualizer, so all three show the same rounds.

use std::sync::Arc;

use serde::Serialize;

use bj_core::{GameEvent, RoundResult, Rules};

use crate::config::ExperimentConfig;
use crate::error::SimError;
use crate::event_log::RecordedLog;
use crate::live::{parse_single_table, LiveEvent, LiveTable, TableView};
use crate::manifest::Manifest;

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
        let manifest = Manifest::from_json(text).map_err(|e| {
            SimError::Config(format!(
                "not a run's manifest.json ({e}); for a sweep, use the one in a point-NNN directory"
            ))
        })?;
        Self::new(manifest.config()?)
    }

    /// Chunk 0 of an experiment file, dealt without end. [FR-VIZ-001]
    pub fn live(text: &str) -> Result<Self, SimError> {
        Self::build(Arc::new(parse_single_table(text)?), true, 0)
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
    fn run_chunk_done(&self) -> bool {
        self.table.has_played(self.config.rounds_in_chunk(self.table.chunk()))
    }

    fn chunk_done(&self) -> bool {
        !self.endless && self.run_chunk_done()
    }

    fn at_end(&self) -> bool {
        self.chunk_done() && self.table.chunk() + 1 >= self.config.num_chunks()
    }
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
            Source::Run(run) => run.run_chunk_done(),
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

    fn seats(&self) -> Vec<String> {
        match self {
            Source::Run(run) => run.config.seats.iter().map(|s| s.strategy.clone()).collect(),
            Source::Log { log, .. } => log.seats.clone(),
        }
    }
}

/// Rounds between checkpoints: the most that stepping back has to replay.
const CHECKPOINT_ROUNDS: u64 = 100;

/// The state between two rounds of the current chunk.
#[derive(Clone)]
struct Checkpoint {
    /// The round dealt next.
    round: u64,
    /// Events of the chunk applied so far.
    played: u64,
    source: Source,
    view: TableView,
}

impl Checkpoint {
    /// The start of the chunk `source` is at the start of.
    fn chunk_start(source: Source) -> Self {
        let view = TableView::new(source.seats().len(), source.rules());
        Checkpoint { round: 0, played: 0, source, view }
    }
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
}

impl Player {
    /// Open a file by what its extension says it is: an experiment (`.toml`),
    /// a run's manifest (`.json`) or an event log (`.jsonl`).
    pub fn open(file_name: &str, text: &str) -> Result<Self, SimError> {
        let extension = file_name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
        let source = match extension.as_deref() {
            Some("toml") => Source::Run(Box::new(RunReplay::live(text)?)),
            Some("json") => Source::Run(Box::new(RunReplay::from_manifest(text)?)),
            Some("jsonl") => Source::Log { log: Arc::new(RecordedLog::parse(text)?), next: 0 },
            _ => {
                return Err(SimError::Config(
                    "expected an experiment (.toml), a run's manifest.json or an event log (.jsonl)".into(),
                ))
            }
        };
        let start = Checkpoint::chunk_start(source);
        Ok(Player {
            source: start.source.clone(),
            view: start.view.clone(),
            chunk: 0,
            played: 0,
            checkpoints: vec![start],
        })
    }

    /// Each seat's strategy name.
    pub fn seats(&self) -> Vec<String> {
        self.source.seats()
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
        self.enter_chunk(self.source.at_chunk(chunk)?, chunk);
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
        };
        let (from_chunk, from_checkpoints) = (self.chunk, self.checkpoints.clone());
        if chunk == self.chunk {
            self.restore(|c| c.round <= round);
        } else {
            self.enter_chunk(self.source.at_chunk(chunk)?, chunk);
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
            self.enter_chunk(self.source.at_chunk(e.chunk)?, e.chunk);
            self.source = after_event;
        }
        self.view.apply(&e.event)?;
        self.played += 1;
        if matches!(e.event, GameEvent::RoundEnd)
            && (e.round + 1) % CHECKPOINT_ROUNDS == 0
            && self.checkpoints.last().is_some_and(|c| c.played < self.played)
        {
            self.checkpoints.push(Checkpoint {
                round: e.round + 1,
                played: self.played,
                source: self.source.clone(),
                view: self.view.clone(),
            });
        }
        Ok(Some(e))
    }

    /// Move to the start of `chunk`, where `source` already is.
    fn enter_chunk(&mut self, source: Source, chunk: u64) {
        self.chunk = chunk;
        self.checkpoints = vec![Checkpoint::chunk_start(source)];
        self.restore(|_| true);
    }

    /// Return to the latest checkpoint of this chunk that `usable` accepts.
    /// The chunk's start is always usable.
    fn restore(&mut self, usable: impl Fn(&Checkpoint) -> bool) {
        let c = self.checkpoints.iter().rev().find(|c| usable(c)).unwrap_or(&self.checkpoints[0]).clone();
        self.source = c.source;
        self.view = c.view;
        self.played = c.played;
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
