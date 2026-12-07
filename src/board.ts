import { Chessground } from "@lichess-org/chessground";
import type { Api } from "@lichess-org/chessground/api";
import type { DrawShape } from "@lichess-org/chessground/draw";
import type { Key } from "@lichess-org/chessground/types";
import "@lichess-org/chessground/assets/chessground.base.css";
import "@lichess-org/chessground/assets/chessground.brown.css";
import "@lichess-org/chessground/assets/chessground.cburnett.css";
import type { MoveReview } from "./types";

const key = (uci: string, from: number) => uci.slice(from, from + 2) as Key;

export function createBoard(el: HTMLElement, onMove: (uci: string, needsPromotion: boolean) => void) {
  const cg: Api = Chessground(el, {
    movable: { free: false, color: "white", events: { after: (from, to) => onMove(from + to, isPromotion(cg, to)) } },
    animation: { duration: 120 },
    highlight: { lastMove: true, check: true },
  });
  return cg;
}

function isPromotion(cg: Api, to: Key) {
  return cg.state.pieces.get(to)?.role === "pawn" && (to[1] === "8" || to[1] === "1");
}

export function showPosition(
  cg: Api, fen: string, lastUci: string | undefined, dests: Record<string, string[]>,
) {
  const turn = fen.split(" ")[1] === "w" ? "white" : "black";
  cg.set({
    fen,
    turnColor: turn,
    lastMove: lastUci ? [key(lastUci, 0), key(lastUci, 2)] : undefined,
    check: undefined,
    movable: { color: turn, dests: new Map(Object.entries(dests) as [Key, Key[]][]) },
  });
}

/** Green arrow: engine's best move. Red arrow: the played move if it was an inaccuracy or worse. */
export function showArrows(cg: Api, review: MoveReview | undefined, playedUci: string | undefined) {
  const shapes: DrawShape[] = [];
  if (review?.best_uci) shapes.push({ orig: key(review.best_uci, 0), dest: key(review.best_uci, 2), brush: "green" });
  if (review && playedUci && !["Best", "Good"].includes(review.class))
    shapes.push({ orig: key(playedUci, 0), dest: key(playedUci, 2), brush: "red" });
  cg.setAutoShapes(shapes);
}
