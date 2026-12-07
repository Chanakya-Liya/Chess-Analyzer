use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use shakmaty::Position;

use crate::game;

/// Always from White's point of view once returned by `evaluate`.
/// `Mate(0)` means the side to move is already checkmated.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(tag = "kind", content = "value")]
pub enum Score {
    Cp(i32),
    Mate(i32),
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct PositionEval {
    pub fen: String,
    pub score: Score,
    pub best_uci: Option<String>,
    pub pv: Vec<String>,
    pub depth: u8,
}

/// Half the cores, at most 4: leaves the PC usable while analyzing.
pub fn default_threads() -> u32 {
    std::thread::available_parallelism()
        .map_or(1, |n| n.get() as u32 / 2)
        .clamp(1, 4)
}

pub struct Engine {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    opts: (u32, u32), // (threads, hash MB) currently set
}

impl Engine {
    pub fn spawn(path: &Path) -> Result<Engine, String> {
        let mut cmd = Command::new(path);
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: no console popup
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Could not start Stockfish at {}: {e}", path.display()))?;
        let stdin = child.stdin.take().ok_or("no stdin")?;
        let stdout = BufReader::new(child.stdout.take().ok_or("no stdout")?);
        let mut engine = Engine {
            child,
            stdin,
            stdout,
            opts: (0, 0),
        };
        engine.send("uci")?;
        engine.wait_for("uciok")?;
        engine.configure(default_threads(), 64)?;
        Ok(engine)
    }

    /// Sets CPU threads and hash size (MB), only if they changed. Call between searches.
    pub fn configure(&mut self, threads: u32, hash_mb: u32) -> Result<(), String> {
        if self.opts == (threads, hash_mb) {
            return Ok(());
        }
        self.send(&format!("setoption name Threads value {threads}"))?;
        self.send(&format!("setoption name Hash value {hash_mb}"))?;
        self.send("isready")?;
        self.wait_for("readyok")?;
        self.opts = (threads, hash_mb);
        Ok(())
    }

    fn send(&mut self, cmd: &str) -> Result<(), String> {
        writeln!(self.stdin, "{cmd}").map_err(|e| format!("Stockfish stopped: {e}"))
    }

    fn line(&mut self) -> Result<String, String> {
        let mut line = String::new();
        match self.stdout.read_line(&mut line) {
            Ok(0) | Err(_) => Err("Stockfish stopped unexpectedly.".into()),
            Ok(_) => Ok(line),
        }
    }

    fn wait_for(&mut self, token: &str) -> Result<(), String> {
        while self.line()?.trim() != token {}
        Ok(())
    }

    pub fn new_game(&mut self) -> Result<(), String> {
        self.send("ucinewgame")?;
        self.send("isready")?;
        self.wait_for("readyok")
    }

