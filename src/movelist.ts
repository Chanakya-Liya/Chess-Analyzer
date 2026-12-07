import type { GameData, MoveClass, MoveReview } from "./types";

export const BADGE: Record<MoveClass, { sym: string; css: string; phrase: string }> = {
  Best: { sym: "✓", css: "best", phrase: "the best move" },
  Good: { sym: "•", css: "good", phrase: "a good move" },
  Inaccuracy: { sym: "?!", css: "inacc", phrase: "an inaccuracy" },
  Mistake: { sym: "?", css: "mistake", phrase: "a mistake" },
  Blunder: { sym: "??", css: "blunder", phrase: "a blunder" },
  MissedWin: { sym: "✗", css: "missed", phrase: "a missed win" },
};

/** `cur` is the selected position: 0 = start, k = after ply k-1. */
export function renderMoveList(el: HTMLElement, game: GameData, reviews: (MoveReview | undefined)[], cur: number) {
  const cell = (i: number) => {
    const p = game.plies[i];
    if (!p) return "";
    const r = reviews[i];
    const b = r ? `<span class="badge ${BADGE[r.class].css}">${BADGE[r.class].sym}</span>` : "";
    return `<span class="mv${i === cur - 1 ? " sel" : ""}" data-pos="${i + 1}">${p.san}${b}</span>`;
  };
  const startsWithBlack = game.plies[0] && !game.plies[0].white;
  const first = startsWithBlack ? -1 : 0;
  let html = "";
  for (let i = first; i < game.plies.length; i += 2) {
    const no = Math.floor((i - first) / 2) + 1;
    html += `<div class="row"><span class="no">${no}.</span>${i < 0 ? '<span class="mv">…</span>' : cell(i)}${cell(i + 1)}</div>`;
  }
  el.innerHTML = html;
  el.querySelector(".sel")?.scrollIntoView({ block: "nearest" });
}
