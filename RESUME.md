# CossI — resume notes

Last commit when this was written: `70f0846`.
Session ended at the user's request (power). Nothing is half-edited: `cargo build` is clean and the app runs.

**Build is warning-free** (21 rustc warnings and 2 unused-dependency warnings cleaned; `anyhow` and `grep` removed).

## Run

```bash
cd /opt/dev/CossI
cargo run -- /path/to/project      # or ./target/debug/cossi /path
```

Launcher installed at `~/.local/bin/cossi` (already on PATH via `.bashrc`/`.profile`):

```bash
cossi                         # open the current folder, like `code .`
cossi /path/to/project        # open a specific project
cossi models                  # list the combined GPU/CPU/NAS chat models
cossi index /path/to/project  # CLI subcommands stay in the terminal
cossi quit                    # stop the running instance
```

It logs to `~/.local/state/cossi/app.log`, prefers `target/release/cossi` when one exists,
and falls back to the debug binary. Override the checkout with `COSSI_ROOT`.

If an instance is already running, the launcher raises it with `_NET_ACTIVE_WINDOW`
(pager source, so KWin honours it) and restores it if minimized. If the running
instance is attached to another project, it prints that path and asks for `cossi quit`
first instead of silently reusing the wrong workspace.

Useful commands:

```bash
cossi lanes                       # models per lane
cossi ask "..." --lane 0          # headless chat
cossi index /path                 # build retrieval index
cossi say "text"                  # Kokoro TTS, plays locally
cossi listen 4                    # record + transcribe
cossi transcribe file.wav         # transcribe an existing WAV
cossi toggle                      # restore a hidden window
```

## Done and verified

- Shell: COSMIC window, menubar, icon rail, resizable left panel, centre chat, app text scale, settings, notifications, close-to-background
- Explorer: `.gitignore`-aware tree, live watcher, git badges
- **Editor (custom, `src/editor.rs`)**: real line-number gutter, virtualised rows, token colours, current-line highlight, cursor/selection, typing/Enter/Tab/Backspace/Delete, arrows/Home/End/PgUp/PgDn, Shift-select, Ctrl+Z/Y, wheel scroll, click-to-position; long lines **word-wrap** and click/cursor mapping accounts for wrapped visual rows.
- Tabs: code + image tabs, dirty state, close protection, restore on launch; `Ctrl+W/Tab/1-9`
- Go-to-line (`Ctrl+G`), find & replace (`Ctrl+F`), live Ln/Col
- Chat: per-project history in SQLite, `@` file autocomplete, attach selection, streaming, markdown, auto-scroll that follows tokens and pauses with a `Jump to latest` button when you scroll up
- Model status dot in the chat header (and collapsed strip): green = lane reachable and model resident, yellow = lane up but model not loaded (warm), red = lane offline, indeterminate spinner while thinking. `/api/ps` is polled every 5 s, with an in-flight guard.
- Layout: left rail switches Files / Editor; both keep separate widths (`left_width`, `editor_width`). Chat is the dark centre pane and collapses to a 44px strip; the left panel then fills the window.
- Files: single click selects and, after 450 ms, inserts `@relative/path` + a chip and focuses chat; double click (≤400 ms) opens the tab in the Editor view. Folders still toggle.
- Models: one combined picker across GPU, CPU and NAS (`model · LANE`); choosing a model switches the lane and persists both. Store prefixes like `nas:5001/models/` are hidden, aliases collapse per lane, embedding models stay out of chat. Refresh reloads all three lanes.
- Tools: `file.read`, `dir.list`, `search.text`, `git.status`, `git.diff`, `rag.search`, `file.write`, `file.patch`, `shell.exec`, `git.add`, `git.commit`, `git.push` + native tool calls, 5-round cap
- Approval gates: unified diff for writes, exact argv for exec/git. Reads are gated by the permission policy: allow, deny, or a session dialog showing path, lines and the model's reason. Every read is audited.
- Permissions: `~/.config/cossi/permissions.json` + optional `<project>/.cossi/permissions.json`; shared defaults with per-assistant overrides. Most-specific glob wins (ties deny → ask → allow). Default asks every read and denies `.env`, keys, credentials. `search.text`/`rag.search` return locations only; `git.diff` returns stats only while reads are closed. Settings → Permissions has Edit JSON (opens in the Editor tab), Reload and Reset. `Ctrl+P` opens the page.
- RAG: per-project index, hybrid cosine + keyword, `rag.search`; embeddings on GPU with `num_ctx: 512` (0.03 GB, coexists with chat)
- Voice TTS: Kokoro via local worker (CPU), speaker/stop, auto-speak, voice + speed, `cossi say`
- Voice STT: cpal capture → Whisper backend socket, silence gate, in-app mic toggle
- Runtime page: resident models per lane from `/api/ps`, Unload, Kill-in-5m countdown with lane-restart confirmation

