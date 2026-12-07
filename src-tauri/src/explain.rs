//! Rule-based explanations. Every tactical fact is confirmed by the engine's line:
//! if a detector is not sure, it says nothing.

use serde::{Deserialize, Serialize};
use shakmaty::uci::UciMove;
use shakmaty::{
    Bitboard, CastlingSide, Chess, Color, File, Move, Piece, Position, Role, Square, attacks,
};

use crate::analysis::{MoveClass, mate_for};
use crate::engine::{PositionEval, Score};
use crate::game::{self, Ply};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind")]
pub enum Fact {
    AllowsMate {
        in_moves: i32,
    },
    MissedMate {
        in_moves: i32,
        best_san: String,
    },
    HangsPiece {
        piece: String,
        square: String,
        by: String,
        free: bool,
    },
    MissedCapture {
        piece: String,
        square: String,
        best_san: String,
    },
    AllowsFork {
        san: String,
        targets: Vec<String>,
    },
    MissedFork {
        best_san: String,
        targets: Vec<String>,
    },
    AllowsPin {
        san: String,
        pinned: String,
        square: String,
        behind: String,
    },
    MissedPin {
        best_san: String,
        pinned: String,
        behind: String,
    },
    MaterialSwing {
        pawns: i32,
    },
    LostCastling,
    WeakenedKing,
    BetterMove {
        best_san: String,
    },
}

/// Plies of a PV played before counting material. The line runs on while captures continue.
const LINE_PLIES: usize = 6;
/// Material (in pawns) a line must win before a tactic is named.
const TACTIC_GAIN: i32 = 2;
/// An eval drop (centipawns, mover's view) big enough to confirm a fork, pin or hanging piece
/// that starts the engine's line, even when the material only changes hands beyond the line we count.
const BIG_DROP: i32 = 200;

/// Centipawns from the given side's view, mates clamped.
fn cp_for(score: Score, white: bool) -> i32 {
    let cp = match score {
        Score::Cp(c) => c.clamp(-1500, 1500),
        Score::Mate(n) if n > 0 => 1500,
        Score::Mate(n) if n < 0 => -1500,
        Score::Mate(_) => 0,
    };
    if white { cp } else { -cp }
}

fn value(r: Role) -> i32 {
    match r {
        Role::Pawn => 1,
        Role::Knight | Role::Bishop => 3,
        Role::Rook => 5,
        Role::Queen => 9,
        Role::King => 0,
    }
}

fn name(r: Role) -> &'static str {
    match r {
        Role::Pawn => "pawn",
        Role::Knight => "knight",
        Role::Bishop => "bishop",
        Role::Rook => "rook",
        Role::Queen => "queen",
        Role::King => "king",
    }
}

/// Own material minus the opponent's, in pawns.
fn balance(pos: &Chess, me: Color) -> i32 {
    let b = pos.board();
    Role::ALL
        .iter()
        .map(|&role| {
            let n = |color| b.by_piece(Piece { color, role }).count() as i32;
            value(role) * (n(me) - n(!me))
        })
        .sum()
}

fn parse(pos: &Chess, uci: &str) -> Option<Move> {
    uci.parse::<UciMove>().ok()?.to_move(pos).ok()
}

fn after(pos: &Chess, m: Move) -> Chess {
    let mut p = pos.clone();
    p.play_unchecked(m);
    p
}

/// Plays the PV up to LINE_PLIES, then on while the next move is a capture, so we don't stop mid-trade.
fn play_line(pos: &Chess, pv: &[String]) -> Chess {
    let mut p = pos.clone();
    for (i, u) in pv.iter().enumerate() {
        let Some(m) = parse(&p, u) else { break };
        if i >= LINE_PLIES && !m.is_capture() {
            break;
        }
        p.play_unchecked(m);
    }
    p
}

fn san(pos: &Chess, m: Move) -> String {
    shakmaty::san::SanPlus::from_move(pos.clone(), m).to_string()
}

