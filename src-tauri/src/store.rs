//! Saved games in SQLite, so an analyzed game reopens without running Stockfish again.

use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::analysis::MoveReview;
use crate::engine::PositionEval;
use crate::game::{self, GameData};

/// Everything needed to show an analyzed game again exactly as it was.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SavedGame {
    pub game: GameData,
    pub evals: Vec<PositionEval>,
    pub reviews: Vec<MoveReview>,
    pub user_color: Option<String>, // "w" / "b" / None
    pub analyzed_depth: u8,
}

/// One row of the library list.
#[derive(Serialize, Debug)]
pub struct GameSummary {
    pub id: i64,
    pub white: Option<String>,
    pub black: Option<String>,
    pub result: Option<String>,
    pub date: Option<String>,
    pub user_color: Option<String>,
    pub analyzed_depth: u8,
    pub blunders: u32, // the user's own blunders when their color is known, else both sides'
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS games (
  id INTEGER PRIMARY KEY,
  pgn TEXT NOT NULL,
  white TEXT, black TEXT, result TEXT, date TEXT, link TEXT UNIQUE,
  user_color TEXT,
  analyzed_depth INTEGER NOT NULL,
  evals_json TEXT NOT NULL,
  created_at TEXT DEFAULT CURRENT_TIMESTAMP
);
CREATE TABLE IF NOT EXISTS reviews (
  game_id INTEGER NOT NULL REFERENCES games(id) ON DELETE CASCADE,
  ply INTEGER NOT NULL,
  white INTEGER NOT NULL,
  class TEXT NOT NULL,
  loss REAL NOT NULL,
  review_json TEXT NOT NULL,
  PRIMARY KEY (game_id, ply)
);";

fn err(e: impl std::fmt::Display) -> String {
    format!("Saved games: {e}")
}

pub fn open(path: &Path) -> Result<Connection, String> {
    let db = Connection::open(path).map_err(err)?;
    db.execute_batch(&format!("PRAGMA foreign_keys = ON;{SCHEMA}"))
        .map_err(err)?;
    Ok(db)
}

/// Saves the game, replacing an earlier save of the same game (same chess.com link, or same moves
/// and headers when there is no link). Returns the new id and whether an old save was replaced.
pub fn save(db: &mut Connection, s: &SavedGame) -> Result<(i64, bool), String> {
    let n = s.game.plies.len();
    if s.reviews.len() != n || s.evals.len() != n + 1 {
        return Err("Finish analyzing the game before saving it.".into());
    }
    let header = |k: &str| {
        s.game
            .headers
            .iter()
            .find(|(h, _)| h == k)
            .map(|(_, v)| v.clone())
    };
    let pgn = game::to_pgn(&s.game);
    let link = header("Link");
    let tx = db.transaction().map_err(err)?;
    let replaced = tx
        .execute(
            "DELETE FROM games WHERE link = ?1 OR (?1 IS NULL AND link IS NULL AND pgn = ?2)",
            params![link, pgn],
        )
        .map_err(err)?
        > 0;
    tx.execute(
        "INSERT INTO games (pgn, white, black, result, date, link, user_color, analyzed_depth, evals_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            pgn,
            header("White"),
            header("Black"),
            header("Result"),
            header("Date"),
            link,
            s.user_color,
            s.analyzed_depth,
            serde_json::to_string(&s.evals).map_err(err)?,
        ],
    )
    .map_err(err)?;
    let id = tx.last_insert_rowid();
    for (r, p) in s.reviews.iter().zip(&s.game.plies) {
        tx.execute(
            "INSERT INTO reviews (game_id, ply, white, class, loss, review_json) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                id,
                r.ply as i64,
                p.white,
                format!("{:?}", r.class),
                r.win_before - r.win_after,
                serde_json::to_string(r).map_err(err)?,
            ],
        )
        .map_err(err)?;
    }
    tx.commit().map_err(err)?;
    Ok((id, replaced))
}

/// Newest first.
pub fn list(db: &Connection) -> Result<Vec<GameSummary>, String> {
    let mut stmt = db
        .prepare(
            "SELECT g.id, g.white, g.black, g.result, g.date, g.user_color, g.analyzed_depth,
               (SELECT COUNT(*) FROM reviews r WHERE r.game_id = g.id AND r.class = 'Blunder'
                  AND (g.user_color IS NULL OR r.white = (g.user_color = 'w')))
             FROM games g ORDER BY g.id DESC",
        )
        .map_err(err)?;
    stmt.query_map([], |r| {
        Ok(GameSummary {
            id: r.get(0)?,
            white: r.get(1)?,
            black: r.get(2)?,
            result: r.get(3)?,
            date: r.get(4)?,
            user_color: r.get(5)?,
            analyzed_depth: r.get(6)?,
            blunders: r.get(7)?,
        })
    })
    .and_then(|rows| rows.collect())
    .map_err(err)
}

