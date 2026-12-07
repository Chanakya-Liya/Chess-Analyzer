use std::collections::HashMap;
use std::ops::ControlFlow;

use pgn_reader::{RawTag, Reader, SanPlus, Visitor};
use serde::{Deserialize, Serialize};
use shakmaty::fen::Fen;
use shakmaty::san::San;
use shakmaty::uci::UciMove;
use shakmaty::{CastlingMode, Chess, EnPassantMode, Position};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct GameData {
    pub headers: Vec<(String, String)>,
    pub start_fen: String,
    pub plies: Vec<Ply>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Ply {
    pub san: String,
    pub uci: String,
    pub fen_before: String,
    pub fen_after: String,
    pub white: bool,
}

pub fn fen_of(pos: &Chess) -> String {
    Fen::from_position(pos, EnPassantMode::Legal).to_string()
}

pub fn position(fen: &str) -> Result<Chess, String> {
    let fen: Fen = fen.parse().map_err(|e| format!("Bad FEN: {e}"))?;
    fen.into_position(CastlingMode::Standard)
        .map_err(|e| format!("Illegal position: {e}"))
}

pub fn uci_of(m: shakmaty::Move) -> String {
    UciMove::from_move(m, CastlingMode::Standard).to_string()
}

/// Collects headers and SAN strings of the first game; replay happens in `parse_pgn`.
struct Collector;

impl Visitor for Collector {
    type Tags = Vec<(String, String)>;
    type Movetext = (Vec<(String, String)>, Vec<String>);
    type Output = (Vec<(String, String)>, Vec<String>);

    fn begin_tags(&mut self) -> ControlFlow<Self::Output, Self::Tags> {
        ControlFlow::Continue(Vec::new())
    }

    fn tag(
        &mut self,
        tags: &mut Self::Tags,
        name: &[u8],
        value: RawTag<'_>,
    ) -> ControlFlow<Self::Output> {
        tags.push((
            String::from_utf8_lossy(name).into_owned(),
            value.decode_utf8_lossy().into_owned(),
        ));
        ControlFlow::Continue(())
    }

    fn begin_movetext(&mut self, tags: Self::Tags) -> ControlFlow<Self::Output, Self::Movetext> {
        ControlFlow::Continue((tags, Vec::new()))
    }

    fn san(
        &mut self,
        movetext: &mut Self::Movetext,
        san_plus: SanPlus,
    ) -> ControlFlow<Self::Output> {
        movetext.1.push(san_plus.san.to_string());
        ControlFlow::Continue(())
    }

    fn end_game(&mut self, movetext: Self::Movetext) -> Self::Output {
        movetext
    }
}

pub fn parse_pgn(pgn: &str) -> Result<GameData, String> {
    let (headers, sans) = Reader::new(pgn.as_bytes())
        .read_game(&mut Collector)
        .map_err(|e| format!("Could not read PGN: {e}"))?
        .ok_or("No game found in the PGN text.")?;
    if sans.is_empty() && headers.is_empty() {
        return Err("No game found in the PGN text.".into());
    }

    let header = |k: &str| {
        headers
            .iter()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.as_str())
    };
    if let Some(v) = header("Variant")
        && !v.eq_ignore_ascii_case("standard")
    {
        return Err(format!(
            "Only standard chess is supported (this game is \"{v}\")."
        ));
    }
    let mut pos = match header("FEN") {
        Some(fen) => position(fen)?,
        None => Chess::default(),
    };
    let start_fen = fen_of(&pos);

    let mut plies = Vec::with_capacity(sans.len());
    for san_str in sans {
        let move_no = pos.fullmoves();
        let dots = if pos.turn().is_white() { "." } else { "..." };
        let m = san_str
            .parse::<San>()
            .ok()
            .and_then(|san| san.to_move(&pos).ok())
            .ok_or_else(|| format!("Illegal or unreadable move {move_no}{dots} {san_str}"))?;
        let fen_before = fen_of(&pos);
        let white = pos.turn().is_white();
        let uci = uci_of(m);
        let san = SanPlus::from_move_and_play_unchecked(&mut pos, m).to_string();
        plies.push(Ply {
            san,
            uci,
            fen_before,
            fen_after: fen_of(&pos),
            white,
        });
    }
    Ok(GameData {
        headers,
        start_fen,
        plies,
    })
}

/// Writes the game back as PGN (headers and moves only), so `parse_pgn` can read it again.
pub fn to_pgn(game: &GameData) -> String {
    let mut out = String::new();
    let mut headers = game.headers.clone();
    if game.start_fen != fen_of(&Chess::default()) && !headers.iter().any(|(k, _)| k == "FEN") {
        headers.push(("SetUp".into(), "1".into()));
        headers.push(("FEN".into(), game.start_fen.clone()));
    }
    for (k, v) in &headers {
        let v = v.replace('\\', "\\\\").replace('"', "\\\"");
        out += &format!("[{k} \"{v}\"]\n");
    }
    out.push('\n');
    for (i, p) in game.plies.iter().enumerate() {
        let n = p.fen_before.split(' ').nth(5).unwrap_or("1");
        if p.white {
            out += &format!("{n}. ");
        } else if i == 0 {
            out += &format!("{n}... ");
        }
        out += &p.san;
        out.push(' ');
    }
    let result = headers
        .iter()
        .find(|(k, _)| k == "Result")
        .map_or("*", |(_, v)| v.as_str());
    out + result + "\n"
}