/// Enemy pieces worth 3+ (or the king) that the moved piece attacks after `m`, if there are two or more.
fn fork_targets(pos: &Chess, m: Move) -> Option<Vec<String>> {
    if m.is_castle() {
        return None;
    }
    let me = pos.turn();
    let p = after(pos, m);
    let b = p.board();
    let piece = Piece {
        color: me,
        role: m.promotion().unwrap_or(m.role()),
    };
    let mut targets: Vec<(Role, Square)> = (attacks::attacks(m.to(), piece, b.occupied())
        & b.by_color(!me))
    .into_iter()
    .filter_map(|sq| Some((b.role_at(sq)?, sq)))
    .filter(|&(r, _)| r == Role::King || value(r) >= 3)
    .collect();
    if targets.len() < 2 {
        return None;
    }
    targets.sort_by_key(|&(r, _)| std::cmp::Reverse(if r == Role::King { 99 } else { value(r) }));
    Some(
        targets
            .iter()
            .map(|&(r, sq)| format!("{} on {sq}", name(r)))
            .collect(),
    )
}

/// (pinned role, its square, role behind it) if the slider moved by `m` pins an enemy piece to its king or queen.
fn pin(pos: &Chess, m: Move) -> Option<(Role, Square, Role)> {
    let role = m.promotion().unwrap_or(m.role());
    if m.is_castle() || !matches!(role, Role::Bishop | Role::Rook | Role::Queen) {
        return None;
    }
    let (me, s) = (pos.turn(), m.to());
    let p = after(pos, m);
    let b = p.board();
    let reach = attacks::attacks(s, Piece { color: me, role }, Bitboard::EMPTY);
    for behind in [Role::King, Role::Queen] {
        for t in b.by_piece(Piece {
            color: !me,
            role: behind,
        }) {
            if !reach.contains(t) {
                continue;
            }
            let Some(x) = (attacks::between(s, t) & b.occupied()).single_square() else {
                continue;
            };
            let Some(xp) = b.piece_at(x) else { continue };
            if xp.color != me
                && xp.role != Role::King
                && (behind == Role::King || xp.role != Role::Queen)
            {
                return Some((xp.role, x, behind));
            }
        }
    }
    None
}

fn lost_castling(before: &Chess, after: &Chess, me: Color) -> bool {
    [CastlingSide::KingSide, CastlingSide::QueenSide]
        .iter()
        .any(|&side| before.castles().has(me, side) && !after.castles().has(me, side))
}

/// A pawn on the king's wing pushed (not a capture) while the king sits on its back rank on that wing.
fn weakened_king(pos: &Chess, m: Move, me: Color) -> bool {
    let (Some(king), Some(from)) = (pos.board().king_of(me), m.from()) else {
        return false;
    };
    let wing = |f: File| {
        if f >= File::F {
            1
        } else if f <= File::C {
            -1
        } else {
            0
        }
    };
    m.role() == Role::Pawn
        && !m.is_capture()
        && king.rank() == me.backrank()
        && wing(king.file()) != 0
        && wing(king.file()) == wing(from.file())
}