pub fn load(db: &Connection, id: i64) -> Result<SavedGame, String> {
    let (pgn, user_color, analyzed_depth, evals): (String, Option<String>, u8, String) = db
        .query_row(
            "SELECT pgn, user_color, analyzed_depth, evals_json FROM games WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()
        .map_err(err)?
        .ok_or("That saved game no longer exists.")?;
    let mut stmt = db
        .prepare("SELECT review_json FROM reviews WHERE game_id = ?1 ORDER BY ply")
        .map_err(err)?;
    let reviews = stmt
        .query_map([id], |r| r.get::<_, String>(0))
        .and_then(|rows| rows.collect::<Result<Vec<_>, _>>())
        .map_err(err)?
        .iter()
        .map(|j| serde_json::from_str(j).map_err(err))
        .collect::<Result<_, _>>()?;
    Ok(SavedGame {
        game: game::parse_pgn(&pgn)?,
        evals: serde_json::from_str(&evals).map_err(err)?,
        reviews,
        user_color,
        analyzed_depth,
    })
}

pub fn delete(db: &Connection, id: i64) -> Result<(), String> {
    db.execute("DELETE FROM games WHERE id = ?1", [id])
        .map_err(err)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::review_ply;
    use crate::engine::Score;
    use shakmaty::{Chess, Position};

    /// A real game with made-up evals that swing enough to produce blunders.
    fn analyzed(pgn_file: &str, user_color: Option<&str>) -> SavedGame {
        let pgn = std::fs::read_to_string(format!("tests/fixtures/{pgn_file}")).unwrap();
        let game = game::parse_pgn(&pgn).unwrap();
        let fens = std::iter::once(&game.start_fen).chain(game.plies.iter().map(|p| &p.fen_after));
        let evals: Vec<PositionEval> = fens
            .enumerate()
            .map(|(i, fen)| PositionEval {
                fen: fen.clone(),
                score: Score::Cp(match i % 8 {
                    1 => -800, // White blunders
                    4 => 800,  // Black blunders
                    _ => 30,
                }),
                // Some legal move other than the one played, so swings count as mistakes.
                best_uci: game.plies.get(i).and_then(|p| {
                    let pos: Chess = game::position(fen).unwrap();
                    pos.legal_moves()
                        .into_iter()
                        .map(game::uci_of)
                        .find(|u| *u != p.uci)
                }),
                pv: game
                    .plies
                    .iter()
                    .skip(i)
                    .take(4)
                    .map(|p| p.uci.clone())
                    .collect(),
                depth: 16,
            })
            .collect();
        let reviews = (0..game.plies.len())
            .map(|i| review_ply(&game, &evals, i))
            .collect();
        SavedGame {
            game,
            evals,
            reviews,
            user_color: user_color.map(String::from),
            analyzed_depth: 16,
        }
    }

    fn json<T: Serialize>(v: &T) -> String {
        serde_json::to_string(v).unwrap()
    }

    #[test]
    fn round_trip_is_identical() {
        let mut db = open(Path::new(":memory:")).unwrap();
        for f in ["real_scotch.pgn", "from_fen.pgn", "promo_ep.pgn"] {
            let s = analyzed(f, Some("b"));
            let (id, replaced) = save(&mut db, &s).unwrap();
            assert!(!replaced);
            assert_eq!(json(&load(&db, id).unwrap()), json(&s), "{f}");
        }
    }

    #[test]
    fn duplicates_replace_and_delete_cascades() {
        let mut db = open(Path::new(":memory:")).unwrap();
        let s = analyzed("real_scotch.pgn", Some("w"));
        save(&mut db, &s).unwrap();
        let (id, replaced) = save(&mut db, &s).unwrap();
        assert!(replaced);
        let games = list(&db).unwrap();
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].analyzed_depth, 16);
        let all: u32 = db
            .query_row(
                "SELECT COUNT(*) FROM reviews WHERE class = 'Blunder'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(
            games[0].blunders > 0 && games[0].blunders < all,
            "only White's blunders count: {} of {all}",
            games[0].blunders
        );
        delete(&db, id).unwrap();
        assert!(list(&db).unwrap().is_empty());
        let left: u32 = db
            .query_row("SELECT COUNT(*) FROM reviews", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 0);
    }

    #[test]
    fn unfinished_analysis_is_refused() {
        let mut db = open(Path::new(":memory:")).unwrap();
        let mut s = analyzed("real_scotch.pgn", None);
        s.reviews.pop();
        assert!(save(&mut db, &s).is_err());
    }

    #[test]
    fn hundred_games_stay_small() {
        let path = std::env::temp_dir().join(format!("chess-coach-size-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut db = open(&path).unwrap();
        let mut s = analyzed("real_scotch.pgn", Some("w"));
        for i in 0..100 {
            s.game.headers.retain(|(k, _)| k != "Link");
            s.game
                .headers
                .push(("Link".into(), format!("https://example.com/game/{i}")));
            save(&mut db, &s).unwrap();
        }
        drop(db);
        let size = std::fs::metadata(&path).unwrap().len();
        std::fs::remove_file(&path).unwrap();
        println!("100 games: {} KB", size / 1024);
        assert!(size < 10 * 1024 * 1024);
    }
}
