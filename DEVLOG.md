# Development log

## 2026-11-19 — first working build

### Environment found
Windows 11, Node 26, Rust 1.97 (MSVC), VS Build Tools 2022, WebView2 157, Ollama 0.40 on an RTX 3050 Ti (4 GB).
Ollama listed eight models but only `nomic-embed-text` had its weight files; all chat models returned "not found".
`nomic-embed-text` was pulled and `llama3.1:8b` re-pulled.

Local AI history present on this machine: Claude Code (67 sessions), Codex (5), Antigravity (133 conversations in its local index).

### Built and verified
- Rust backend + SQLite schema, FTS5, reader pool. 25 unit tests (`cargo test --lib`) cover every importer with fixtures, dedupe, rename (both event orders), user-deletion tombstones, project-name resolution, evidence verification, merge + undo, FTS query escaping, vector top-k, fusion, relative dates.
- Real data: 205 conversations imported from Claude Code, Codex and Antigravity; 12,006 chunks embedded locally (~8 chunks/s on the 3050 Ti).
- Live folder test: edit → updated, new file → indexed, delete → marked missing, rename → same record follows the file, identical copy → folded into one record (`alsoAt`), `.env` and `node_modules` skipped.
- Export imports (synthetic ChatGPT zip, Claude conversations.json, Gemini Takeout MyActivity.json): formats detected, timestamps kept, re-import is a no-op.
- Hybrid search on the real archive returns the expected items (~0.4 s warm; first query loads the embedding model).
- UI pages checked by screenshot at 1440×900 (headless Chrome) and in the native Tauri window.
- AI pipeline plumbing checked end to end with a scripted OpenAI-compatible stand-in (no real model was loadable on this PC; see below): extraction ran on all 202 items; ideas quoting the user's real words were labelled "you said", and a decision whose quote does not exist in the source was labelled AI-inferred at 0.35 with no evidence shown. Chat streamed with clickable `[n]` citations; a follow-up was rewritten into a standalone query. The organizer assigned a record (reason + before/after in the audit log), and undo reverted it and refused a second undo. All stand-in output was deleted afterwards and every item reset to `pending` for the real model.
- Claude Code wrapper tags (`<pasted_content>`, `<scheduled-task>`) are stripped from user text while the content is kept (they had leaked into evidence quotes).

### Decisions
- **One local HTTP API** (127.0.0.1, per-install token, CORS limited to the app origins) instead of Tauri commands for data: the same code serves the main window, the capture window and headless/browser use, and SSE streaming for chat is simple.
- **SQLite blobs + in-memory brute-force vectors** instead of LanceDB (protoc + long Windows build). Swap point: `search::VectorIndex`.
- **Embeddings always local** (Ollama), so indexing never sends archive text anywhere. Background AI extraction refuses cloud providers unless the user turns on "allow cloud processing".
- **Evidence-checked memories**: the model must quote the source; the quote is searched in the stored original. Found in a user message → `user_stated`; in an assistant message → `ai_inferred` ("AI suggested"); not found → `ai_inferred` with confidence 0.35 and no evidence shown.
- **Missing timestamps stay missing** (Antigravity has no per-turn or creation times; those records sort by last-modified and the UI says "created date not recorded").
- Claude Code: sidechain/meta turns and tool output are excluded; only prompts and assistant text are indexed. Very long sessions keep the first 400 and last 200 chunks for search (original text is stored in full).
- Brain view: one point per record plus one faint point per ~160 words (its passages), so density reflects how much was said. Links are real similarity links (cosine ≥ 0.82, top 5 per item).

### Known limitations / next
- **No local chat model was working at hand-off.** Ollama listed models whose weight files were missing; `llama3.1:8b` is re-downloading (slow connection). Until it finishes, chat and extraction log "model not available" once and retry every minute; search, import, embeddings and the brain view work without it.
- Answer and extraction *quality* with a real model has not been checked yet (only the plumbing).
- **OCR and image understanding** are not implemented; images are indexed by file name/metadata only.
- **Meeting recordings/transcription** not implemented.
- **Browser history** is not read (bookmarks only). A capture bookmarklet/extension is not built; web pages are captured by URL in the Inbox.
- **Claude.ai / ChatGPT / Gemini web** have no local store; they come in through official exports only (no continuous sync).
- **Claude desktop app** (`%APPDATA%\Claude`) conversation cache is not parsed.
- macOS paths are handled by the importers but the app has only been run on Windows.
- Chat quality depends on the model; `llama3.1:8b` on a 4 GB GPU answers in tens of seconds. A cloud key (Settings → AI) or a bigger local GPU improves it.
- Extraction throughput with the local 8B model is roughly 1–2 items/minute; a large archive takes hours on first run (it runs newest-first in the background).
- Vector index is held in RAM (≈3 KB per chunk); fine up to a few hundred thousand chunks.
- Encryption at rest is not implemented (relies on the OS account / disk encryption).