    /// Searches `fen` to `depth`. If `cancel` becomes true mid-search, sends `stop` and returns Err.
    pub fn evaluate(
        &mut self,
        fen: &str,
        depth: u8,
        cancel: &AtomicBool,
    ) -> Result<PositionEval, String> {
        // Stockfish 19 exits on an invalid FEN, so validate first.
        let pos = game::position(fen)?;
        let white_to_move = pos.turn().is_white();
        if pos.is_checkmate() {
            return Ok(PositionEval {
                fen: fen.into(),
                score: Score::Mate(0),
                best_uci: None,
                pv: vec![],
                depth: 0,
            });
        }

        self.send(&format!("position fen {fen}"))?;
        self.send(&format!("go depth {depth}"))?;
        let mut last: Option<Info> = None;
        let mut stopped = false;
        loop {
            if !stopped && cancel.load(Ordering::Relaxed) {
                self.send("stop")?;
                stopped = true;
            }
            let line = self.line()?;
            if let Some(best) = line.strip_prefix("bestmove") {
                if stopped {
                    return Err("cancelled".into());
                }
                let best = best.split_whitespace().next().filter(|m| *m != "(none)");
                let info = last.unwrap_or(Info {
                    score: Score::Cp(0),
                    pv: vec![],
                    depth: 0,
                });
                let score = match (info.score, white_to_move) {
                    (s, true) => s,
                    (Score::Cp(c), false) => Score::Cp(-c),
                    (Score::Mate(m), false) => Score::Mate(-m),
                };
                return Ok(PositionEval {
                    fen: fen.into(),
                    score,
                    best_uci: best.map(String::from),
                    pv: info.pv,
                    depth: info.depth,
                });
            }
            if let Some(info) = parse_info(&line) {
                last = Some(info);
            }
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.send("quit");
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[derive(Debug, PartialEq)]
pub struct Info {
    pub score: Score, // side to move's point of view
    pub pv: Vec<String>,
    pub depth: u8,
}

/// Parses a UCI `info` line with a score. Ignores bound scores and non-first multipv lines.
pub fn parse_info(line: &str) -> Option<Info> {
    let mut words = line.split_whitespace();
    if words.next()? != "info" {
        return None;
    }
    let (mut score, mut pv, mut depth) = (None, Vec::new(), 0);
    while let Some(w) = words.next() {
        match w {
            "depth" => depth = words.next()?.parse().ok()?,
            "multipv" if words.next()? != "1" => return None,
            "score" => {
                let kind = words.next()?;
                let n: i32 = words.next()?.parse().ok()?;
                score = Some(if kind == "mate" {
                    Score::Mate(n)
                } else {
                    Score::Cp(n)
                });
            }
            "lowerbound" | "upperbound" => return None,
            "pv" => {
                pv = words.by_ref().take(10).map(String::from).collect();
                break;
            }
            _ => {}
        }
    }
    Some(Info {
        score: score?,
        pv,
        depth,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cp() {
        let i = parse_info("info depth 16 seldepth 22 multipv 1 score cp 34 nodes 1 nps 1 time 5 pv e2e4 e7e5 g1f3").unwrap();
        assert_eq!(
            i,
            Info {
                score: Score::Cp(34),
                pv: vec!["e2e4".into(), "e7e5".into(), "g1f3".into()],
                depth: 16
            }
        );
    }

    #[test]
    fn parses_mate_and_negative_mate() {
        assert_eq!(
            parse_info("info depth 5 score mate 2 pv d1h5")
                .unwrap()
                .score,
            Score::Mate(2)
        );
        assert_eq!(
            parse_info("info depth 5 score mate -3 pv a2a3")
                .unwrap()
                .score,
            Score::Mate(-3)
        );
    }

    #[test]
    fn ignores_bounds_other_pvs_and_scoreless() {
        assert!(parse_info("info depth 12 score cp 20 lowerbound nodes 9 pv e2e4").is_none());
        assert!(parse_info("info depth 12 score cp 20 upperbound pv e2e4").is_none());
        assert!(parse_info("info depth 12 multipv 2 score cp 5 pv d2d4").is_none());
        assert!(parse_info("info depth 3 currmove e2e4 currmovenumber 1").is_none());
        assert!(parse_info("info string NNUE evaluation using nn-1a298aa575a0.nnue").is_none());
        assert!(parse_info("bestmove (none)").is_none());
    }

    /// Run with: STOCKFISH=path/to/stockfish cargo test -- --ignored
    #[test]
    #[ignore]
    fn real_engine_finds_mate_in_one() {
        let path = std::env::var("STOCKFISH").expect("set STOCKFISH to the binary path");
        let mut e = Engine::spawn(Path::new(&path)).unwrap();
        let no = AtomicBool::new(false);
        // White: Qh5xf7#. Black to move after it is mated.
        let fen = "r1bqkbnr/pppp1ppp/2n5/4p2Q/2B1P3/8/PPPP1PPP/RNB1K1NR w KQkq - 4 4";
        let ev = e.evaluate(fen, 10, &no).unwrap();
        assert_eq!(ev.score, Score::Mate(1));
        assert_eq!(ev.best_uci.as_deref(), Some("h5f7"));
        // Same mate, Black to move: score must still be from White's view.
        let fen_b = "rnb1k1nr/pppp1ppp/8/2b1p3/2B1P2q/2N5/PPPP1PPP/R1BQK1NR b KQkq - 0 1";
        let ev = e.evaluate(fen_b, 10, &no).unwrap();
        assert_eq!(ev.score, Score::Mate(-1));
        assert_eq!(ev.best_uci.as_deref(), Some("h4f2"));
        let mated = "r1bqkb1r/pppp1Qpp/2n2n2/4p3/2B1P3/8/PPPP1PPP/RNB1K1NR b KQkq - 0 4";
        let ev = e.evaluate(mated, 10, &no).unwrap();
        assert_eq!((ev.score, ev.best_uci), (Score::Mate(0), None));
    }
}
