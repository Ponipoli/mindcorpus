# Mindcorpus

A local-first desktop app that keeps a searchable, organized memory of your AI conversations, documents and notes, and lets you talk to it.

Everything is stored on your computer (`%LOCALAPPDATA%\Mindcorpus`). Nothing is uploaded unless you pick a cloud model, and every model request is logged under **Settings → Privacy**.

## What it does

| Area | What works |
|---|---|
| **Sources** | Auto-detects and imports **Claude Code** (`~/.claude/projects`), **OpenAI Codex** (`~/.codex/sessions`), **Gemini / Antigravity** (`~/.gemini/antigravity`), Chrome/Edge/Brave **bookmarks**; imports official **ChatGPT, Claude.ai and Gemini Takeout** exports (.json or .zip); indexes any **folders** you add (Markdown, text, PDF, DOCX, HTML, optional source code; images as metadata). |
| **Indexing** | Background file watching, incremental rescans (size/mtime), content-hash dedupe, rename/move detection, deleted-file detection, pause/resume per source, exclusions, a hard block-list for secrets (.ssh, .env, key files, browser password/cookie stores, password managers). |
| **Memory engine** | Every record → chunks → full-text index (SQLite FTS5) + local embeddings (Ollama `nomic-embed-text`). Keyword topics without any model. With a local or cloud model: summary, topics, people, orgs, technologies, products, project, and decisions / ideas / tasks / questions / goals / plans with a **verbatim evidence quote that is checked against the source**. Items are marked *you said* only when the quote is found in your own message; everything else is *AI-inferred*. Originals are never overwritten. |
| **Projects** | Discovered from coding-session working folders, project folders, and names the model finds in 2+ items; name normalization merges "Aether", "Aether02", "Aether V2". Rename, merge, change status, move items; regenerate descriptions. |
| **Search** | Hybrid retrieval (BM25 + vectors, reciprocal-rank fusion) with filters for source, project, kind, date; ⌘/Ctrl-K palette. |
| **Ask your brain** | Retrieval-augmented chat with numbered, clickable citations, follow-up question rewriting, relative-date understanding ("six months ago"), conflict/recency instructions. Providers: Ollama, Anthropic, OpenAI, Gemini, any OpenAI-compatible endpoint. |
| **Brain** | Three.js visualization: records and their passages as glowing points clustered by project/topic/source/month on a brain shape; unsorted material runs down the stem by date. Real similarity links only. Modes: Entire brain, Project, Timeline, Topics, Relationships, Recent. Search lights up matches. |
| **Timeline** | Day / week / month / year, with projects and decisions per period, keyword filter. |
| **Organizer agent** | Periodically creates projects, assigns unsorted items by similarity, flags near-duplicates (deletion only after approval), marks stale projects as unfinished, refreshes summaries. Full audit log with undo. |
| **Capture** | Inbox for notes and web pages, drag-and-drop files onto the window, global shortcut (Ctrl+Shift+Space) opens a capture window, tray icon keeps indexing when the window is closed. |
| **Data** | Backup (consistent `VACUUM INTO` copy), staged restore, full JSONL export, per-record and per-source deletion, privacy dashboard. API keys live in Windows Credential Manager / macOS Keychain. |

## Running

**Linux:** see [README-LINUX.md](README-LINUX.md). `scripts/install-linux.sh` builds the app and installs it into `~/.local`.

Windows: Requirements: Node 20+, Rust (stable, MSVC on Windows), WebView2 (bundled with Windows 11), [Ollama](https://ollama.com) with:

```powershell
ollama pull nomic-embed-text
ollama pull llama3.1:8b
```

Development (desktop window with hot reload):

```powershell
cd mindcorpus\src-tauri
npx --prefix ..\app tauri dev
```

Build an installer (`src-tauri\target\release\bundle\nsis\*.exe`):

```powershell
cd mindcorpus\src-tauri
npx --prefix ..\app tauri build
```

Headless mode (indexer + API only, e.g. to use the UI in a browser at http://localhost:5173 via `npm --prefix app run dev`):

```powershell
mindcorpus\src-tauri\target\debug\mindcorpus.exe --headless
```

Tests: `cargo test --lib` in `src-tauri`.

## Architecture

```
app/          React + TypeScript + Vite + Tailwind + Framer Motion + Three.js (UI)
src-tauri/    Rust: Tauri 2 shell + everything else
  db.rs        SQLite schema (WAL), one writer + reader pool
  importers/   claude_code, codex, antigravity, ai_exports (ChatGPT/Claude/Gemini), files, bookmarks
  ingest.rs    dedupe, rename detection, chunking, FTS, project hints
  indexer.rs   sources, scans, file watcher (notify), embedding worker
  search.rs    in-memory vector index, BM25, hybrid fusion
  memory.rs    extraction pipeline, evidence verification, links, organizer agent, audit/undo
  chat.rs      retrieval-augmented chat
  ai.rs        providers, OS keyring, request log
  api.rs       local HTTP API on 127.0.0.1 (token-protected), used by the UI
```

The UI talks to a local HTTP API (127.0.0.1, random per-install token, CORS limited to the app). This keeps one code path for the desktop window, the capture window and headless/browser use.

**Vector store decision:** embeddings are stored as blobs in SQLite and searched with an in-memory brute-force index (≈30 ms per 100k chunks). LanceDB was rejected for now because its Rust build needs `protoc` and adds a long, fragile Windows build; the `VectorIndex` type is the single place to swap it in when archives grow past a few hundred thousand chunks.

See `DEVLOG.md` for status and known limitations.