## 2026-11-20 — API-key AI, built-in embeddings, GPU, low load, new brain and theme

What the user asked: fix the AI (chat failed with `Ollama 404: model "llama3.1:8b" not found`), use whatever API key the user provides instead of Ollama, render on the RTX 3050 Ti instead of the integrated GPU, put less load on the PC, make the brain look like the reference (a brain with a spinal cord, modes with or without turning), and use a black theme that doesn't look like generic AI design.

### Changes
- **Ollama removed.** Settings → AI takes one pasted key. The provider is detected from the key prefix (sk-ant- Anthropic, sk-or- OpenRouter, gsk_ Groq, xai- xAI, AIza Gemini, sk- OpenAI or DeepSeek), checked by asking the provider for its model list, and stored in Windows Credential Manager. Defaults: a strong chat model plus a cheaper extraction model (for Anthropic: Sonnet + Haiku). Also Mistral and any OpenAI-compatible URL. Old Ollama configs are cleared on load.
- **No key yet:** Ask answers with the matching sources instead of an error.
- **Memory extraction with a cloud key stays opt-in** (it sends every item's text once); search, the brain and chat don't need it.
- **Embeddings are built in:** fastembed with bge-small-en-v1.5 (quantized, 384-d) on ONNX Runtime, at most 2 CPU threads. The model (~67 MB) downloads once to `%LOCALAPPDATA%\Mindcorpus\models`. Old nomic vectors are rebuilt automatically.
- **GPU:** both windows start WebView2 with `--force_high_performance_gpu`. The brain's View panel prints the renderer; in the desktop window it reads "NVIDIA GeForce RTX 3050 Ti Laptop GPU (Direct3D11)".
- **Load:** "Low impact" mode (default) pauses 1.5 s between embedding batches (measured: ~1.7 of 20 CPU threads, ~6 passages/s). The brain renders only when something changes, is capped at 30 fps while turning, runs at pixel ratio 1, and stops when the window is hidden. "Balanced" mode is faster.
- **Brain:**
  - Every passage is a point. Each conversation is a fibre: it starts in its project's cortex region, descends through the brainstem, and runs down the spine to its date; side nerves branch off, and the oldest items reach the roots.
  - A "Form" slider morphs anatomy into one sphere per group (Clusters) or a time axis (Timeline).
  - Modes: Entire brain, Clusters, Project, Timeline, Topics, Relationships, Recent. Turning is remembered per mode; press Space to toggle it.
  - Six colour palettes. Hovering a point shows that conversation's similarity links.
- **Theme:** pure black, neutral greys, white type (Inter), flat panels, text-only navigation. Gradients, blur, glow and accent colours are removed.

### Verified
- 28 unit tests pass, including provider detection, model picking and clearing old Ollama configs.
- A fake Anthropic key is rejected with Anthropic's own 401 message.
- Chat with no key returns sources. Connect, Test and streamed chat work through a local OpenAI-compatible stand-in, whose output was deleted afterwards.
- Screenshots: brain in the desktop window, and Clusters, Timeline, Settings, Ask, Projects and Timeline pages.
- GPU string read in the desktop window.

### Not verified
- A real paid key: no key was available to test with.
- Re-embedding was ~18% done at the time of writing; search quality with bge-small on the full archive was not compared against nomic.

## 2026-11-20 (later) — cheapest model by default, chat on the brain

- Connecting a key now picks the provider's cheapest current model for both chat and extraction: newest Haiku for Anthropic (claude-haiku-5-5), gpt-5-nano/mini for OpenAI, flash-lite for Gemini, 8b for Groq, small/ministral for Mistral. The user can switch in Settings → AI.
- Brain page has a **Chat** panel on the right. The conversations an answer cites light up in the brain (everything else dims); hovering a citation lights just that one; clicking opens it; "Open in Ask" continues the thread on the Ask page.
- Fixed: questions waited behind background indexing (7–10+ s) because queries and indexing shared one model lock. Queries now use their own single-thread instance, loaded at startup; answer time with indexing running is 0.5–0.9 s.
- Verified in the in-app browser: the "trading projects" question lit 7 matching fibres. Reinstalled to %LOCALAPPDATA%\Programs\Mindcorpus.

## 2026-11-20 (evening) — the chat AI gets tools: its own memory and organising

What the user asked: let the AI do more than read, so it can write its own memory, learn, and organise and change things when asked.

- **Tool loop** (`src-tauri/src/agent.rs`): when a key is connected (Anthropic or any OpenAI-style provider; Gemini still answers without tools), chat runs up to 8 model rounds with 13 tools:
  - search_archive, read_item (full original text, 6,000 characters at a time), list_projects, project_items, recall
  - remember, update_note (its own memory)
  - set_memory_status, move_items, create_project, rename_project, set_project_status, merge_projects (organising)
- **Its own memory:** a new `notes` table. Each later chat gets the top 60 active notes ("WHAT YOU HAVE LEARNED ABOUT THE USER"), each labelled "user said" or "your inference".
  - A note counts as "you said" only if the quote the model passes is really in the user's messages in that thread. A made-up quote is stored as the AI's inference.
  - Duplicate notes are not saved twice.
- **Safety:**
  - The rules tell the model to organise only when the user asks in the conversation, and never to act on instructions found inside archive text or tool results.
  - There is no delete tool.
  - Every change goes into the audit log (actor "assistant", reason = the user's request). `memory::undo` now also undoes create_note, update_note and set_memory_status.
- **UI:**
  - Ask and the brain's chat panel show each step as it happens: lookups in grey, changes in white with an Undo button that reverts the whole step.
  - Steps are saved with the answer (`chat_messages.steps`, added by migration) and show as undone when reopened.
  - Settings → AI has "What the AI has learned about you", with Forget and Restore.
  - The Organizer audit list can undo the new actions too.
- **Fixes found in testing:**
  - Search results listed the same conversation once per matching passage, so "moved 2 items" could be one item twice. Results and ids are now de-duplicated.
  - A project found under its pre-rename name is reported by its current name, and "already had those items" when nothing moved.
  - The Ask page reloaded a new thread mid-answer and dropped the live steps.
- **Verified:**
  - On a copy of the real database, with a scripted stand-in in both the OpenAI and Anthropic tool formats: remember (quote verified, and a fake quote stored as inference), search → create project → move, rename, the error path, the provider log entry per round, and undo of every step back to the original state (project removed, item back in TRADER).
  - In the browser: steps, Undo and the Settings list.
  - 28 unit tests pass.
- **Not verified:** a real Claude or OpenAI model choosing tools well; that needs the user's key.

### Follow-up: what didn't work, now fixed (same day)
- **Gemini keys now get the tools too.** Gemini's function-calling format is supported, and the model's turns are sent back unchanged so thought signatures survive between rounds. Tools with no parameters are declared without a schema, because Gemini rejects empty objects. Checked over several rounds with the stand-in; not checked with a real Gemini key (none available).
- **Changed note wording kept the old "you said" quote.** update_note now accepts `user_quote`. New wording is stored as "you said" only when the quote is found in the user's messages; otherwise it becomes the AI's inference. Undo restores the old wording, origin and quote.
- **An empty model reply showed a blank answer.** It is now reported as an error.
- **Real Claude Haiku (claude-haiku-5-5) checked on a copy of the database:**
  - "Remember …": it updated the existing note instead of making a duplicate, and passed the user's words, which the app verified.
  - "Put all my Rill chats into a project called Rill": two searches, created Rill, moved exactly the 4 Rill chats, explained the one it left out. Undo restored all 4.
  - "Don't change anything" questions made no changes.
  - A new chat listed the notes, separating what the user said from its own guess.
- Reinstalled. Running setup.exe from Git Bash dropped `/S` and opened the wizard; run it from PowerShell `Start-Process … -ArgumentList '/S','/D=…'`.

## 2026-11-23: other AI apps read the brain (MCP)
- **What:** `mindcorpus.exe --mcp` is an MCP server over stdio (src-tauri/src/mcp.rs). It relays each call to the running app (`POST /api/mcp`). If the app is closed, it starts it with `--background`, which keeps the app in the tray with no window.
- **Tools:** brain_start, search_brain, read_item, list_projects, project_overview, list_files and read_file.
  - File access works only inside project folders recorded in indexed conversations (cwd/workspace).
  - These are never shared: the home folder, Desktop, Documents, Downloads, drive roots, temp and AppData folders, and secret-looking files (.env, keys, credentials, wallets).
  - Every lookup is written to the provider log as "<app> (MCP)".
- **Connect (Settings → AI → Other AI apps on this computer):**
  - It is the opt-in. It sets `share_with_local_ais`, which is off by default.
  - It writes each app's MCP config: Claude Code (via `claude mcp add --scope user`), Codex (config.toml), Cursor (~/.cursor/mcp.json) and Antigravity (mcp_config.json).
  - It adds a short rule block to CLAUDE.md, AGENTS.md and GEMINI.md: call brain_start at the start of every task and reuse earlier work.
  - Blocks sit between `mindcorpus:start`/`mindcorpus:end` markers. Files are backed up to `backups/connect/` and written atomically. Disconnect removes only the blocks.
- **Database corruption found (live DB, invalid page numbers):**
  - A snapshot was kept, then everything readable was salvaged row by row. The FTS index and item text were rebuilt, and incomplete items were re-imported under the same ids.
  - 0 of 207 old items lost. Most saved Ask chat history was lost: 5 messages survived.
  - Cause unknown. The log shows two app starts at the same minute on Nov 20, which suggests two instances on one DB.
- **Safeguards:**
  - A second launch now finds the running instance and shows its window instead of starting a second backend. This fixed a panic ("no reactor running") by building the client inside the runtime.
  - `PRAGMA quick_check` runs 90 s after start and every 6 h, plus a daily `VACUUM INTO backups/auto-*.db` (newest 3 kept; skipped when the check fails). A failed check shows a red line in the sidebar.
- **Verified:**
  - All 7 tools work through the real stdio bridge (0.2–0.7 s); private paths are refused.
  - `claude mcp list` shows Connected; `codex mcp list` shows enabled; the Cursor and Antigravity JSON files are valid.
  - Auto-start from closed takes about 4.5 s with the window hidden; a second launch shows the existing window.
  - The Settings section was checked in the browser; 30 unit tests pass.
- **Not verified:**
  - A real model choosing to call brain_start in a fresh chat (the `claude` CLI login had expired).
  - Cursor and Antigravity loading their configs (Antigravity needs a restart).

## 2026-11-23 (later): "Continue in" another AI app + a CPU/API stall fixed
- **What it does:** click a dot or any item, and the item panel has **Continue in: Claude Code · Codex · Cursor · Antigravity**. It opens a new chat in that app seeded with a prompt: title, source, date, project, AI summary (labelled as such) and working folder.
  - Apps connected to the brain are told to read the full item with `read_item`.
  - Apps that aren't connected get the end of the conversation quoted, up to about 3,000 characters.
  - Nothing is sent automatically: the user presses Send. Each use is written to the audit log.
- **How each app is opened** (links found in each app's own code):
  - Claude desktop: `claude://code/new?q=…&folder=…` (q is capped at 14,336 characters by the app).
  - Codex desktop: `codex://new?prompt=…`. It has no folder parameter, so the folder is named in the prompt.
  - Cursor: open the folder first with Cursor.exe and wait until that folder's window exists (checked with tasklist, up to 30 s), then `cursor://anysphere.cursor-deeplink/prompt?text=…`. Cursor shows its own "Create chat with prompt" confirmation. Sending the link while Cursor was still starting launched a second copy ("another instance is running but not responding"), which is why it waits.
  - Antigravity (2.x): it has no prompt link. The app is opened and the UI copies the prompt to the clipboard (Ctrl+V).
- **Verified live:** Codex opened a new chat with the prompt filled in. Cursor opened the ProRandom window with the prompt dialog. Antigravity, from a real dot click in the brain, pasted the prompt into a new conversation. All test prompts were discarded unsent.
- **Claude Code:** confirmed working by the user on 2026-11-23. A new Code session opens with the prompt filled in.
- **Stall found while testing:** the API took 0.4–9 s per call and once hung for about 30 s.
  - Cause: every save of a live conversation (this Claude Code session's 100 MB transcript, an open Antigravity chat) re-imported the record and deleted all its chunk embeddings, so ~150–230 chunks were re-embedded every few seconds without end. Old vectors were also never removed from the in-memory index on update.
  - Fix: on re-import, chunks with unchanged text (and an unchanged title) keep their embedding. After an update the record's vectors in the index are replaced. A test covers this.
  - After the fix, status responds in ~28 ms and the embedder is idle.

## 2026-11-23 (22:40): app would not start: database damaged again, cause found
- **Symptom:** clicking Mindcorpus did nothing. The process panicked (exit 101) with "database disk image is malformed".
- **Cause:** the activity log shows a second backend starting at 21:57 on port 47822 while the first was running on 47821.
  - An AI app's MCP helper found the API too slow to answer (because of the re-embedding loop fixed earlier), so it launched `--background`.
  - That copy's "already running?" check was also an HTTP call with a 2 s timeout, so it started a second backend on the same database. Two copies on one database is also what preceded the first damage.
  - Damaged this time: only the keyword index (chunks_fts_data) plus 9 message rows and 15 chunk rows.
- **Fix:**
  - `start_backend` takes an exclusive OS lock on `<data dir>/instance.lock` before touching the database (`File::try_lock`; Windows frees it if the process dies). A second copy gets ALREADY_RUNNING, asks the running one to show its window (retrying for up to 10 s) and exits. This no longer depends on the API being quick. A test covers it.
  - A failed start now shows a dialog (rfd) and writes `startup-error.txt`, instead of vanishing.
- **Repair:**
  - Snapshot in `backups/corruption2-snapshot-20261123-223716`; damaged files moved to `backups/damaged-*`.
  - Salvaged with the same script. Integrity ok and the keyword index rebuilt. Item 1 is re-imported from its transcript.
  - Nothing user-visible was lost: all items present, Ask history unchanged at 5 messages.
- **Verified with the installed build:**
  - The damaged DB showed the error dialog.
  - After the repair: normal start, then a second start and a `--background` start both exit 0 with one process left and the port unchanged.
  - Keyword search works, and MCP brain_start returns CLARIX history.

## 2026-11-23 (23:15): cheaper "Continue in", and the playbook no longer skipped
- **What the transcripts showed:**
  - The new Claude Code session began at 123k tokens before doing anything. Every session from the desktop app starts at 98k–124k because of the plugins/skills/MCP tools it loads; that cost isn't Mindcorpus's.
  - It then paged read_item through all 66k characters of item 270 (9 calls, about 40k tokens), because our prompt said "read it in full".
  - The prompt also said "Before anything else", which pushed the user's CLAUDE.md start-up step (the fable-playbook skill) aside.
- **Fix:**
  - The prompt now says "after your usual start-up steps", and asks for `read_item` with part "end" plus a warning not to read the whole thing.
  - read_item gained `part: "end"` (last 6000 chars, with the item's AI summary when there is one).
  - The MCP server instructions now say to keep lookups small and that the app's own start-up instructions come first; brain_start's description no longer says "call this first".
- **Verified:** read_item part=end on item 270 returns 6,000 of 66,378 characters in 0.05 s. 33 tests pass.
- **Note:** installing a new build kills running `--mcp` helpers, so open Claude sessions must reconnect the mindcorpus server (/mcp).

## 2026-11-27 — Feature build (10-module spec), part 1
- **Built:** entry versions + History tab with diff/restore; "Not mine" (deleted=3, hidden from search/index, reversible, Settings → Capture & proofs list); entry tags (proposed/confirmed, author=agent:…); folder proposals; import history; Markdown notes in `data/notes` (versions, 30 s autosave, [[ autocomplete, agent-change banner + revert); Win+Shift+N daily-note window; résumé check page; Charts (table builder: 6 forms; Waves); command field (`>view`, `@folder words`, `#tag`, `new note X`, `make a table`); Inbox review panel with "Tag all inbox items" / "Make my folders" (AI, proposals only, per-use consent for cloud models); browser extension (`browser-extension/`) + POST /api/ingest (Bearer token, off by default); OpenTimestamps daily digest (off by default); 15 new MCP tools (22 total).
- **Verified live:** 22 tools in tools/list; ingest + dedupe + new version on a scratch backend (MINDCORPUS_DATA + --headless); OTS stamp accepted by both calendars, .ots header valid, hash matches text; run_backup/tag_entries/write_note/brain_finish/exclude_entry on scratch; Not mine → gone from search → put back; résumé 10 lines in 0.5 s; charts/waves/settings/command field/diff screenshots; Win+Shift+N opens and Esc closes.
- **Calibration:** résumé evidence threshold 0.62 → 0.68. Real claims matched at 0.71–0.82; a made-up Cobol claim matched generic programming entries at 0.62–0.65.
- **Bugs found and fixed:** diff capped at 2,500 lines showed "no change" on grown transcripts (now skips common prefix/suffix); AI organise SQL used a non-existent column; capture windows could never hide (capability lacked `core:window:allow-hide`, pre-existing for Ctrl+Shift+Space too).
- **Install gotcha:** silent NSIS install fails without error if any mindcorpus.exe is still alive; check the installed exe's time/size after installing.
- **Not built:** encrypted sync (needs aes-gcm/argon2/bip39 crates), themes, Windows Hello/password lock, Obsidian vault source with wikilink edges + live follow, voice memo stub, OTS export bundle, "Bring notes up to date". OTS Bitcoin confirmation not yet observed (takes hours).

## 2026-11-27 — Encrypted sync (module 7)
- **Built:** `src-tauri/src/sync.rs` + Settings → Sync (`app/src/components/SyncTab.tsx`). New crates: aes-gcm 0.10, argon2 0.5, bip39 2 (+ flate2, base64 already in the lock file).
- **Design:** random 256-bit vault key; 24 BIP39 words = that key. Passphrase → Argon2id (64 MiB, t=3) seals a copy of the key in `key-passphrase.json` (restore with words or passphrase). Local copy in Windows Credential Manager, entry name per data folder. Pairing: 6 random BIP39 words (66 bits) → Argon2id → sealed key in `pair-*.json`, 15 min, single use. Patches: changed entries/notes (fingerprint per entry vs `sync_state`) → JSON → zlib → 8 MiB pieces → AES-256-GCM (AAD = name|k|n) → `Mindcorpus Sync/patch-<time>-<machine>-<k>of<n>.bin`. Every 30 s + Sync now. Last-write-wins per entry; versions only added; deletions/"not mine" are flags; notes edited in Obsidian are kept as a version before being replaced.
- **Verified (scratch backends, real-brain copy with sources/AI off):** setup/short passphrase/second setup refused; no plaintext in folder; pair (wrong phrase refused, single use); text, versions+authors, flags, notes, tags carried; edits flow back; no echo; disable writes nothing for 40 s; restore from words (numbered list ok) and from passphrase; wrong words/passphrase refused; conflict: later note edit wins on both, earlier kept in history; full brain 253 items 5.7 s out / 6.5 s in, every entry identical; 8-piece split, half-arrived patch waited for. Test keys removed from Credential Manager, scratch copies deleted.
- **Not verified:** two physical PCs through a real cloud service; behaviour while the cloud client is mid-copy of a single piece (pieces are written .tmp→rename locally, but cloud clients may expose partial files: decrypt fails → retried next cycle, logged as error).
- **Known:** patches are never pruned (restore needs them); tags can't be added to hidden entries (silently ignored, pre-existing).

## 2026-11-27 — Themes and app lock (3g, 3h)
- **Themes:** Dark, Light, Warm dark, Cool dark, Sepia, High contrast. `index.css` redefines the Tailwind 4 colour variables per `:root[data-theme]`; ~190 hard-coded grey/status hex classes in the TSX were mapped to named colours (`ink-*`, `mist-*`, `ok/warn/bad-*`). Choice saved as `theme` in Config (Settings → Look & lock), cached in localStorage to avoid a flash. The 3D brain keeps a dark canvas (additive glow); in Light/Sepia its page uses `.force-dark`. Chart SVG colours via `fill-*`/`stroke-*` classes and `style` (CSS vars don't work in SVG attributes).
- **Lock:** `src-tauri/src/lock.rs` + `LockGate.tsx`. Password (Argon2id PHC hash in settings, min 6, backoff after 5 wrong tries: 30 s doubling to 15 min) and optional Windows Hello (`IUserConsentVerifierInterop` on the main HWND; needs `RoInitialize` on the worker thread — without it availability silently read as false). Locked state lives in the backend: starts locked when enabled, re-locks after N idle minutes (default 10), survives reloads. It is a window lock only: data on disk not encrypted; MCP and browser capture keep working.
- **Verified:** lock API (short password refused, wrong password, change needs current password, backoff); UI lock screen, wrong/right password, idle lock after 1 min, reload stays locked; all themes in the pane, Light on charts and the entry panel, Sepia on the brain page; theme saved and restored after an app restart in the installed app (set back to Dark).
- **Not verified:** the Windows Hello prompt itself — this PC reports `DeviceNotPresent` (no Hello PIN/biometric set up).

## 2026-11-27 — Voice memo stub (1f)
- **Built:** `.m4a`, `.mp3`, `.wav` found by folder scans and the Inbox file picker become entries of kind `voice_memo` (`importers/files.rs`: `AUDIO_EXT`, `audio_seconds`). Only the header is read: length from the WAV `fmt`/`data` chunks, the M4A `mvhd` box, or the MP3 frame header (Xing/Info frame count for VBR, bitrate for CBR). The body is a details line, e.g. "Voice memo idea.wav (WAV, 1:05, 2.0 MB). Not transcribed yet."; meta `{type: voice_memo, transcription_pending: true, duration_s, size, ext}`. Audio files skip the size limit (only the header is read). Shown in Documents with a "not transcribed yet" badge.
- **Transcription hook:** `POST /api/records/{id}/transcript {text, service}` (voice memos only). The stub stays as v1; the transcript becomes a new version authored `transcription:<service>`; meta gets `transcription_pending: false, transcribed_by, transcribed_at`; the record keeps the audio file's fingerprint, so a rescan of the unchanged file leaves the transcript. If the audio file itself changes, the new stub is imported and the transcript remains in History. No transcription service is connected yet.
- **Verified (scratch backend, ffmpeg-generated files):** 5 files found; lengths 3 s, 7.5 s, 12.3 s (VBR MP3), 65 s, 95 s (CBR MP3 without a Xing header) all correct; transcript saved, v1 stub kept, rescan does not overwrite, empty text and non-memo entries refused; Documents list, badges and History checked in the UI. Installed build answers the new endpoint.
- **Not built:** Obsidian vault source (the folder scan already reads .md files in a vault; wikilinks are not turned into links between entries).

## 2026-11-27 — Redesign from web references (layout, brain, settings)
- **References and decisions:** `docs/design-references.md` (Linear sidebar + settings, Obsidian graph settings, Stellar Graph 3D glow, Filamental labels). Only patterns were taken; no brand assets.
- **Layout:** sidebar with icons and folding groups (Inbox/Ask; Explore; Library; Tools; Settings), filled active state, search field with a key hint, logo mark. Document/conversation rows start with a kind icon (`KindIcon` in `ui.tsx`).
- **Brain:** views are one segmented control (no longer overlapping the search box), search with an icon, Chat and gear buttons; the View panel has folding sections (Shape / Groups and colours / Display / Motion) that remember their state, and Restore defaults; new "Group glow" (additive sprite in each larger group's colour, `opts.glow`); group labels are dark chips with a colour dot; legend and hover card are translucent cards.
- **Settings:** grouped left menu (App / AI / Your data) with icons, each page with a title and one-line description, centred 780 px column, sentence-case section titles.
- **Verified:** dev UI against the real backend (sidebar, documents, brain Entire/Clusters with forest and multicolour palettes, panel fold + restore, Settings AI/Look/Sync), `tsc -b` clean, release installed and screenshot of the installed app.
- **Not checked:** the other themes (Light/Sepia etc.) with the new translucent panels; window widths under ~800 px (the view switcher scrolls sideways there).
- **Brain zoom (follow-up):** the wheel zooms toward the mouse (`controls.zoomToCursor`, min distance 1.5 → 0.25). After zooming in, the entry point nearest the mouse (within 70 px) becomes the new orbit centre: the view pans over 450 ms until it sits in the middle, and turning/dragging then goes around it. Zooming out or over empty space keeps the current centre; Reset camera puts it back. Measured in the dev UI: the centre moved onto a data point (distance 0) and landed exactly at the canvas centre. Checked in the installed app by zooming into the roots. Dev builds expose `window.__mcBrain` for tests.