/// Facts for one ply plus the text shown to the player.
pub fn explain(
    ply: &Ply,
    before: &PositionEval,
    after_eval: &PositionEval,
    class: MoveClass,
) -> (Vec<Fact>, String) {
    if after_eval.score == Score::Mate(0) {
        return (vec![], "Checkmate! Well done.".into());
    }
    let (Ok(pos), Ok(pos_after)) = (
        game::position(&ply.fen_before),
        game::position(&ply.fen_after),
    ) else {
        return (vec![], String::new());
    };
    let Some(played) = parse(&pos, &ply.uci) else {
        return (vec![], String::new());
    };
    let me = pos.turn();
    let best_san = before
        .best_uci
        .as_deref()
        .and_then(|u| game::san_of(&ply.fen_before, u));
    let better = |facts: &mut Vec<Fact>| {
        if let Some(b) = &best_san {
            facts.push(Fact::BetterMove {
                best_san: b.clone(),
            });
        }
    };

    match class {
        MoveClass::Best => {
            let text = if pos.legal_moves().len() == 1 {
                "This was your only legal move."
            } else if before.best_uci.as_deref() == Some(ply.uci.as_str()) {
                "Good move. This was the engine's top choice."
            } else {
                "Good move. It is about as strong as the engine's top choice."
            };
            return (vec![], text.into());
        }
        MoveClass::Good => {
            let mut facts = vec![];
            better(&mut facts);
            let text = match &best_san {
                Some(b) => format!("Good move. {b} was a little stronger."),
                None => "Good move.".into(),
            };
            return (facts, text);
        }
        _ => {}
    }

    // Material over each line, measured from before the played move, in the mover's favour.
    let start = balance(&pos, me);
    let best_net = balance(&play_line(&pos, &before.pv), me) - start;
    let played_net = balance(&play_line(&pos_after, &after_eval.pv), me) - start;
    let swing = best_net - played_net;
    let best_first = before.pv.first().and_then(|u| parse(&pos, u));
    let reply = after_eval.pv.first().and_then(|u| parse(&pos_after, u));
    let drop = cp_for(before.score, me.is_white()) - cp_for(after_eval.score, me.is_white());
    let missed_material = swing >= TACTIC_GAIN && best_net >= TACTIC_GAIN;
    let allowed = swing >= TACTIC_GAIN && played_net <= -TACTIC_GAIN || drop >= BIG_DROP;
    let missed = missed_material || drop >= BIG_DROP;

    let mut facts = vec![];
    if let Score::Mate(n) = after_eval.score
        && n != 0
        && (n > 0) != me.is_white()
    {
        facts.push(Fact::AllowsMate { in_moves: n.abs() });
    }
    if let (Score::Mate(n), Some(b)) = (before.score, &best_san)
        && mate_for(before.score, me.is_white())
        && !mate_for(after_eval.score, me.is_white())
    {
        facts.push(Fact::MissedMate {
            in_moves: n.abs(),
            best_san: b.clone(),
        });
    }
    if let Some(m) = reply
        && let Some(victim) = m.capture()
        && victim != Role::Pawn
        && allowed
    {
        let p = after(&pos_after, m);
        let defended = p.board().attacks_to(m.to(), me, p.board().occupied()).any();
        if !defended || value(victim) - value(m.role()) >= TACTIC_GAIN {
            facts.push(Fact::HangsPiece {
                piece: name(victim).into(),
                square: m.to().to_string(),
                by: name(m.role()).into(),
                free: !defended,
            });
        }
    }
    if let (Some(m), Some(b)) = (best_first, &best_san)
        && let Some(victim) = m.capture()
        && missed_material
    {
        facts.push(Fact::MissedCapture {
            piece: name(victim).into(),
            square: m.to().to_string(),
            best_san: b.clone(),
        });
    }
    if let Some(m) = reply
        && allowed
        && let Some(targets) = fork_targets(&pos_after, m)
    {
        facts.push(Fact::AllowsFork {
            san: san(&pos_after, m),
            targets,
        });
    }
    if let (Some(m), Some(b)) = (best_first, &best_san)
        && missed
        && let Some(targets) = fork_targets(&pos, m)
    {
        facts.push(Fact::MissedFork {
            best_san: b.clone(),
            targets,
        });
    }
    if let Some(m) = reply
        && allowed
        && let Some((pinned, sq, behind)) = pin(&pos_after, m)
    {
        facts.push(Fact::AllowsPin {
            san: san(&pos_after, m),
            pinned: name(pinned).into(),
            square: sq.to_string(),
            behind: name(behind).into(),
        });
    }
    if let (Some(m), Some(b)) = (best_first, &best_san)
        && missed
        && let Some((pinned, _, behind)) = pin(&pos, m)
    {
        facts.push(Fact::MissedPin {
            best_san: b.clone(),
            pinned: name(pinned).into(),
            behind: name(behind).into(),
        });
    }
    let serious = matches!(
        class,
        MoveClass::Mistake | MoveClass::Blunder | MoveClass::MissedWin
    );
    // Only when the material roughly explains the eval drop; otherwise the count would understate it.
    let tactic_found = !facts.is_empty();
    if !tactic_found && serious && swing >= 1 && swing * 200 >= drop {
        facts.push(Fact::MaterialSwing { pawns: swing });
    }
    let unexplained = serious && facts.is_empty();
    if !played.is_castle() && !played.is_capture() && lost_castling(&pos, &pos_after, me) {
        facts.push(Fact::LostCastling);
    }
    if weakened_king(&pos, played, me) {
        facts.push(Fact::WeakenedKing);
    }
    facts.truncate(2);
    let names_best = facts.iter().any(|f| {
        matches!(
            f,
            Fact::MissedMate { .. }
                | Fact::MissedCapture { .. }
                | Fact::MissedFork { .. }
                | Fact::MissedPin { .. }
        )
    });
    if !names_best {
        better(&mut facts);
    }

    let mut text: Vec<String> = facts.iter().map(sentence).collect();
    if unexplained {
        text.push("Your opponent has a strong reply here. Press \"Show opponent's best reply\" to see it.".into());
    }
    (facts, text.join(" "))
}