## Not built yet (next work)

1. ~~**Assistants wrapper**~~ — done: SQLite table, seeded "CossI", Settings → Assistants list/Use/Edit/Delete,
   edit form (name, model tag, lane, tools none|read|write, context, temperature, voice, Kokoro voice, skills,
   system prompt), chat-header assistant picker. Selecting an assistant applies its model/lane/params/tools/voice,
   and write tools are disabled unless its policy is "write".
2. ~~**Image panel**~~ — done: fit / 100 % / zoom in-out (10 %–800 %), scrollable at zoom, dimensions from the PNG/JPEG header.
3. ~~**Explorer file ops**~~ — done: new file, new folder, rename, delete (with confirm) from the explorer header; path-contained to the project root.
4. ~~**Exec + git tools**~~ — done: `shell.exec` (argv or quoted command line, no shell operators, cwd/timeout, kill on timeout),
   `git.status`/`git.diff` read-only, `git.add`, `git.commit`, `git.push` (never prompts for credentials; fails fast).
   All mutating actions show the exact command, require approval, and are audited. 7 unit/integration tests in `src/tools.rs`.
5. Editor clipboard (Ctrl+C/V/X) — needs iced clipboard or `window_clipboard`.
6. Terminal/docs tabs, tray, packaging.

## System setup this build depends on

- **Ollama lanes**: GPU `127.0.0.1:11436`, CPU `11437`, NAS `10.0.0.10:11434` (in `config.json` via cosmic-config).
- **Embeddings**: GPU lane, `qwen3-embedding:0.6b`, requests must send `options.num_ctx = 512` or the model reserves ~4.3 GB and evicts chat.
- **Kokoro TTS**: driven through `/opt/dev/Nickys_AI/DevUI/backend/.venv/bin/python` (has `kokoro_onnx`), model + voices at `/mnt/fast-ssd-models/cache/kokoro/`. This CPU has **no AVX2**, so the Rust ONNX path crashes; override the interpreter with `COSSI_KOKORO_PYTHON` if that venv moves.
- **STT**: Super STT daemon hosts the Whisper backend; socket `/run/user/1000/stt/backends/*.sock`. Backend installed at `~/.local/share/super-stt/backends/whisper/` with `whisper-base` weights; `~/.config/super-stt/daemon.toml` selects `whisper-base` on CPU. CossI bypasses the daemon's recording path because its keyboard simulator is Wayland-only.
- **Microphone**: ALSA `Capture` was lowered from 100% to 35% — at 100% it clips at full scale and every recording looks like noise.
- **Databases**: `~/.local/share/cossi/cossi.db` (chat), `tabs.json`, `audit.jsonl`, `index/<hash>/`. `sqlite3` CLI is not installed; use `python3 -c "import sqlite3..."`.

## Gotchas

- Super STT's own `stt record` fails on this X11 session (`Keyboard simulator failed`) — expected; CossI does not use it.
- `~/.config/super-stt/daemon.toml` is rewritten by the daemon on start; keep `[transcription] enabled=true, preferred_model/source` in it.
- The Runtime page's Unload/5-min path is implemented and the API unload was verified directly; the GUI button click wasn't re-confirmed before shutdown.
- Editor has no clipboard shortcuts yet.
- `git.push` is only available when a remote exists; this repo has none, so add one (`git remote add origin …`) or pass a URL.
- Git push disables credential prompts and uses `ssh -o BatchMode=yes`, so SSH keys must be agent-loaded/passphrase-free.

## Where to start next session

```bash
cd /opt/dev/CossI && git status && cargo build
```

Then implement **Assistants** first (it is the last explicitly requested feature), followed by the image panel.
