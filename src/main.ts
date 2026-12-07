import * as api from "./api";
import { createBoard, showArrows, showPosition } from "./board";
import { renderEvalBar } from "./evalbar";
import { renderGraph } from "./graph";
import { BADGE, renderMoveList } from "./movelist";
import type { GameData, GameSummary, MoveReview, Ply, PositionEval } from "./types";
import "./style.css";

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as unknown as T;
const START = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";

// App state: plain variables. `cur` is the shown position: 0 = start, k = after ply k-1.
let game: GameData = { headers: [], start_fen: START, plies: [] };
let cur = 0;
let evals: (PositionEval | undefined)[] = [];
let reviews: (MoveReview | undefined)[] = [];
let analyzing = false;
let analyzedDepth = 0; // depth of the analysis in `evals`/`reviews`, stored with saved games
let pendingPromo: string | null = null;
let renderToken = 0;
let lineTimer = 0; // set while "Show line" is animating an engine line

const board = createBoard($("board"), (uci, promo) => {
  if (!promo) return void playManual(uci);
  pendingPromo = uci;
  $("promo").hidden = false;
});

// Engine settings: depth, CPU threads and RAM, remembered between runs.
const cores = navigator.hardwareConcurrency || 2;
$("threads").innerHTML = Array.from({ length: cores }, (_, i) => `<option>${i + 1}</option>`).join("");
$<HTMLSelectElement>("threads").value = String(Math.min(4, Math.max(1, Math.floor(cores / 2))));
for (const id of ["depth", "threads", "hash"]) {
  const sel = $<HTMLSelectElement>(id);
  const saved = localStorage.getItem(id);
  if (saved && [...sel.options].some((o) => o.value === saved)) sel.value = saved;
  sel.onchange = () => localStorage.setItem(id, sel.value);
}
const resources = () => ({
  threads: Number($<HTMLSelectElement>("threads").value),
  hash_mb: Number($<HTMLSelectElement>("hash").value),
});

const fenAt = (pos: number) => (pos === 0 ? game.start_fen : game.plies[pos - 1].fen_after);
const say = (text: string, error = false) => {
  $("msg").textContent = text;
  $("msg").className = error ? "error" : "";
};

async function render() {
  const token = ++renderToken;
  clearInterval(lineTimer); // any re-render ends a "Show line" animation
  lineTimer = 0;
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
    api.evalPosition(fen, resources()).then((e) => token === renderToken && renderEvalBar($("evalbar"), e)).catch(() => {});
  }
}

function renderCoach(r: MoveReview | undefined) {
  if (!r) return void ($("coach").textContent = cur === 0 ? "" : "Press Analyze to review this game.");
  const b = BADGE[r.class];
  // Missed chances and good moves: show the engine's best line. Mistakes: show how the opponent punishes it.
  const kind = r.facts[0]?.kind ?? "";
  const best = ["Best", "Good"].includes(r.class) || kind.startsWith("Missed") || kind === "BetterMove";
  const [fen, pv] = best ? [fenAt(cur - 1), evals[cur - 1]?.pv] : [fenAt(cur), evals[cur]?.pv];
  $("coach").innerHTML = `<span class="badge ${b.css}">${b.sym}</span> <b>${r.played_san}</b> is ${b.phrase}. ${r.text}` +
    `<div class="sub">Your winning chances went from ${r.win_before.toFixed(0)}% to ${r.win_after.toFixed(0)}%.</div>` +
    (pv?.length ? `<button id="showline">${best ? "Show best line" : "Show opponent's best reply"}</button> <span id="line"></span>` : "");
  if (pv?.length) $("showline").onclick = () => (lineTimer ? stopLine() : showLine(fen, pv));
}

/** Plays an engine line on the board, read-only, then returns to the game. */
async function showLine(fen: string, pv: string[]) {
  let plies: Ply[];
  try {
    plies = await api.playLine(fen, pv);
  } catch (e) {
    return say(String(e), true);
  }
  $("showline").textContent = "Stop";
  board.setAutoShapes([]);
  showPosition(board, fen, undefined, {});
  let k = 0;
  lineTimer = window.setInterval(() => {
    if (k >= plies.length) return stopLine();
    const p = plies[k++];
    showPosition(board, p.fen_after, p.uci, {});
    $("line").textContent = plies.slice(0, k).map((q, i) => {
      const n = q.fen_before.split(" ")[5];
      return q.white ? `${n}. ${q.san}` : i === 0 ? `${n}... ${q.san}` : q.san;
    }).join(" ");
  }, 900);
}

