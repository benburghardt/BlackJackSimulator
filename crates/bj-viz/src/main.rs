// No console window behind the app in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Phase 2 visualizer shell (SPEC §15). The table logic lives in
//! `bj_sim::live` and `bj_sim::replay`; this crate only carries it across to
//! the webview.
//!
//! Commands are `async` so that a long jump through a run does not freeze the
//! window; the mutex keeps them one at a time.

use std::sync::Mutex;

use bj_sim::{Frame, LiveEvent, Player};
use serde::Serialize;
use tauri::State;

/// The most events one `step` call plays, so a fast play speed cannot stall the UI.
const MAX_EVENTS_PER_CALL: u32 = 10_000;

#[derive(Default)]
struct AppState(Mutex<Option<Player>>);

impl AppState {
    fn with_player<T>(
        &self,
        f: impl FnOnce(&mut Player) -> Result<T, bj_sim::SimError>,
    ) -> Result<T, String> {
        let mut guard = self.0.lock().map_err(|e| e.to_string())?;
        f(guard.as_mut().ok_or("no file is open")?).map_err(|e| e.to_string())
    }
}

#[derive(Serialize)]
struct Opened {
    /// Each seat's strategy name.
    seats: Vec<String>,
    frame: Frame,
}

#[derive(Serialize)]
struct Moved {
    events: Vec<LiveEvent>,
    frame: Frame,
}

/// Open an experiment, a run's manifest or an event log. [FR-VIZ-001] [FR-VIZ-007]
#[tauri::command(async)]
fn open(name: String, text: String, state: State<'_, AppState>) -> Result<Opened, String> {
    let player = Player::open(&name, &text).map_err(|e| e.to_string())?;
    let opened = Opened { seats: player.seats(), frame: player.frame() };
    *state.0.lock().map_err(|e| e.to_string())? = Some(player);
    Ok(opened)
}

/// Advance by up to `count` events. [FR-VIZ-002]
#[tauri::command(async)]
fn step(count: u32, state: State<'_, AppState>) -> Result<Moved, String> {
    state.with_player(|p| {
        let events = p.step(count.clamp(1, MAX_EVENTS_PER_CALL) as usize)?;
        Ok(Moved { events, frame: p.frame() })
    })
}

/// Undo the last event. [FR-VIZ-006]
#[tauri::command(async)]
fn back(state: State<'_, AppState>) -> Result<Frame, String> {
    state.with_player(|p| {
        p.back()?;
        Ok(p.frame())
    })
}

/// Jump to a round. [FR-VIZ-006]
#[tauri::command(async)]
fn goto(chunk: u64, round: u64, state: State<'_, AppState>) -> Result<Moved, String> {
    state.with_player(|p| {
        let events = p.goto(chunk, round)?;
        Ok(Moved { events, frame: p.frame() })
    })
}

fn main() {
    tauri::Builder::default()
        .manage(AppState::default())
        .invoke_handler(tauri::generate_handler![open, step, back, goto])
        .run(tauri::generate_context!())
        .expect("error while running the visualizer");
}
