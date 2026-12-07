# Chess Coach

A local, offline desktop app that analyzes your chess games with Stockfish. Built with Tauri 2 (Rust + system webview), vanilla TypeScript and [chessground](https://github.com/lichess-org/chessground). Licensed GPL-3.0-or-later (see `THIRD_PARTY.md`).

**Status: phases 0 to 5 of the build plan.** Load a PGN or play moves by hand, get an eval bar, run a whole-game analysis, see each move classified (Best, Good, Inaccuracy, Mistake, Blunder, Missed win) and explained in plain words, an eval graph and best-move arrows. Analyzed games can be saved to a local library and reopened without re-analyzing. An optional local LLM, chess.com import and packaging are still to do.

## Setup

### Windows
1. Install Rust (`rustup`, MSVC toolchain), "Desktop development with C++" from Visual Studio Build Tools, and Node.js LTS. WebView2 is already part of Windows 10/11.
2. In PowerShell from the repo: `npm install`, then `./scripts/fetch-stockfish.ps1`.

### Bazzite (immutable Fedora)
Develop inside a distrobox, not on the host:

```bash
distrobox create --name chessdev --image fedora:latest
distrobox enter chessdev
sudo dnf install webkit2gtk4.1-devel openssl-devel curl wget file libappindicator-gtk3-devel librsvg2-devel
sudo dnf group install "development-tools"
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh   # then restart the shell
sudo dnf install nodejs
npm install && ./scripts/fetch-stockfish.sh
```

(Check the Tauri v2 "Prerequisites" page if a package name has changed.) The app window opens on the host desktop.

## Run

```bash
npm run tauri dev
```

## Build

```bash
npm run tauri build   # Windows: installer. Linux: AppImage/deb/rpm in src-tauri/target/release/bundle/
```

Stockfish is bundled as a Tauri sidecar (`bundle.externalBin`). It sits next to the app executable and is started by the Rust side only; the frontend has no shell access.

## Checks

```bash
cd src-tauri && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
STOCKFISH=$PWD/binaries/stockfish-<target-triple> cargo test -- --ignored --nocapture   # real engine tests; prints every explanation for the fixture games
cd .. && npx tsc --noEmit
```

## Manual checklist

1. Paste a PGN, Load: all moves appear; arrow keys, Home/End and clicking a move navigate.
2. Drag pieces on the board: only legal moves work (castling, en passant, promotion picker). Moving from an earlier position drops the later moves.
3. Eval bar updates on every position (live while not analyzing).
4. Analyze: progress bar fills, badges appear, Cancel stops it quickly, a second Analyze works.
5. Select a mistake: green arrow is the engine's best move, red arrow the move played. Click the graph to jump. "Next mistake" jumps to the next Mistake/Blunder/Missed win.
6. A broken PGN shows a readable error.
7. Select an analyzed move: the coach panel explains it in plain words (for example "Your queen on g4 is left unprotected"). "Show best line" / "Show opponent's best reply" plays the engine line on the board, then returns; Stop or any navigation ends it early.
8. CPU and RAM pickers next to Depth change how many threads and how much hash memory Stockfish uses; the choice (and depth) is remembered after restarting the app.
9. Analyze a game, set "I played", press Save. Library lists it (date, opponent, result, your blunders, depth). Close the app, reopen it, open the game from Library: badges, graph, eval bar, coach text and Show line are the same as before, with no analysis run. Saving the same game again replaces the old save. Delete removes it.

Saved games live in `games.db` (SQLite) in the app data folder: `%APPDATA%\com.chesscoach.app\` on Windows, `~/.local/share/com.chesscoach.app/` on Linux. Delete that file to start an empty library.

## Measured

Stockfish 19, depth 16, Hash 64 MB, 4-core cloud VM: about 0.65 s per position, so a 40-move game (81 positions) takes about a minute. Numbers on your PC will differ; please note them here.
