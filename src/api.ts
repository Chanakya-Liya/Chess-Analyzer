import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { GameData, GameSummary, Ply, PositionEval, Progress, Resources, SavedGame } from "./types";

export const parsePgn = (pgn: string) => invoke<GameData>("parse_pgn", { pgn });
export const legalDests = (fen: string) => invoke<Record<string, string[]>>("legal_dests", { fen });
export const playMove = (fen: string, uci: string) => invoke<Ply>("play_move", { fen, uci });
export const playLine = (fen: string, pv: string[]) => invoke<Ply[]>("play_line", { fen, pv });
export const evalPosition = (fen: string, resources: Resources) => invoke<PositionEval>("eval_position", { fen, resources });
export const analyzeGame = (game: GameData, depth: number, resources: Resources) =>
  invoke<void>("analyze_game", { game, depth, resources });
export const cancelAnalysis = () => invoke<void>("cancel_analysis");
/** Returns the new id and whether an earlier save of the same game was replaced. */
export const saveGame = (saved: SavedGame) => invoke<[number, boolean]>("save_game", { saved });
export const listGames = () => invoke<GameSummary[]>("list_games");
export const loadGame = (id: number) => invoke<SavedGame>("load_game", { id });
export const deleteGame = (id: number) => invoke<void>("delete_game", { id });

export const onProgress = (f: (p: Progress) => void) => listen<Progress>("analysis-progress", (e) => f(e.payload));
export const onEnd = (event: "analysis-done" | "analysis-cancelled" | "analysis-error", f: (msg: string) => void) =>
  listen<string | null>(event, (e) => f(String(e.payload ?? "")));