const stopLine = () => render();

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
  analyzedDepth = Number($<HTMLSelectElement>("depth").value);
  setAnalyzing(true);
  say("");
  await api.analyzeGame(game, Number($<HTMLSelectElement>("depth").value), resources());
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

async function saveGame() {
  const n = game.plies.length;
  if (analyzing || !n || reviews.filter(Boolean).length < n) return say("Analyze the whole game before saving it.", true);
  const side = $<HTMLSelectElement>("side").value;
  try {
    const [, replaced] = await api.saveGame({
      game, evals: evals as PositionEval[], reviews: reviews as MoveReview[],
      user_color: side === "w" || side === "b" ? side : null, analyzed_depth: analyzedDepth,
    });
    say(replaced ? "Saved (replaced the earlier save of this game)." : "Saved to your library.");
  } catch (e) {
    say(String(e), true);
  }
}

const esc = (t: string) => t.replace(/[&<>"]/g, (c) => `&#${c.charCodeAt(0)};`);

function gameRow(g: GameSummary) {
  const them = g.user_color === "b" ? g.white : g.black;
  const who = g.user_color ? `vs ${them ?? "?"}` : `${g.white ?? "?"} vs ${g.black ?? "?"}`;
  const won = g.user_color === "w" ? "1-0" : "0-1";
  const outcome = !g.user_color || !g.result || g.result === "*" ? g.result ?? ""
    : g.result === won ? "Won" : g.result.startsWith("1/2") ? "Draw" : "Lost";
  const blunders = `${g.blunders} blunder${g.blunders === 1 ? "" : "s"}`;
  return `<div class="game" data-id="${g.id}">
    <span class="meta">${esc(g.date ?? "")}</span><span class="who">${esc(who)}</span>
    <span>${esc(outcome)}</span><span class="meta">${blunders} · depth ${g.analyzed_depth}</span>
    <button data-del="${g.id}">Delete</button></div>`;
}

async function openLibrary() {
  try {
    const games = await api.listGames();
    $("libgames").innerHTML = games.length ? games.map(gameRow).join("") : "No saved games yet. Analyze a game, then press Save.";
    $<HTMLDialogElement>("library").open || $<HTMLDialogElement>("library").showModal();
  } catch (e) {
    say(String(e), true);
  }
}

async function openSaved(id: number) {
  if (analyzing) await api.cancelAnalysis();
  try {
    const s = await api.loadGame(id);
    game = s.game;
    evals = s.evals;
    reviews = s.reviews;
    analyzedDepth = s.analyzed_depth;
    $<HTMLSelectElement>("side").value = s.user_color ?? "";
    cur = 0;
    $<HTMLDialogElement>("library").close();
    say(`Opened saved game (analyzed at depth ${s.analyzed_depth}).`);
  } catch (e) {
    say(String(e), true);
  }
  render();
}

$("libgames").onclick = async (e) => {
  const t = e.target as HTMLElement;
  if (t.dataset.del) {
    if (!confirm("Delete this saved game?")) return;
    await api.deleteGame(Number(t.dataset.del)).catch((err) => say(String(err), true));
    return openLibrary();
  }
  const id = t.closest<HTMLElement>("[data-id]")?.dataset.id;
  if (id) openSaved(Number(id));
};
$("openlib").onclick = openLibrary;
$("closelib").onclick = () => $<HTMLDialogElement>("library").close();
$("save").onclick = saveGame;

// Wiring
const progress = $<HTMLProgressElement>("progress");
api.onProgress((p) => {
  evals[p.index] = p.eval;
  if (p.review) reviews[p.review.ply] = p.review;
  progress.max = p.total;
  progress.value = p.index + 1;
  if (!lineTimer) render();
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
