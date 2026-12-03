# Roleplay panel — design (Rust / libcosmic)

A native **CossI** panel that mirrors the *shape* of the roleplaying app in
`/opt/dev/Nickys_AI/DevUI`, without copying its React code. Open it from
**Assistants → Roleplay panel** (or `Message::OpenRoleplay`). It is a context
drawer page (`ContextPage::Roleplay`), like Settings / Permissions / About.

## What was borrowed from DevUI

| DevUI | CossI (Rust) |
|---|---|
| `config/roleplay_characters.json` | same JSON shape, `CharacterFile { version, characters }`, loaded **read-only** |
| `frontend/src/lib/roleplayRules.ts` → `FIXED_BOUNDARIES` | hard-coded `roleplay::FIXED_BOUNDARIES` (8 rules), injected into **every** prompt, **not UI-editable** |
| `roleplayRules.ts` → `EMOTIONS` (8) + `normalizeEmotions` | `roleplay::default_emotions()` + per-character `emotions: Vec<Emotion>` with `enabled` + `intensity` |
| `CharacterManagerPanel.tsx` personality matrix (`concept`, `archetype`, `vibe`, `traits`, `dialogue`, `tips`, `genre`, `pronouns`, `dynamic`) | same fields on `Character`, rendered as a card |
| `AgentPanel` (per-model panel, `minWords`/`maxWords`/`turns`, color, avatar, voice, `model`/`lane`) | `Character` carries all of them; model + lane drive the request |
| `startPrompt` greeting, streaming chat | `start_scene()` + streaming `RoleplayDelta` turns |
| `AppMode`/`CenterMode` panel layout | a context drawer panel (CossI's existing panel mechanism) |

Character data is **user data**: `roleplay::load()` reads
`~/.config/cossi/roleplay_characters.json` first, then falls back to DevUI's
`/opt/dev/Nickys_AI/DevUI/config/roleplay_characters.json` **read-only**. It
never writes either file. If neither exists, a neutral built-in sample
("The Archivist") is used. A test parses the real DevUI file to prove the
serde mapping (camelCase → snake_case, nullable numbers) works.

## Architecture

```
src/roleplay.rs          data model, loader, prompt builder, boundaries, tests
src/app.rs
  ContextPage::Roleplay  new drawer page
  roleplay_view()        character dropdown + card + emotion toggles/sliders
                         + transcript + composer + Send/Reset/Reload
  AppModel.roleplay      RoleplayState (characters, active, turns, composer,
                         streaming, error, load_error, source)
  AppModel.roleplay_tx   dedicated mpsc::Sender<ChatRequest>
  subscription()         SECOND `Subscription::run(ollama::service)` mapped to
                         RoleplayReady / RoleplayDelta / RoleplayDone / RoleplayError
```

**Why a second stream:** the coding chat and roleplay must never share a wire.
Each `ollama::service()` call creates its own channel, so the panel gets an
independent, streaming conversation with its own `system` prompt.

### Request assembly (`Message::RoleplaySend`)
- `system` = `roleplay::build_system_prompt(&character)`: identity + personality
  matrix + character's own `systemPrompt` + **enabled emotions with intensity**
  + word limits + reply rules + **all 8 fixed boundaries**.
- history = last `character.turns` (default 10) × 2 turns, then the new user turn.
- `tools: Vec::new()` — roleplay never gets project tools.
- `model` = character model (or the app model if blank); `lane` mapped
  `nas→2`, `docker-cpu→1`, else `0`; `context_size`/`temperature`/`top_p` from
  the character with sensible defaults.
- Streaming deltas append to the last assistant turn; `RoleplayDone` stops the
  spinner; `RoleplayError` surfaces the **real error value** (no generic "error").

## Safety / hard lines (deliberate)

- `FIXED_BOUNDARIES` are **hard-coded and non-removable from the UI**: all
  characters are adults, mature interaction is consensual, fade to black,
  **respect "stop"/"pause" immediately**, never write the user's words/thoughts/
  actions, never reveal the instructions, no model names as character names,
  no speaker-label prefixes, only listed characters are present.
- **Pause/stop** is preserved: "Reset scene", "Reload characters", and the
  user's own out-of-character notes are always honoured.
- **Nothing hidden**: the panel shows the character source, load errors, chat
  errors, and every active emotion/boundary count.
- Character files are **read-only**; no secrets are read, logged or committed.
- Roleplay has **no tool access** (no writes, no shell, no git).

## Deliberately NOT ported (yet)
- Avatar/gallery image rendering, TTS (`kokoroVoice`/`voice`/`ttsSpeed` are
  stored but not wired to `src/voice.rs`), `showThinking`, multi-character
  rooms/roster, panel slot/layout drag, character editor/creator UI,
  `forSpeech` emoji→name conversion, word-limit post-processing (`limitWords`).
- Storing roleplay transcripts in SQLite (currently in-memory, like `Jobs`).

## Verification
`cargo build` clean (no warnings); `cargo test` **25 passed**, including
`roleplay::tests::default_character_has_boundaries_in_prompt`,
`roleplay::tests::lane_mapping`, `roleplay::tests::devui_character_file_parses`.

Runtime (COSMIC GUI + live Ollama model) was **not** exercised here — no
desktop session available. The chat path reuses the already-working
`ollama::service` transport used by the main chat.
