//! The `events.jsonl` format: a header line describing the table, then one
//! `LiveEvent` per line. See ADR-0007.

use std::io::Write;

use serde::{Deserialize, Serialize};

use bj_core::rules::MAX_SEATS;
use bj_core::{GameEvent, Rules};
use bj_strategy::CompiledChart;

use crate::config::ExperimentConfig;
use crate::error::SimError;
use crate::live::{LiveEvent, TableView};
use crate::replay::RunReplay;

/// Raised when a change to the header or to `GameEvent` breaks old logs, or
/// makes logs that older readers cannot play.
const FORMAT_VERSION: u32 = 3;

/// Version 2 added `BetPlaced`, and version 3 `SessionStart`, which only a
/// bankroll brings. Without betting options every bet is one unit, which has no
/// event, so the log is still version 1. [FR-BET-001] [FR-VIZ-009]
fn version_for(config: &ExperimentConfig) -> u32 {
    if config.betting.bankroll.is_some() {
        return FORMAT_VERSION;
    }
    let one_unit = config.betting.limits.min == 1
        && config.seats.iter().all(|s| {
            let chooses = s.params.get("choose_bets").and_then(|v| v.as_bool());
            !s.params.contains_key("bettor") && chooses != Some(true)
        });
    if one_unit { 1 } else { 2 }
}

/// How the log's amounts are to be shown. [FR-VIZ-009]
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct LoggedMoney {
    pub dollars_per_unit: Option<f64>,
}

#[derive(Serialize, Deserialize)]
struct Header {
    /// The format version; its name also marks the file as an event log.
    bjsim_events: u32,
    name: String,
    config_id: u32,
    /// Each seat's strategy name.
    seats: Vec<String>,
    rules: Rules,
    /// The chart each seat plays from, or null. Missing in older logs.
    /// [FR-VIZ-008]
    #[serde(default)]
    charts: Option<Vec<Option<CompiledChart>>>,
    /// Missing in older logs.
    #[serde(default)]
    money: Option<LoggedMoney>,
}

/// Write the first `rounds` rounds of a run of `config`, or all of them if it
/// has fewer. They are regenerated rather than observed during the run, so
/// the simulation loop pays nothing for logging. [FR-IO-016]
pub fn write_event_log(
    config: &ExperimentConfig,
    rounds: u64,
    out: &mut impl Write,
) -> Result<(), SimError> {
    let mut replay = RunReplay::new(config.clone())?;
    let header = Header {
        bjsim_events: version_for(config),
        name: config.name.clone(),
        config_id: config.config_id,
        seats: config.seats.iter().map(|s| s.strategy.clone()).collect(),
        rules: config.rules.clone(),
        charts: Some(replay.charts()),
        money: Some(LoggedMoney { dollars_per_unit: config.betting.dollars_per_unit }),
    };
    write_line(out, &header)?;

    let mut written = 0;
    while written < rounds {
        let Some(event) = replay.next_event()? else { break };
        write_line(out, &event)?;
        written += matches!(event.event, GameEvent::RoundEnd) as u64;
    }
    Ok(())
}

fn write_line(out: &mut impl Write, value: &impl Serialize) -> Result<(), SimError> {
    serde_json::to_writer(&mut *out, value).map_err(std::io::Error::from)?;
    out.write_all(b"\n")?;
    Ok(())
}

/// A whole event log, checked so that playing it cannot fail. [FR-VIZ-007]
#[derive(Debug)]
pub struct RecordedLog {
    pub seats: Vec<String>,
    pub rules: Rules,
    /// The chart each seat plays from; `None` in a log that does not say.
    pub charts: Option<Vec<Option<CompiledChart>>>,
    pub dollars_per_unit: Option<f64>,
    /// Whether the log would say if the seats had a bankroll. Version 2 logs
    /// from before `SessionStart` do not. [FR-VIZ-009]
    pub bankrolls_known: bool,
    /// What the first session starts with, and the minimum bet; `None` with
    /// unlimited funds.
    pub bankroll: Option<(f64, f64)>,
    /// In order: chunks from 0, and rounds from 0 within each chunk.
    pub events: Vec<LiveEvent>,
}

