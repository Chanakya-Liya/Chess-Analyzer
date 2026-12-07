import * as api from "./api";
import { createBoard, showArrows, showPosition } from "./board";
import { renderEvalBar } from "./evalbar";
import { renderGraph } from "./graph";
import { BADGE, renderMoveList } from "./movelist";
import type { GameData, MoveReview, PositionEval } from "./types";
import "./style.css";

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as unknown as T;
const START = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";

// App state: plain variables. `cur` is the shown position: 0 = start, k = after ply k-1.
let game: GameData = { headers: [], start_fen: START, plies: [] };
let cur = 0;
let evals: (PositionEval | undefined)[] = [];
let reviews: (MoveReview | undefined)[] = [];
let analyzing = false;
let pendingPromo: string | null = null;
let renderToken = 0;

const board = createBoard($("board"), (uci, promo) => {
  if (!promo) return void playManual(uci);
  pendingPromo = uci;
  $("promo").hidden = false;
});

const fenAt = (pos: number) => (pos === 0 ? game.start_fen : game.plies[pos - 1].fen_after);
const say = (text: string, error = false) => {
  $("msg").textContent = text;
  $("msg").className = error ? "error" : "";
};

async function render() {
  const token = ++renderToken;
  const fen = fenAt(cur);
  const played = cur > 0 ? game.plies[cur - 1] : undefined;
  showPosition(board, fen, played?.uci, {});
  api.legalDests(fen).then((d) => token === renderToken && showPosition(board, fen, played?.uci, d)).catch((e) => say(String(e), true));
  const review = cur > 0 ? reviews[cur - 1] : undefined;
  showArrows(board, review, played?.uci);
  renderMoveList($("moves"), game, reviews, cur);
  renderGraph($("graph") as unknown as SVGSVGElement, evals, reviews, cur, goto);
  renderCoach(review);
  renderEvalBar($("evalbar"), evals[cur]);
  $("players").textContent = ["White", "Black"].map((c) => game.headers.find(([k]) => k === c)?.[1]).filter(Boolean).join(" vs ");
  if (!evals[cur] && !analyzing) {
    // Live eval for manual play and unanalyzed games.
    api.evalPosition(fen).then((e) => token === renderToken && renderEvalBar($("evalbar"), e)).catch(() => {});
  }
}

function renderCoach(r: MoveReview | undefined) {
  if (!r) return void ($("coach").textContent = cur === 0 ? "" : "Press Analyze to review this game.");
  const b = BADGE[r.class];
  const best = r.class === "Best" ? "" : r.best_san ? ` The engine preferred ${r.best_san}.` : "";
  $("coach").innerHTML = `<span class="badge ${b.css}">${b.sym}</span> <b>${r.played_san}</b> is ${b.phrase}.${best} ` +
    `Your winning chances went from ${r.win_before.toFixed(0)}% to ${r.win_after.toFixed(0)}%.`;
}

function goto(pos: number) {
  cur = Math.max(0, Math.min(game.plies.length, pos));
  render();
}

function resetAnalysis() {
  evals = [];
  reviews = [];
}

async function playManual(uci: string) {
  try {
    const ply = await api.playMove(fenAt(cur), uci);
    game = { ...game, plies: [...game.plies.slice(0, cur), ply] }; // no variations: truncate here
    resetAnalysis();
    cur = game.plies.length;
  } catch (e) {
    say(String(e), true);
  }
  render();
}

async function loadPgn() {
  try {
    game = await api.parsePgn($<HTMLTextAreaElement>("pgn").value);
    resetAnalysis();
    cur = 0;
    say(`Loaded ${game.plies.length} moves.`);
  } catch (e) {
    say(String(e), true);
  }
  render();
}

function setAnalyzing(on: boolean) {
  analyzing = on;
  $("analyze").hidden = on;
  $("cancel").hidden = !on;
  $("progress").hidden = !on;
}

async function analyze() {
  if (!game.plies.length) return say("Load a PGN or play some moves first.", true);
  resetAnalysis();
  setAnalyzing(true);
  say("");
  await api.analyzeGame(game, Number($<HTMLSelectElement>("depth").value));
  render();
}

function nextMistake() {
  const side = $<HTMLSelectElement>("side").value;
  const bad = ["Mistake", "Blunder", "MissedWin"];
  for (let i = cur; i < game.plies.length; i++) {
    const r = reviews[i];
    if (r && bad.includes(r.class) && (!side || (side === "w") === game.plies[i].white)) return goto(i + 1);
  }
  say("No more mistakes found after this move.");
}

// Wiring
const progress = $<HTMLProgressElement>("progress");
api.onProgress((p) => {
  evals[p.index] = p.eval;
  if (p.review) reviews[p.review.ply] = p.review;
  progress.max = p.total;
  progress.value = p.index + 1;
  render();
});
api.onEnd("analysis-done", () => { setAnalyzing(false); say("Analysis finished."); });
api.onEnd("analysis-cancelled", () => { setAnalyzing(false); say("Analysis cancelled."); });
api.onEnd("analysis-error", (m) => { setAnalyzing(false); say(m, true); });

$("analyze").onclick = analyze;
$("cancel").onclick = () => api.cancelAnalysis();
$("load").onclick = loadPgn;
$("nextmistake").onclick = nextMistake;
$("first").onclick = () => goto(0);
$("prev").onclick = () => goto(cur - 1);
$("next").onclick = () => goto(cur + 1);
$("last").onclick = () => goto(game.plies.length);
$("flip").onclick = () => board.toggleOrientation();
$("newboard").onclick = () => {
  game = { headers: [], start_fen: START, plies: [] };
  resetAnalysis();
  cur = 0;
  say("");
  render();
};
$("moves").onclick = (e) => {
  const pos = (e.target as HTMLElement).closest<HTMLElement>("[data-pos]")?.dataset.pos;
  if (pos) goto(Number(pos));
};
$("promo").onclick = (e) => {
  const p = (e.target as HTMLElement).dataset.p;
  if (!p || !pendingPromo) return;
  const uci = pendingPromo + p;
  pendingPromo = null;
  $("promo").hidden = true;
  playManual(uci);
};
document.addEventListener("keydown", (e) => {
  if (e.target instanceof HTMLTextAreaElement || e.target instanceof HTMLSelectElement) return;
  const k: Record<string, () => void> = {
    ArrowLeft: () => goto(cur - 1), ArrowRight: () => goto(cur + 1),
    Home: () => goto(0), End: () => goto(game.plies.length),
  };
  if (k[e.key]) { e.preventDefault(); k[e.key](); }
});

render();
