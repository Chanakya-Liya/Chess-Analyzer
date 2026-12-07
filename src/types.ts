// Mirrors of the Rust structs in src-tauri/src/{game,engine,analysis}.rs
export interface Ply { san: string; uci: string; fen_before: string; fen_after: string; white: boolean }
export interface GameData { headers: [string, string][]; start_fen: string; plies: Ply[] }
export type Score = { kind: "Cp"; value: number } | { kind: "Mate"; value: number };
export interface PositionEval { fen: string; score: Score; best_uci: string | null; pv: string[]; depth: number }
export type MoveClass = "Best" | "Good" | "Inaccuracy" | "Mistake" | "Blunder" | "MissedWin";
export interface MoveReview {
  ply: number; played_san: string; best_san: string | null; best_uci: string | null;
  win_before: number; win_after: number; class: MoveClass; eval_after: Score;
  facts: Fact[]; text: string;
}
// One of the Rust `Fact` variants (src-tauri/src/explain.rs); only `kind` is read here.
export type Fact = { kind: string; [field: string]: unknown };
export interface Progress { index: number; total: number; eval: PositionEval; review: MoveReview | null }
export interface Resources { threads: number; hash_mb: number }
// src-tauri/src/store.rs
export interface SavedGame {
  game: GameData; evals: PositionEval[]; reviews: MoveReview[]; user_color: "w" | "b" | null; analyzed_depth: number;
}
export interface GameSummary {
  id: number; white: string | null; black: string | null; result: string | null; date: string | null;
  user_color: "w" | "b" | null; analyzed_depth: number; blunders: number;
}
