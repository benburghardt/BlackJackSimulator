// No console window behind the app in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Phase 2 visualizer shell (SPEC §15). The table logic lives in
//! `bj_sim::live` and `bj_sim::replay`; this crate only carries it across to
//! the webview.
//!
//! Commands are `async` so that a long jump through a run does not freeze the
//! window; the mutex keeps them one at a time.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::Mutex;

use bj_sim::{BalanceChart, Frame, LiveEvent, Player, SeatInfo, SimError};
use serde::Serialize;
use tauri::State;

/// The most events one `step` call plays, so a fast play speed cannot stall the UI.
const MAX_EVENTS_PER_CALL: u32 = 10_000;

#[derive(Default)]
struct AppState(Mutex<Option<Player>>);

impl AppState {
    fn with_player<T>(
        &self,
        f: impl FnOnce(&mut Player) -> Result<T, SimError>,
    ) -> Result<T, String> {
        let mut guard = self.0.lock().map_err(|e| e.to_string())?;
        let player = guard.as_mut().ok_or("no file is open")?;
        let done = guarded(|| f(player).map_err(|e| e.to_string()));
        if done.is_none() {
            // Whatever it was doing is half done.
            *guard = None;
        }
        done.unwrap_or_else(|| Err(format!("{BUG}; open the file again to go on")))
    }
}

const BUG: &str = "something went wrong inside the viewer, which is a bug";

/// `None` if `f` panicked. A command that panics would never answer the webview,
/// and would leave the mutex poisoned.
fn guarded<T>(f: impl FnOnce() -> T) -> Option<T> {
    catch_unwind(AssertUnwindSafe(f)).ok()
}

#[derive(Serialize)]
struct Opened {
    seats: Vec<SeatInfo>,
    /// The log must not name the hole card when it is dealt.
    hole_card_face_down: bool,
    /// [FR-BET-010]
    dollars_per_unit: Option<f64>,
    /// False for an old event log with bets, which leaves out any bankroll.
    bankrolls_known: bool,
    frame: Frame,
}

#[derive(Serialize)]
struct OpenError {
    message: String,
    /// A relative chart path was not found, or led to a file that the run did not
    /// play from, so the user has to say which folder it starts in.
    needs_chart_folder: bool,
}

/// The events just played.
#[derive(Serialize)]
struct Stepped {
    events: Vec<LiveEvent>,
    frame: Frame,
}

/// A move other than forwards: `log` replaces the whole event list. [FR-VIZ-013]
#[derive(Serialize)]
struct Moved {
    log: Vec<LiveEvent>,
    frame: Frame,
}

impl Moved {
    fn to(player: &Player) -> Self {
        Moved { log: player.log(), frame: player.frame() }
    }
}

/// Where relative chart paths start: the folder the user gave, or else the
/// current folder and those above it. The webview does not say where a file it
/// opened is, and the app is seldom started where `bjsim run` was. [FR-VIZ-012]
fn chart_folders(given: Option<&str>) -> std::io::Result<Vec<PathBuf>> {
    Ok(match given {
        Some(folder) => vec![folder.into()],
        None => std::env::current_dir()?.ancestors().map(PathBuf::from).collect(),
    })
}

/// Open an experiment, a run's manifest or an event log. [FR-VIZ-001] [FR-VIZ-007]
#[tauri::command(async)]
fn open(
    name: String,
    text: String,
    chart_folder: Option<String>,
    state: State<'_, AppState>,
) -> Result<Opened, OpenError> {
    let player = guarded(|| {
        chart_folders(chart_folder.as_deref())
            .map_err(SimError::from)
            .and_then(|folders| Player::open_with_charts_in(&name, &text, &folders))
    })
    .ok_or_else(|| OpenError { needs_chart_folder: false, message: BUG.into() })?
    .map_err(|e| OpenError {
        needs_chart_folder: matches!(e, SimError::ChartNotFound { .. } | SimError::FileChanged { .. }),
        message: e.to_string(),
    })?;
    let opened = Opened {
        seats: player.seats().to_vec(),
        hole_card_face_down: player.hole_card_face_down(),
        dollars_per_unit: player.dollars_per_unit(),
        bankrolls_known: player.bankrolls_known(),
        frame: player.frame(),
    };
    let mut guard = state.0.lock().map_err(|e| OpenError {
        needs_chart_folder: false,
        message: e.to_string(),
    })?;
    *guard = Some(player);
    Ok(opened)
}

/// Advance by up to `count` events. [FR-VIZ-002]
#[tauri::command(async)]
fn step(count: u32, state: State<'_, AppState>) -> Result<Stepped, String> {
    state.with_player(|p| {
        let events = p.step(count.clamp(1, MAX_EVENTS_PER_CALL) as usize)?;
        Ok(Stepped { events, frame: p.frame() })
    })
}

/// Undo the last event. [FR-VIZ-006]
#[tauri::command(async)]
fn back(state: State<'_, AppState>) -> Result<Moved, String> {
    state.with_player(|p| {
        p.back()?;
        Ok(Moved::to(p))
    })
}

/// Jump to a round. [FR-VIZ-006]
#[tauri::command(async)]
fn goto(chunk: u64, round: u64, state: State<'_, AppState>) -> Result<Moved, String> {
    state.with_player(|p| {
        p.goto(chunk, round)?;
        Ok(Moved::to(p))
    })
}

/// A seat's bankroll over the rounds played, for a drawing `width` columns wide.
/// [FR-VIZ-010]
#[tauri::command(async)]
fn balance_chart(
    seat: usize,
    latest_session: bool,
    width: u32,
    state: State<'_, AppState>,
) -> Result<Option<BalanceChart>, String> {
    state.with_player(|p| Ok(p.balance_chart(seat, latest_session, width)))
}

fn main() {
    tauri::Builder::default()
        .manage(AppState::default())
        .invoke_handler(tauri::generate_handler![open, step, back, goto, balance_chart])
        .run(tauri::generate_context!())
        .expect("error while running the visualizer");
}
