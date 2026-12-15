// No console window behind the app in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Phase 2 visualizer shell (SPEC §15). The table logic lives in
//! `bj_sim::live`; this crate only carries it across to the webview.

use std::sync::Mutex;

use bj_sim::{LiveEvent, LiveTable, TableView};
use serde::Serialize;
use tauri::State;

/// The most events one `step` call plays, so a fast play speed cannot stall the UI.
const MAX_EVENTS_PER_CALL: u32 = 10_000;

struct Session {
    live: LiveTable,
    view: TableView,
}

#[derive(Default)]
struct AppState(Mutex<Option<Session>>);

#[derive(Serialize)]
struct StepOut {
    events: Vec<LiveEvent>,
    view: TableView,
}

/// Start a live table from experiment TOML text. [FR-VIZ-001]
#[tauri::command]
fn open_experiment(text: String, state: State<AppState>) -> Result<TableView, String> {
    let live = LiveTable::from_toml(&text).map_err(|e| e.to_string())?;
    let view = TableView::new(live.num_seats(), live.rules());
    let shown = view.clone();
    *state.0.lock().map_err(|e| e.to_string())? = Some(Session { live, view });
    Ok(shown)
}

/// Advance the open table by `count` events. [FR-VIZ-002]
#[tauri::command]
fn step(count: u32, state: State<AppState>) -> Result<StepOut, String> {
    let mut guard = state.0.lock().map_err(|e| e.to_string())?;
    let session = guard.as_mut().ok_or("no experiment is open")?;
    let count = count.clamp(1, MAX_EVENTS_PER_CALL);
    let mut events = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let e = session.live.next_event();
        session.view.apply(&e.event);
        events.push(e);
    }
    Ok(StepOut { events, view: session.view.clone() })
}

fn main() {
    tauri::Builder::default()
        .manage(AppState::default())
        .invoke_handler(tauri::generate_handler![open_experiment, step])
        .run(tauri::generate_context!())
        .expect("error while running the visualizer");
}
