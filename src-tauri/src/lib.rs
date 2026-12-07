mod analysis;
mod engine;
mod explain;
mod game;
mod store;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

use analysis::MoveReview;
use engine::{Engine, PositionEval};
use game::{GameData, Ply};
use store::{GameSummary, SavedGame};

/// The saved-games database, opened at startup in the app data folder.
struct Db(Mutex<rusqlite::Connection>);

impl Db {
    fn conn(&self) -> Result<std::sync::MutexGuard<'_, rusqlite::Connection>, String> {
        self.0.lock().map_err(|_| "db lock poisoned".to_string())
    }
}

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
    res: Resources,
    cancel: &AtomicBool,
) -> Result<PositionEval, String> {
    let mut guard = slot.lock().map_err(|_| "engine lock poisoned")?;
    if guard.is_none() {
        *guard = Some(Engine::spawn(&engine_path()?)?);
    }
    let engine = guard.as_mut().unwrap();
    let result = engine
        .configure(res.threads, res.hash_mb)
        .and_then(|_| engine.evaluate(fen, depth, cancel));
    if matches!(&result, Err(e) if e != "cancelled" && e.contains("Stockfish")) {
        *guard = None;
    }
    result
}

/// How much CPU and RAM Stockfish may use, chosen in the app.
#[derive(Deserialize, Clone, Copy)]
struct Resources {
    threads: u32,
    hash_mb: u32,
}

impl Resources {
    fn clamped(self) -> Self {
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get() as u32);
        Resources {
            threads: self.threads.clamp(1, cores),
            hash_mb: self.hash_mb.clamp(16, 1024),
        }
    }
}

impl Default for Resources {
    fn default() -> Self {
        Resources {
            threads: engine::default_threads(),
            hash_mb: 64,
        }
    }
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
    resources: Option<Resources>,
) -> Result<PositionEval, String> {
    let (engine, cancel) = (state.engine.clone(), Arc::new(AtomicBool::new(false)));
    let res = resources.unwrap_or_default().clamped();
    tauri::async_runtime::spawn_blocking(move || {
        search(&engine, &fen, depth.unwrap_or(14), res, &cancel)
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
fn analyze_game(
    app: AppHandle,
    state: State<AppState>,
    game: GameData,
    depth: Option<u8>,
    resources: Option<Resources>,
) {
    let res = resources.unwrap_or_default().clamped();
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
            match search(&engine, fen, depth, res, &cancel) {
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

#[tauri::command]
fn save_game(db: State<Db>, saved: SavedGame) -> Result<(i64, bool), String> {
    store::save(&mut *db.conn()?, &saved)
}

#[tauri::command]
fn list_games(db: State<Db>) -> Result<Vec<GameSummary>, String> {
    store::list(&*db.conn()?)
}

#[tauri::command]
fn load_game(db: State<Db>, id: i64) -> Result<SavedGame, String> {
    store::load(&*db.conn()?, id)
}

#[tauri::command]
fn delete_game(db: State<Db>, id: i64) -> Result<(), String> {
    store::delete(&*db.conn()?, id)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(AppState::default())
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&dir)?;
            app.manage(Db(Mutex::new(store::open(&dir.join("games.db"))?)));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            parse_pgn,
            legal_dests,
            play_move,
            play_line,
            eval_position,
            analyze_game,
            cancel_analysis,
            save_game,
            list_games,
            load_game,
            delete_game
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
