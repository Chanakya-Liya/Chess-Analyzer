mod analysis;
mod engine;
mod explain;
mod game;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

use analysis::MoveReview;
use engine::{Engine, PositionEval};
use game::{GameData, Ply};

#[derive(Default)]
struct AppState {
    engine: Arc<Mutex<Option<Engine>>>,
    cancel: Arc<AtomicBool>,
}

/// The sidecar sits next to the app executable, without the target-triple suffix.
fn engine_path() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let name = if cfg!(windows) {
        "stockfish.exe"
    } else {
        "stockfish"
    };
    Ok(exe.parent().ok_or("no exe dir")?.join(name))
}

/// Runs a search on the shared engine, starting it on first use. A dead engine is dropped so the next call restarts it.
fn search(
    slot: &Mutex<Option<Engine>>,
    fen: &str,
    depth: u8,
    cancel: &AtomicBool,
) -> Result<PositionEval, String> {
    let mut guard = slot.lock().map_err(|_| "engine lock poisoned")?;
    if guard.is_none() {
        *guard = Some(Engine::spawn(&engine_path()?)?);
    }
    let result = guard.as_mut().unwrap().evaluate(fen, depth, cancel);
    if matches!(&result, Err(e) if e != "cancelled" && e.contains("Stockfish")) {
        *guard = None;
    }
    result
}

#[tauri::command]
fn parse_pgn(pgn: String) -> Result<GameData, String> {
    game::parse_pgn(&pgn)
}

#[tauri::command]
fn legal_dests(fen: String) -> Result<HashMap<String, Vec<String>>, String> {
    game::legal_dests(&fen)
}

#[tauri::command]
fn play_move(fen: String, uci: String) -> Result<Ply, String> {
    game::play_move(&fen, &uci)
}

/// The positions along an engine line, for the "Show line" animation.
#[tauri::command]
fn play_line(fen: String, pv: Vec<String>) -> Result<Vec<Ply>, String> {
    let mut fen = fen;
    pv.iter()
        .take(10)
        .map(|uci| {
            let ply = game::play_move(&fen, uci)?;
            fen.clone_from(&ply.fen_after);
            Ok(ply)
        })
        .collect()
}

#[tauri::command]
async fn eval_position(
    state: State<'_, AppState>,
    fen: String,
    depth: Option<u8>,
) -> Result<PositionEval, String> {
    let (engine, cancel) = (state.engine.clone(), Arc::new(AtomicBool::new(false)));
    tauri::async_runtime::spawn_blocking(move || {
        search(&engine, &fen, depth.unwrap_or(14), &cancel)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(Serialize, Clone)]
struct Progress {
    index: usize,
    total: usize,
    eval: PositionEval,
    review: Option<MoveReview>, // review of ply index-1, available once both its evals exist
}

#[tauri::command]
fn analyze_game(app: AppHandle, state: State<AppState>, game: GameData, depth: Option<u8>) {
    let (engine, cancel) = (state.engine.clone(), state.cancel.clone());
    cancel.store(false, Ordering::Relaxed);
    let depth = depth.unwrap_or(16).clamp(8, 24);
    std::thread::spawn(move || {
        let fens: Vec<&str> = std::iter::once(game.start_fen.as_str())
            .chain(game.plies.iter().map(|p| p.fen_after.as_str()))
            .collect();
        let mut evals: Vec<PositionEval> = Vec::with_capacity(fens.len());
        if let Some(Err(e)) = engine
            .lock()
            .ok()
            .and_then(|mut g| g.as_mut().map(|e| e.new_game()))
        {
            let _ = app.emit("analysis-error", e);
        }
        for (i, fen) in fens.iter().enumerate() {
            match search(&engine, fen, depth, &cancel) {
                Ok(eval) => {
                    evals.push(eval.clone());
                    let review = (i > 0).then(|| analysis::review_ply(&game, &evals, i - 1));
                    let _ = app.emit(
                        "analysis-progress",
                        Progress {
                            index: i,
                            total: fens.len(),
                            eval,
                            review,
                        },
                    );
                }
                Err(e) if e == "cancelled" => {
                    let _ = app.emit("analysis-cancelled", ());
                    return;
                }
                Err(e) => {
                    let _ = app.emit("analysis-error", e);
                    return;
                }
            }
        }
        let _ = app.emit("analysis-done", ());
    });
}

#[tauri::command]
fn cancel_analysis(state: State<AppState>) {
    state.cancel.store(true, Ordering::Relaxed);
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(AppState::default())
        .invoke_handler(tauri::generate_handler![
            parse_pgn,
            legal_dests,
            play_move,
            play_line,
            eval_position,
            analyze_game,
            cancel_analysis
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
