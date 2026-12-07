use serde::{Deserialize, Serialize};
use shakmaty::{Chess, Position};

use crate::engine::{PositionEval, Score};
use crate::explain::{self, Fact};
use crate::game::{self, GameData};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub enum MoveClass {
    Best,
    Good,
    Inaccuracy,
    Mistake,
    Blunder,
    MissedWin,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct MoveReview {
    pub ply: usize,
    pub played_san: String,
    pub best_san: Option<String>,
    pub best_uci: Option<String>,
    pub win_before: f32,
    pub win_after: f32,
    pub class: MoveClass,
    pub eval_after: Score,
    pub facts: Vec<Fact>,
    pub text: String,
}

// Tunable thresholds, in win% points lost.
const GOOD_BELOW: f32 = 10.0;
const INACCURACY_BELOW: f32 = 20.0;
const MISTAKE_BELOW: f32 = 30.0;
const BEST_BELOW: f32 = 2.0;

/// Lichess win% formula, White's point of view. Mate is a certain win/loss.
pub fn win_pct(score: Score) -> f32 {
    match score {
        Score::Cp(cp) => 50.0 + 50.0 * (2.0 / (1.0 + (-0.003_682_08 * cp as f32).exp()) - 1.0),
        Score::Mate(n) if n > 0 => 100.0,
        Score::Mate(n) if n < 0 => 0.0,
        Score::Mate(_) => 0.0, // Mate(0): side to move is mated; caller flips by mover
    }
}

/// Win% for White, treating Mate(0) as a loss for `mated_is_white`.
fn white_win(eval: &PositionEval, white_to_move: bool) -> f32 {
    match eval.score {
        Score::Mate(0) => {
            if white_to_move {
                0.0
            } else {
                100.0
            }
        }
        s => win_pct(s),
    }
}

pub fn mate_for(score: Score, white: bool) -> bool {
    matches!(score, Score::Mate(n) if (n > 0) == white && n != 0)
}

pub fn classify(
    before: &PositionEval,
    after: &PositionEval,
    played_uci: &str,
    white: bool,
    only_move: bool,
) -> (MoveClass, f32, f32) {
    let mover = |w: f32| if white { w } else { 100.0 - w };
    let win_before = mover(white_win(before, white));
    let win_after = mover(white_win(after, !white));
    let loss = (win_before - win_after).max(0.0);

    let class = if before.best_uci.as_deref() == Some(played_uci) || loss < BEST_BELOW || only_move
    {
        MoveClass::Best
    } else if loss < GOOD_BELOW {
        MoveClass::Good
    } else if loss < INACCURACY_BELOW {
        MoveClass::Inaccuracy
    } else if win_before >= 75.0 && win_after < 60.0
        || mate_for(before.score, white) && !mate_for(after.score, white)
    {
        MoveClass::MissedWin
    } else if loss < MISTAKE_BELOW {
        MoveClass::Mistake
    } else {
        MoveClass::Blunder
    };
    (class, win_before, win_after)
}

/// Review of ply `i`, given evals of every position 0..=N.
pub fn review_ply(game: &GameData, evals: &[PositionEval], i: usize) -> MoveReview {
    let ply = &game.plies[i];
    let only_move =
        game::position(&ply.fen_before).is_ok_and(|p: Chess| p.legal_moves().len() == 1);
    let (class, win_before, win_after) =
        classify(&evals[i], &evals[i + 1], &ply.uci, ply.white, only_move);
    let (facts, text) = explain::explain(ply, &evals[i], &evals[i + 1], class);
    MoveReview {
        ply: i,
        played_san: ply.san.clone(),
        best_san: evals[i]
            .best_uci
            .as_deref()
            .and_then(|u| game::san_of(&ply.fen_before, u)),
        best_uci: evals[i].best_uci.clone(),
        win_before,
        win_after,
        class,
        eval_after: evals[i + 1].score,
        facts,
        text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(score: Score, best: &str) -> PositionEval {
        PositionEval {
            fen: String::new(),
            score,
            best_uci: Some(best.into()),
            pv: vec![],
            depth: 16,
        }
    }

    // (before cp, after cp, white mover, played == best, expected)
    #[test]
    fn table() {
        use MoveClass::*;
        let rows = [
            (30, 30, true, true, Best),
            (30, 10, true, false, Best), // tiny loss
            (30, -50, true, false, Good),
            (30, -150, true, false, Inaccuracy),
            (30, -300, true, false, Mistake),
            (30, -700, true, false, Blunder),
            (-30, 700, false, false, Blunder), // Black mover, White gets +7
            (500, 100, true, false, MissedWin),
            (-500, -100, false, false, MissedWin),
        ];
        for (b, a, white, same, want) in rows {
            let before = ev(Score::Cp(b), "e2e4");
            let after = ev(Score::Cp(a), "a7a6");
            let played = if same { "e2e4" } else { "d2d4" };
            assert_eq!(
                classify(&before, &after, played, white, false).0,
                want,
                "{b} -> {a} white={white}"
            );
        }
    }

    #[test]
    fn mate_cases() {
        let before = ev(Score::Mate(2), "d1h5");
        let after = ev(Score::Cp(100), "a7a6");
        assert_eq!(
            classify(&before, &after, "a2a3", true, false).0,
            MoveClass::MissedWin
        );
        // Walking into a mate against the mover is a blunder.
        let before = ev(Score::Cp(0), "e2e4");
        let after = ev(Score::Mate(-2), "d8h4");
        assert_eq!(
            classify(&before, &after, "f2f3", true, false).0,
            MoveClass::Blunder
        );
        // Delivering mate: Mate(0) after White's move is a win for White.
        let after = ev(Score::Mate(0), "");
        assert_eq!(
            classify(&ev(Score::Mate(1), "h5f7"), &after, "h5f7", true, false).0,
            MoveClass::Best
        );
    }

    #[test]
    fn only_move_is_best() {
        let before = ev(Score::Cp(0), "a1a2");
        let after = ev(Score::Cp(-900), "x");
        assert_eq!(
            classify(&before, &after, "a1b1", true, true).0,
            MoveClass::Best
        );
    }

    #[test]
    fn win_pct_is_sane() {
        assert!((win_pct(Score::Cp(0)) - 50.0).abs() < 0.01);
        assert!(win_pct(Score::Cp(300)) > 70.0 && win_pct(Score::Cp(300)) < 80.0);
        assert!(win_pct(Score::Cp(-300)) < 30.0);
    }

    /// Needs the real engine: STOCKFISH=path cargo test -- --ignored --nocapture
    #[test]
    #[ignore]
    fn hanging_queen_game_is_flagged() {
        use crate::engine::Engine;
        use std::sync::atomic::AtomicBool;
        let game =
            game::parse_pgn(&std::fs::read_to_string("tests/fixtures/hanging_queen.pgn").unwrap())
                .unwrap();
        let mut engine =
            Engine::spawn(std::path::Path::new(&std::env::var("STOCKFISH").unwrap())).unwrap();
        let no = AtomicBool::new(false);
        let start = std::time::Instant::now();
        let mut fens = vec![game.start_fen.clone()];
        fens.extend(game.plies.iter().map(|p| p.fen_after.clone()));
        let evals: Vec<_> = fens
            .iter()
            .map(|f| engine.evaluate(f, 16, &no).unwrap())
            .collect();
        println!(
            "{} positions at depth 16 in {:?}",
            evals.len(),
            start.elapsed()
        );
        let r = review_ply(&game, &evals, 3); // 2... Qh4
        println!("{r:?}");
        assert_eq!(r.class, MoveClass::Blunder);
        assert_eq!(evals[4].best_uci.as_deref(), Some("f3h4"));
        assert_eq!(review_ply(&game, &evals, 0).class, MoveClass::Best);
    }

    /// Prints every review of the beginner fixtures with the real engine:
    /// STOCKFISH=path cargo test explain_fixture_games -- --ignored --nocapture
    #[test]
    #[ignore]
    fn explain_fixture_games() {
        use crate::engine::Engine;
        use std::sync::atomic::AtomicBool;
        let mut engine =
            Engine::spawn(std::path::Path::new(&std::env::var("STOCKFISH").unwrap())).unwrap();
        let no = AtomicBool::new(false);
        for name in [
            "real_scotch.pgn",
            "beginner.pgn",
            "beginner2.pgn",
            "hanging_queen.pgn",
        ] {
            let game = game::parse_pgn(
                &std::fs::read_to_string(format!("tests/fixtures/{name}")).unwrap(),
            )
            .unwrap();
            let mut fens = vec![game.start_fen.clone()];
            fens.extend(game.plies.iter().map(|p| p.fen_after.clone()));
            let evals: Vec<_> = fens
                .iter()
                .map(|f| engine.evaluate(f, 16, &no).unwrap())
                .collect();
            println!("== {name}");
            for i in 0..game.plies.len() {
                let r = review_ply(&game, &evals, i);
                println!(
                    "{}{} {} [{:?}] {}\n    after: {:?} {:?}",
                    i / 2 + 1,
                    if i % 2 == 0 { "." } else { "..." },
                    r.played_san,
                    r.class,
                    r.text,
                    evals[i + 1].score,
                    evals[i + 1].pv.iter().take(6).collect::<Vec<_>>()
                );
            }
        }
    }
}