fn sentence(f: &Fact) -> String {
    let list = |whose: &str, t: &[String]| {
        t.iter()
            .map(|x| format!("{whose} {x}"))
            .collect::<Vec<_>>()
            .join(" and ")
    };
    match f {
        Fact::AllowsMate { in_moves: 1 } => {
            "This lets your opponent checkmate you on the next move.".into()
        }
        Fact::AllowsMate { in_moves } => {
            format!("This lets your opponent force checkmate in {in_moves} moves.")
        }
        Fact::MissedMate { in_moves: 1, best_san } => {
            format!("You had checkmate in one with {best_san}!")
        }
        Fact::MissedMate { in_moves, best_san } => {
            format!("You had a forced checkmate in {in_moves} moves! It starts with {best_san}.")
        }
        Fact::HangsPiece {
            piece,
            square,
            free: true,
            ..
        } => format!(
            "Your {piece} on {square} is left unprotected. Your opponent can take it for free."
        ),
        Fact::HangsPiece {
            piece, square, by, ..
        } => format!(
            "Your {piece} on {square} can be taken by a {by}, and you lose material in the trade."
        ),
        Fact::MissedCapture {
            piece,
            square,
            best_san,
        } => format!("You could have won material with {best_san}, taking the {piece} on {square}."),
        Fact::AllowsFork { san, targets } => format!(
            "This lets your opponent play {san}, attacking {} at the same time (a fork).",
            list("your", targets)
        ),
        Fact::MissedFork { best_san, targets } => format!(
            "{best_san} would have attacked {} at the same time (a fork) and won material.",
            list("their", targets)
        ),
        Fact::AllowsPin {
            san,
            pinned,
            square,
            behind,
        } if behind == "king" => format!(
            "This lets your opponent play {san}, pinning your {pinned} on {square} to your king. It can't move out of the way, so it can be won."
        ),
        Fact::AllowsPin {
            san,
            pinned,
            square,
            behind,
        } => format!(
            "This lets your opponent play {san}, pinning your {pinned} on {square} to your {behind}. If the {pinned} moves, your {behind} can be taken."
        ),
        Fact::MissedPin {
            best_san,
            pinned,
            behind,
        } => format!("{best_san} would have pinned their {pinned} to their {behind} and won material."),
        Fact::MaterialSwing { pawns: 1 } => {
            "Compared to the best move, this loses about a pawn's worth of material.".into()
        }
        Fact::MaterialSwing { pawns } => {
            format!("Compared to the best move, this loses about {pawns} pawns' worth of material.")
        }
        Fact::LostCastling => {
            "This move takes away your chance to castle, which is the usual way to keep your king safe.".into()
        }
        Fact::WeakenedKing => {
            "Pushing a pawn in front of your king opens it up and makes it easier to attack.".into()
        }
        Fact::BetterMove { best_san } => format!("A stronger move was {best_san}."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use MoveClass::*;

    fn ev(score: Score, pv: &[&str]) -> PositionEval {
        PositionEval {
            fen: String::new(),
            score,
            best_uci: pv.first().map(|s| s.to_string()),
            pv: pv.iter().map(|s| s.to_string()).collect(),
            depth: 16,
        }
    }

    /// Facts for `uci` played in `fen`, given the best line before and the opponent's line after.
    fn facts(
        fen: &str,
        uci: &str,
        before: PositionEval,
        after: PositionEval,
        c: MoveClass,
    ) -> Vec<Fact> {
        let ply = game::play_move(fen, uci).unwrap();
        let (f, text) = explain(&ply, &before, &after, c);
        assert!(!text.is_empty());
        f
    }

    fn has(f: &[Fact], kind: fn(&Fact) -> bool) -> bool {
        f.iter().any(kind)
    }

    #[test]
    fn hangs_piece() {
        let f = facts(
            "1r2k3/8/8/8/8/8/3N4/4K3 w - - 0 1",
            "d2b3",
            ev(Score::Cp(0), &["e1e2", "e8e7"]),
            ev(Score::Cp(-500), &["b8b3", "e1d2"]),
            Blunder,
        );
        assert_eq!(
            f[0],
            Fact::HangsPiece {
                piece: "knight".into(),
                square: "b3".into(),
                by: "rook".into(),
                free: true
            }
        );
        // Defended by the a2 pawn: taking it loses the rook, so nothing hangs.
        let f = facts(
            "1r2k3/8/8/8/8/8/P2N4/4K3 w - - 0 1",
            "d2b3",
            ev(Score::Cp(0), &["e1e2", "e8e7"]),
            ev(Score::Cp(-100), &["b8b3", "a2b3"]),
            Inaccuracy,
        );
        assert!(!has(&f, |x| matches!(x, Fact::HangsPiece { .. })), "{f:?}");
    }

    #[test]
    fn missed_capture() {
        let fen = "4k3/8/8/3n4/8/8/8/3RK3 w - - 0 1";
        let f = facts(
            fen,
            "e1e2",
            ev(Score::Cp(300), &["d1d5", "e8e7"]),
            ev(Score::Cp(0), &["d5f4", "e2e3"]),
            Mistake,
        );
        assert_eq!(
            f[0],
            Fact::MissedCapture {
                piece: "knight".into(),
                square: "d5".into(),
                best_san: "Rxd5".into()
            }
        );
        // Knight defended by e6: Rxd5 exd5 loses the exchange, so no missed capture.
        let fen = "4k3/8/4p3/3n4/8/8/8/3RK3 w - - 0 1";
        let f = facts(
            fen,
            "e1e2",
            ev(Score::Cp(100), &["d1d5", "e6d5"]),
            ev(Score::Cp(-100), &["d5f4", "e2e3"]),
            Inaccuracy,
        );
        assert!(
            !has(&f, |x| matches!(x, Fact::MissedCapture { .. })),
            "{f:?}"
        );
    }

    #[test]
    fn allows_fork() {
        let fen = "4k3/8/8/8/1n6/8/8/R2QK3 w - - 0 1";
        let f = facts(
            fen,
            "d1g4",
            ev(Score::Cp(800), &["d1d2", "b4c6"]),
            ev(Score::Cp(200), &["b4c2", "e1d2", "c2a1"]),
            MissedWin,
        );
        assert!(
            f.contains(&Fact::AllowsFork {
                san: "Nc2+".into(),
                targets: vec!["king on e1".into(), "rook on a1".into()]
            }),
            "{f:?}"
        );
        // Same move, but the line wins nothing: no fork is claimed.
        let f = facts(
            fen,
            "d1g4",
            ev(Score::Cp(800), &["d1d2", "b4c6"]),
            ev(Score::Cp(650), &["b4c2", "e1d2"]),
            Inaccuracy,
        );
        assert!(!has(&f, |x| matches!(x, Fact::AllowsFork { .. })), "{f:?}");
    }

    /// Real game, 12...Bg4: Stockfish's line only wins material after 6+ plies, but the eval swing confirms the fork.
    #[test]
    fn allows_fork_confirmed_by_eval() {
        let fen = "r1bqkr2/ppp2pQp/8/3N2n1/8/8/PPP3PP/2KR1B1R b q - 3 12";
        let f = facts(
            fen,
            "c8g4",
            ev(Score::Cp(-496), &["c8d7", "h2h4", "g5e6"]),
            ev(
                Score::Cp(531),
                &["d5c7", "d8c7", "f1b5", "g4d7", "d1d7", "c7d7"],
            ),
            MissedWin,
        );
        assert_eq!(
            f[0],
            Fact::AllowsFork {
                san: "Nxc7+".into(),
                targets: vec!["king on e8".into(), "rook on a8".into()]
            }
        );
    }

    #[test]
    fn missed_fork() {
        let fen = "r3k3/8/8/1N6/8/8/8/4K3 w - - 0 1";
        let f = facts(
            fen,
            "e1e2",
            ev(Score::Cp(500), &["b5c7", "e8d8", "c7a8"]),
            ev(Score::Cp(0), &["a8a2", "b5c3"]),
            MissedWin,
        );
        assert_eq!(
            f[0],
            Fact::MissedFork {
                best_san: "Nc7+".into(),
                targets: vec!["king on e8".into(), "rook on a8".into()]
            }
        );
        // A knight attacking only one piece is not a fork.
        let fen = "4k3/r7/8/1N6/8/8/8/4K3 w - - 0 1";
        let m = parse(&game::position(fen).unwrap(), "b5c7").unwrap();
        assert!(fork_targets(&game::position(fen).unwrap(), m).is_none());
    }

    #[test]
    fn allows_pin() {
        let fen = "4kb2/8/8/3p4/8/2N5/P6P/4K3 w - - 0 1";
        let f = facts(
            fen,
            "h2h3",
            ev(Score::Cp(0), &["a2a3", "e8e7"]),
            ev(Score::Cp(-300), &["f8b4", "h3h4", "d5d4", "h4h5", "d4c3"]),
            Mistake,
        );
        assert_eq!(
            f[0],
            Fact::AllowsPin {
                san: "Bb4".into(),
                pinned: "knight".into(),
                square: "c3".into(),
                behind: "king".into()
            }
        );
        // A rook behind the knight is not a pin to king or queen.
        let pos = game::position("4k3/4p3/3b4/3p4/8/2N5/P6P/4R1K1 b - - 0 1").unwrap();
        assert_eq!(pin(&pos, parse(&pos, "d6b4").unwrap()), None);
    }

    #[test]
    fn mates() {
        // 1.f3 e5 2.g4?? Qh4#
        let fen = "rnbqkbnr/pppp1ppp/8/4p3/8/5P2/PPPPP1PP/RNBQKBNR w KQkq - 0 2";
        let f = facts(
            fen,
            "g2g4",
            ev(Score::Cp(-50), &["e2e4"]),
            ev(Score::Mate(-1), &["d8h4"]),
            Blunder,
        );
        assert_eq!(f[0], Fact::AllowsMate { in_moves: 1 });
        // Scholar's mate missed.
        let fen = "r1bqkb1r/pppp1ppp/2n2n2/4p2Q/2B1P3/8/PPPP1PPP/RNB1K1NR w KQkq - 4 4";
        let f = facts(
            fen,
            "d2d3",
            ev(Score::Mate(1), &["h5f7"]),
            ev(Score::Cp(-100), &["f6h5"]),
            MissedWin,
        );
        assert_eq!(
            f[0],
            Fact::MissedMate {
                in_moves: 1,
                best_san: "Qxf7#".into()
            }
        );
        assert!(!has(&f, |x| matches!(x, Fact::BetterMove { .. })));
        // No mate either way: no mate facts.
        let f = facts(
            fen,
            "d2d3",
            ev(Score::Cp(300), &["h5e5"]),
            ev(Score::Cp(-100), &["f6h5"]),
            MissedWin,
        );
        assert!(!has(&f, |x| matches!(
            x,
            Fact::AllowsMate { .. } | Fact::MissedMate { .. }
        )));
    }

    #[test]
    fn castling_and_king_safety() {
        let fen = "r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1";
        let f = facts(
            fen,
            "e1e2",
            ev(Score::Cp(0), &["e1g1"]),
            ev(Score::Cp(-150), &[]),
            Inaccuracy,
        );
        assert!(f.contains(&Fact::LostCastling), "{f:?}");
        let f = facts(
            fen,
            "e1g1",
            ev(Score::Cp(0), &["e1e2"]),
            ev(Score::Cp(-150), &[]),
            Inaccuracy,
        );
        assert!(!f.contains(&Fact::LostCastling), "{f:?}");

        let fen = "4k3/8/8/8/8/8/5PPP/6K1 w - - 0 1";
        let f = facts(
            fen,
            "g2g4",
            ev(Score::Cp(0), &["g1f1"]),
            ev(Score::Cp(-150), &[]),
            Inaccuracy,
        );
        assert!(f.contains(&Fact::WeakenedKing), "{f:?}");
        let fen = "4k3/8/8/8/8/8/5PPP/4K3 w - - 0 1";
        let f = facts(
            fen,
            "g2g4",
            ev(Score::Cp(0), &["e1f1"]),
            ev(Score::Cp(-150), &[]),
            Inaccuracy,
        );
        assert!(!f.contains(&Fact::WeakenedKing), "{f:?}");
    }

    #[test]
    fn good_and_best_lines() {
        let fen = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";
        let ply = game::play_move(fen, "e2e4").unwrap();
        let (f, t) = explain(
            &ply,
            &ev(Score::Cp(30), &["e2e4"]),
            &ev(Score::Cp(30), &[]),
            Best,
        );
        assert!(f.is_empty() && t.contains("top choice"));
        let ply = game::play_move(fen, "a2a3").unwrap();
        let (f, t) = explain(
            &ply,
            &ev(Score::Cp(30), &["e2e4"]),
            &ev(Score::Cp(0), &[]),
            Good,
        );
        assert_eq!(
            f,
            vec![Fact::BetterMove {
                best_san: "e4".into()
            }]
        );
        assert!(t.contains("e4 was a little stronger"));
    }

    /// Detectors must not panic on odd positions or junk lines.
    #[test]
    fn edge_positions() {
        let junk = ["zzzz", "a1a1", "e2e4"];
        let cases = [
            // delivering mate
            (
                "r1bqkb1r/pppp1ppp/2n2n2/4p2Q/2B1P3/8/PPPP1PPP/RNB1K1NR w KQkq - 4 4",
                "h5f7",
                Score::Mate(0),
            ),
            // stalemating
            ("7k/8/6Q1/8/8/8/8/K7 w - - 0 1", "g6f7", Score::Cp(0)),
            // promotion
            ("8/P6k/8/8/8/8/8/K7 w - - 0 1", "a7a8n", Score::Cp(0)),
            // en passant
            ("4k3/8/8/3pP3/8/8/8/4K3 w - d6 0 1", "e5d6", Score::Cp(0)),
        ];
        for (fen, uci, after) in cases {
            let ply = game::play_move(fen, uci).unwrap();
            for c in [Best, Good, Inaccuracy, Mistake, Blunder, MissedWin] {
                explain(&ply, &ev(Score::Cp(900), &junk), &ev(after, &junk), c);
                explain(&ply, &ev(Score::Mate(3), &[]), &ev(Score::Mate(-2), &[]), c);
            }
        }
    }
}