/// from-square -> to-squares, the shape chessground's `movable.dests` wants.
pub fn legal_dests(fen: &str) -> Result<HashMap<String, Vec<String>>, String> {
    let pos = position(fen)?;
    let mut dests: HashMap<String, Vec<String>> = HashMap::new();
    for m in pos.legal_moves() {
        let uci = uci_of(m);
        let to = dests.entry(uci[..2].to_string()).or_default();
        if !to.iter().any(|t| t == &uci[2..4]) {
            to.push(uci[2..4].to_string());
        }
    }
    Ok(dests)
}

pub fn play_move(fen: &str, uci: &str) -> Result<Ply, String> {
    let mut pos = position(fen)?;
    let m = uci
        .parse::<UciMove>()
        .ok()
        .and_then(|u| u.to_move(&pos).ok())
        .ok_or_else(|| format!("Illegal move {uci}"))?;
    let white = pos.turn().is_white();
    let uci = uci_of(m);
    let san = SanPlus::from_move_and_play_unchecked(&mut pos, m).to_string();
    Ok(Ply {
        san,
        uci,
        fen_before: fen.to_string(),
        fen_after: fen_of(&pos),
        white,
    })
}

/// SAN of a UCI move in a position, or None if it is not legal there.
pub fn san_of(fen: &str, uci: &str) -> Option<String> {
    let pos = position(fen).ok()?;
    let m = uci.parse::<UciMove>().ok()?.to_move(&pos).ok()?;
    Some(SanPlus::from_move(pos, m).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> String {
        std::fs::read_to_string(format!("tests/fixtures/{name}")).unwrap()
    }

    #[test]
    fn chesscom_game_with_clocks() {
        let g = parse_pgn(&fixture("chesscom.pgn")).unwrap();
        let sans: Vec<_> = g.plies.iter().map(|p| p.san.as_str()).collect();
        assert_eq!(sans, ["e4", "e5", "Qh5", "Nc6", "Bc4", "Nf6", "Qxf7#"]);
        assert!(
            g.headers
                .iter()
                .any(|(k, v)| k == "Link" && v.ends_with("/1"))
        );
        assert_eq!(g.plies[0].uci, "e2e4");
        assert!(g.plies[0].white && !g.plies[1].white);
        assert_eq!(g.plies[1].fen_before, g.plies[0].fen_after);
        assert!(legal_dests(&g.plies[6].fen_after).unwrap().is_empty()); // checkmate
    }

    #[test]
    fn game_from_fen_setup() {
        let g = parse_pgn(&fixture("from_fen.pgn")).unwrap();
        assert_eq!(g.start_fen, "7k/4P3/6K1/8/8/8/8/8 w - - 0 1");
        assert_eq!(g.plies[0].san, "e8=Q#");
        assert_eq!(g.plies[0].uci, "e7e8q");
    }

    #[test]
    fn en_passant_promotion_castling() {
        let g = parse_pgn(&fixture("promo_ep.pgn")).unwrap();
        assert_eq!(g.plies.len(), 15);
        assert_eq!(g.plies[4].uci, "e5d6"); // en passant
        assert_eq!(g.plies[8].uci, "c7d8n"); // promotion
        assert_eq!(g.plies[14].uci, "e1g1"); // castling
    }

    #[test]
    fn malformed_pgn_names_the_move() {
        let err = parse_pgn(&fixture("bad.pgn")).unwrap_err();
        assert!(err.contains("2. Nf6"), "{err}");
        assert!(parse_pgn("this is not a pgn").is_err());
        assert!(parse_pgn("").is_err());
    }

    #[test]
    fn takes_first_game_only() {
        let g = parse_pgn(&fixture("two_games.pgn")).unwrap();
        assert_eq!(g.plies.len(), 2);
    }

    #[test]
    fn rejects_variants() {
        assert!(parse_pgn("[Variant \"Atomic\"]\n\n1. e4 *").is_err());
    }

    #[test]
    fn manual_play() {
        let start = fen_of(&Chess::default());
        let dests = legal_dests(&start).unwrap();
        assert_eq!(dests["e2"].len(), 2);
        assert_eq!(dests.len(), 10);
        let p = play_move(&start, "e2e4").unwrap();
        assert_eq!(p.san, "e4");
        assert!(play_move(&start, "e2e5").is_err());
        assert!(play_move("garbage", "e2e4").is_err());
        assert_eq!(san_of(&start, "g1f3").as_deref(), Some("Nf3"));
    }
}
