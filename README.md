# CossI

Cosmic AI coding workbench for local models — a native COSMIC/Rust desktop app.

Explorer on the left, editor in the middle, chat on the right, talking directly
to local Ollama lanes.

## Run

```bash
cargo run -- /path/to/project
```

## Diagnostics

```bash
cossi lanes                     # list models on every lane
cossi ask "summarise src/main.rs" --model qwen3.5:4b --lane 0
cossi index /path/to/project   # build the retrieval index
```

## Status

- M0 shell, settings, notifications, close-to-background — done
- M1 explorer, live file watcher, git badges — done
- M2 editor with syntax highlighting, Ctrl+S, external reload — done
- Centre is a flat tab strip: code and image tabs, dirty indicators, Ctrl+W / Ctrl+Tab / Ctrl+1-9, close protection and restore on launch — done
- M3 streaming chat with model/lane pickers and markdown — done
- Grounded chat: per-project history in SQLite, project tree + attached files in the prompt, `@` file autocomplete, attach editor selection, new conversation — done
- Read tools with native tool calling (`file.read`, `dir.list`, `search.text`), path containment, 5-round cap, tool cards in chat, toggle in the chat header — done
- Retrieval: per-project vector index on a configurable embedding lane (GPU default), hybrid cosine + keyword search, `rag.search` tool, `cossi index <path>` — done
- Voice: Kokoro TTS through the local worker (no browser fallback), auto-speak, voice/speed settings, `cossi say`; STT: in-app capture posts to the local Whisper backend socket (no daemon keyboard path), silence gate, `cossi listen` and `cossi transcribe <wav>`
- Write gates: `file.write` and `file.patch` propose a unified diff; nothing is written until Apply, every decision goes to `audit.jsonl`, and the model continues with the outcome
- Editor: live Ln/Col in the status bar, `Ctrl+G` go-to-line, `Ctrl+F` find & replace (replace one or all) with match count
- M4 voice (Super STT + TTS) — next
- M5 retrieval · M6 diff gates · M7 exec/git · M8 subagents, notes, tray

MPL-2.0.
