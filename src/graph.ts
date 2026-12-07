import type { MoveReview, PositionEval } from "./types";
import { winWhite } from "./evalbar";

const W = 400, H = 100;
const COLORS: Record<string, string> = { Mistake: "#e58f2a", Blunder: "#ca3431", MissedWin: "#9b59b6" };

/** Hand-drawn SVG area chart of White's win% per position. Click jumps to that position. */
export function renderGraph(
  svg: SVGSVGElement, evals: (PositionEval | undefined)[], reviews: (MoveReview | undefined)[],
  cur: number, jump: (position: number) => void,
) {
  const n = Math.max(evals.length - 1, 1);
  const known = evals.map((e, i) => (e ? ([i, winWhite(e)] as const) : null)).filter((p) => p !== null);
  const x = (i: number) => (i / n) * W, y = (w: number) => H - (w / 100) * H;
  const line = known.map(([i, w]) => `${x(i)},${y(w)}`).join(" ");
  const area = known.length ? `${x(known[0][0])},${H} ${line} ${x(known[known.length - 1][0])},${H}` : "";
  const dots = reviews
    .map((r, i) => (r && COLORS[r.class] ? `<circle cx="${x(i + 1)}" cy="${y(winWhite(evals[i + 1]!))}" r="3" fill="${COLORS[r.class]}"/>` : ""))
    .join("");
  svg.setAttribute("viewBox", `0 0 ${W} ${H}`);
  svg.innerHTML =
    `<rect width="${W}" height="${H}" fill="#3a3a3a"/><polygon points="${area}" fill="#eee"/>` +
    `<line x1="0" x2="${W}" y1="${H / 2}" y2="${H / 2}" stroke="#888" stroke-dasharray="4"/>` +
    `<line x1="${x(cur)}" x2="${x(cur)}" y1="0" y2="${H}" stroke="#4a9eff" stroke-width="1.5"/>${dots}`;
  svg.onclick = (ev) => {
    const r = svg.getBoundingClientRect();
    jump(Math.round(((ev.clientX - r.left) / r.width) * n));
  };
}
