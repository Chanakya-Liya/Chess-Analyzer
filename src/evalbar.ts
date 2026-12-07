import type { PositionEval } from "./types";

/** White's win% (0..100); same formula as analysis.rs. Mate(0) means the side to move is mated. */
export function winWhite(e: PositionEval): number {
  const s = e.score;
  if (s.kind === "Mate") {
    if (s.value === 0) return e.fen.split(" ")[1] === "w" ? 0 : 100;
    return s.value > 0 ? 100 : 0;
  }
  return 50 + 50 * (2 / (1 + Math.exp(-0.00368208 * s.value)) - 1);
}

export function scoreLabel(e: PositionEval): string {
  const s = e.score;
  if (s.kind === "Mate") return s.value === 0 ? "#" : `M${Math.abs(s.value)}`;
  const pawns = Math.min(10, Math.abs(s.value) / 100);
  return (s.value > 0 ? "+" : s.value < 0 ? "-" : "") + pawns.toFixed(1);
}

export function renderEvalBar(el: HTMLElement, e: PositionEval | undefined) {
  const white = e ? winWhite(e) : 50;
  el.querySelector<HTMLElement>(".fill")!.style.height = `${white}%`;
  const label = el.querySelector<HTMLElement>(".label")!;
  label.textContent = e ? scoreLabel(e) : "";
  label.className = "label " + (white >= 50 ? "bottom" : "top");
}