impl RecordedLog {
    pub fn parse(text: &str) -> Result<Self, SimError> {
        let bad = |line: usize, why: String| SimError::Config(format!("event log line {line}: {why}"));

        let mut lines = text.lines().enumerate().map(|(i, l)| (i + 1, l));
        let (_, first) = lines.next().ok_or_else(|| SimError::Config("the event log is empty".into()))?;
        let raw: serde_json::Value =
            serde_json::from_str(first).map_err(|e| bad(1, format!("not an event log header: {e}")))?;
        match raw.get("bjsim_events").and_then(|v| v.as_u64()) {
            Some(v) if (1..=FORMAT_VERSION as u64).contains(&v) => {}
            Some(v) => {
                return Err(bad(1, format!("format version {v} is not supported (expected 1 to {FORMAT_VERSION})")))
            }
            None => return Err(bad(1, "not an event log header".into())),
        }
        let header: Header = serde_json::from_value(raw).map_err(|e| bad(1, e.to_string()))?;
        header.rules.validate()?;
        if !(1..=MAX_SEATS).contains(&header.seats.len()) {
            return Err(bad(1, format!("there must be 1 to {MAX_SEATS} seats, got {}", header.seats.len())));
        }
        if header.charts.as_ref().is_some_and(|c| c.len() != header.seats.len()) {
            return Err(bad(1, "there must be one entry in charts for each seat".into()));
        }

        if let Some(d) = header.money.and_then(|m| m.dollars_per_unit).filter(|d| !(d.is_finite() && *d > 0.0)) {
            return Err(bad(1, format!("dollars_per_unit must be above 0, got {d}")));
        }

        let new_view = || TableView::new(header.seats.len(), &header.rules);
        let mut view = new_view();
        let mut bankroll = None;
        let mut in_session = false;
        let mut events: Vec<LiveEvent> = Vec::new();
        for (n, line) in lines {
            let e: LiveEvent = serde_json::from_str(line).map_err(|err| bad(n, err.to_string()))?;
            let here = (e.chunk, e.round);
            let in_order = match events.last() {
                None => here == (0, 0),
                Some(p) if matches!(p.event, GameEvent::RoundEnd) => {
                    here == (p.chunk, p.round + 1) || here == (p.chunk + 1, 0)
                }
                Some(p) => here == (p.chunk, p.round),
            };
            if !in_order {
                return Err(bad(n, format!("chunk {} round {} is out of order", e.chunk, e.round)));
            }
            if events.last().is_some_and(|p| p.chunk != e.chunk) {
                view = new_view();
                in_session = false;
            }
            match e.event {
                GameEvent::SessionStart { bankroll: units, min_bet } => {
                    bankroll = bankroll.or(Some((units, min_bet)));
                    in_session = true;
                }
                GameEvent::Deal { .. } if !in_session && header.bjsim_events >= 3 => {
                    return Err(bad(n, "a card is dealt before the chunk's first session starts".into()));
                }
                _ => {}
            }
            view.apply(&e.event).map_err(|err| bad(n, err.to_string()))?;
            events.push(e);
        }
        if !matches!(events.last(), Some(e) if matches!(e.event, GameEvent::RoundEnd)) {
            return Err(SimError::Config("the event log stops before the end of a round".into()));
        }
        Ok(RecordedLog {
            seats: header.seats,
            rules: header.rules,
            charts: header.charts,
            dollars_per_unit: header.money.unwrap_or_default().dollars_per_unit,
            // Older logs hold no sessions.
            bankroll: bankroll.filter(|_| header.bjsim_events >= 3),
            bankrolls_known: header.bjsim_events != 2 || header.money.is_some(),
            events,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUN: &str = r#"
        [experiment]
        name = "log_test"
        rounds = 50
        seed = 4
        chunk_rounds = 20

        [[seats]]
        strategy = "random"

        [[seats]]
        strategy = "book_card"
    "#;

    fn written(rounds: u64) -> String {
        let mut out = Vec::new();
        write_event_log(&ExperimentConfig::from_toml(RUN).unwrap(), rounds, &mut out).unwrap();
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn log_holds_the_first_rounds_of_the_run() {
        // [FR-IO-016] Across chunks, and no more rounds than the run has.
        for (asked, last) in [(1, (0, 0)), (20, (0, 19)), (30, (1, 9)), (1000, (2, 9))] {
            let log = RecordedLog::parse(&written(asked)).unwrap();
            let end = log.events.last().unwrap();
            assert_eq!((end.chunk, end.round), last);
            assert_eq!(log.seats, ["random", "book_card"]);
        }
    }

    #[test]
    fn log_round_trips_every_event() {
        // [FR-IO-016]
        let log = RecordedLog::parse(&written(50)).unwrap();
        let mut replay = RunReplay::new(ExperimentConfig::from_toml(RUN).unwrap()).unwrap();
        for e in &log.events {
            assert_eq!(format!("{e:?}"), format!("{:?}", replay.next_event().unwrap().unwrap()));
        }
        assert!(replay.next_event().unwrap().is_none());
    }

    /// A log is version 1 only if older readers can play it. [FR-BET-001]
    /// [FR-BET-011]
    #[test]
    fn logs_with_bets_are_version_2() {
        let log = |seat: &str| {
            let text = format!(
                "[experiment]\nname = \"v\"\nrounds = 100\nseed = 1\nchunk_rounds = 100\n\
                 [[seats]]\nstrategy = \"oracle_shoe\"\n{seat}\n"
            );
            let mut out = Vec::new();
            write_event_log(&ExperimentConfig::from_toml(&text).unwrap(), 100, &mut out).unwrap();
            let log = String::from_utf8(out).unwrap();
            (log.contains("\"bjsim_events\":2"), log.contains("BetPlaced"))
        };
        assert_eq!(log("objective = \"shoe\"\nchoose_bets = true"), (true, true));
        assert_eq!(log("params = { objective = \"shoe\", choose_bets = true }"), (true, true));
        assert_eq!(log("objective = \"shoe\"\nchoose_bets = false"), (false, false));
        assert_eq!(log("bettor = { type = \"flat\", units = 2 }"), (true, true));
    }

    #[test]
    fn bankrolls_make_a_log_version_3() {
        // [FR-VIZ-009] And older logs still open, saying what they do not hold.
        let log = |betting: &str| {
            let text = format!(
                "[experiment]\nname = 'v'\nrounds = 20\nseed = 1\nchunk_rounds = 20\n{betting}\n\
                 [[seats]]\nstrategy = 'book_card'\nbettor = {{ type = 'flat', units = 2 }}\n"
            );
            let mut out = Vec::new();
            write_event_log(&ExperimentConfig::from_toml(&text).unwrap(), 20, &mut out).unwrap();
            String::from_utf8(out).unwrap()
        };
        let with = log("[betting]\ndollars_per_unit = 25\n[bankroll]\nunits = 50\nsession_rounds = 10");
        assert!(with.starts_with("{\"bjsim_events\":3,"));
        assert_eq!(with.matches("SessionStart").count(), 2);
        let parsed = RecordedLog::parse(&with).unwrap();
        assert_eq!((parsed.dollars_per_unit, parsed.bankrolls_known), (Some(25.0), true));

        let without = log("");
        assert!(without.starts_with("{\"bjsim_events\":2,") && !without.contains("SessionStart"));
        assert!(RecordedLog::parse(&without).unwrap().bankrolls_known);
        let old = without.replacen(",\"money\":{\"dollars_per_unit\":null}", "", 1);
        assert_ne!(old, without);
        assert!(!RecordedLog::parse(&old).unwrap().bankrolls_known);
    }

    #[test]
    fn impossible_values_are_reported() {
        // [FR-VIZ-007] On opening, so that nothing overflows while playing.
        let good = written(2);
        let header = good.lines().next().unwrap();
        let err = |header: &str, events: &[String]| {
            let lines: String = events
                .iter()
                .map(|e| format!("{{\"chunk\":0,\"round\":0,\"event\":{e}}}\n"))
                .collect();
            RecordedLog::parse(&format!("{header}\n{lines}")).unwrap_err().to_string()
        };
        let mut empty: serde_json::Value = serde_json::from_str(header).unwrap();
        empty["seats"] = serde_json::json!([]);
        empty["charts"] = serde_json::json!([]);
        let seats = err(&empty.to_string(), &["\"RoundEnd\"".into()]);
        assert!(seats.contains("line 1") && seats.contains("seats"), "{seats}");

        let tens = |event: &str| vec![event.to_string(); 30];
        for event in [r#"{"Deal":{"to":{"Seat":0},"card":9}}"#, r#"{"DealerDraw":{"card":9}}"#] {
            let e = err(header, &tens(event));
            assert!(e.contains("over 21"), "{e}");
        }
        // Without a shuffle, no shoe is this rich.
        let deal = r#"{"Deal":{"to":{"Seat":0},"card":4}}"#;
        let lines: String = (0..40_000)
            .flat_map(|round| [deal, "\"RoundEnd\""].map(|e| format!("{{\"chunk\":0,\"round\":{round},\"event\":{e}}}\n")))
            .collect();
        let e = RecordedLog::parse(&format!("{header}\n{lines}")).unwrap_err().to_string();
        assert!(e.contains("shuffle"), "{e}");

        let double = r#"{"PlayerDecision":{"seat":0,"hand_idx":0,"action":"Double","allowed":7}}"#;
        let e = err(header, &[r#"{"Deal":{"to":{"Seat":0},"card":4}}"#, double, double].map(String::from));
        assert!(e.contains("line 4") && e.contains("doubled twice"), "{e}");
        let sessionless = header.replacen("\"bjsim_events\":1", "\"bjsim_events\":3", 1);
        let e = err(&sessionless, &[r#"{"Deal":{"to":{"Seat":0},"card":4}}"#.into()]);
        assert!(e.contains("session"), "{e}");

        for event in [
            r#"{"BetPlaced":{"seat":0,"amount":1e308}}"#,
            r#"{"SessionStart":{"bankroll":1e308,"min_bet":1}}"#,
            r#"{"Settle":{"seat":0,"hand_idx":0,"outcome":"Win","net":1e308}}"#,
            r#"{"Settle":{"seat":0,"hand_idx":0,"outcome":"Loss","net":-1e308}}"#,
        ] {
            let e = err(header, &[event.into()]);
            assert!(e.contains("line 2") && e.contains("too large"), "{e}");
        }
    }

    #[test]
    fn damaged_logs_are_reported() {
        // [FR-VIZ-007] As errors, never panics.
        let good = written(2);
        let err = |text: &str| RecordedLog::parse(text).unwrap_err().to_string();
        let with_event = |event: &str| {
            let header = good.lines().next().unwrap();
            err(&format!("{header}\n{{\"chunk\":0,\"round\":0,\"event\":{event}}}\n"))
        };

        assert!(err("").contains("empty"));
        assert!(err("{}").contains("header"));
        assert!(err(&good.replacen("\"bjsim_events\":1", "\"bjsim_events\":9", 1)).contains("version 9"));
        let cut = &good[..good.trim_end().rfind('\n').unwrap()];
        assert!(err(cut).contains("end of a round"));
        assert!(err(&good[..good.len() - 5]).contains("line"));
        let skipped: Vec<&str> = good.lines().filter(|l| !l.contains("\"round\":0")).collect();
        assert!(err(&skipped.join("\n")).contains("out of order"));
        assert!(with_event(r#"{"Deal":{"to":{"Seat":5},"card":1}}"#).contains("seat"));
        let one_chart = good.replacen("\"charts\":[null,", "\"charts\":[", 1);
        assert_ne!(one_chart, good);
        assert!(err(&one_chart).contains("charts"));
        assert!(with_event(r#"{"SessionStart":{"bankroll":0.5,"min_bet":1}}"#).contains("session"));
        assert!(err(&good.replacen("\"dollars_per_unit\":null", "\"dollars_per_unit\":-1", 1)).contains("dollars_per_unit"));
        assert!(with_event(r#"{"DealerDraw":{"card":40}}"#).contains("card"));
        assert!(with_event(r#"{"Split":{"seat":0}}"#).contains("split"));
    }
}
