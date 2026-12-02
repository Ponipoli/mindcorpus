//! Sources, scanning, file watching and the embedding worker.
use crate::ai::Config;
use crate::importers::{ai_exports, antigravity, bookmarks, claude_code, codex, files, Parsed};
use crate::ingest::{self, Outcome};
use crate::state::AppState;
use crate::util::{blob_to_vec, normalize, now_ms, vec_to_blob};
use anyhow::{bail, Result};
use notify::{RecursiveMode, Watcher};
use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, Clone, Serialize)]
pub struct Source {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub path: Option<String>,
    pub enabled: bool,
    pub status: String,
    pub error: Option<String>,
    pub last_scan_at: Option<i64>,
    pub created_at: i64,
    pub records: i64,
}

pub fn list_sources(st: &AppState) -> Result<Vec<Source>> {
    st.db.read(|c| {
        let mut s = c.prepare(
            "SELECT s.id,s.kind,s.name,s.path,s.enabled,s.status,s.error,s.last_scan_at,s.created_at,
             (SELECT COUNT(*) FROM records r WHERE r.source_id=s.id AND r.deleted=0) FROM sources s ORDER BY s.created_at",
        )?;
        let rows = s.query_map([], |r| {
            Ok(Source {
                id: r.get(0)?,
                kind: r.get(1)?,
                name: r.get(2)?,
                path: r.get(3)?,
                enabled: r.get::<_, i64>(4)? == 1,
                status: r.get(5)?,
                error: r.get(6)?,
                last_scan_at: r.get(7)?,
                created_at: r.get(8)?,
                records: r.get(9)?,
            })
        })?;
        Ok(rows.flatten().collect())
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct Detected {
    pub kind: String,
    pub name: String,
    pub path: String,
    pub items: usize,
    pub connected: bool,
    pub note: String,
}

/// Find AI tools and browsers on this computer that have readable local history.
pub fn detect(st: &AppState) -> Vec<Detected> {
    let existing: HashSet<(String, String)> = list_sources(st).unwrap_or_default().into_iter().map(|s| (s.kind, s.path.unwrap_or_default())).collect();
    let mut out = Vec::new();
    let mut push = |kind: &str, name: &str, path: PathBuf, items: usize, note: &str| {
        let p = path.to_string_lossy().to_string();
        out.push(Detected { connected: existing.contains(&(kind.to_string(), p.clone())), kind: kind.into(), name: name.into(), path: p, items, note: note.into() });
    };
    if let Some(r) = claude_code::default_root() {
        push("claude_code", "Claude Code", r.clone(), claude_code::list_files(&r).len(), "Session logs in ~/.claude/projects (prompts and replies; tool output skipped)");
    }
    if let Some(r) = codex::default_root() {
        push("codex", "OpenAI Codex", r.clone(), codex::list_files(&r).len(), "Rollout logs in ~/.codex/sessions");
    }
    if let Some(r) = antigravity::default_db() {
        push("antigravity", "Gemini (Antigravity)", r, 0, "Read-only copy of Antigravity's local conversation index");
    }
    for (b, p) in bookmarks::candidates() {
        push("chrome_bookmarks", &format!("{b} bookmarks"), p, 0, "Bookmarks file only; passwords, cookies and history are never read");
    }
    out
}

pub fn add_source(st: &AppState, kind: &str, name: &str, path: Option<&str>) -> Result<String> {
    if let Some(p) = path {
        if !Path::new(p).exists() {
            bail!("path does not exist: {p}");
        }
        if files::is_sensitive(Path::new(p)) {
            bail!("refusing to index a credential/secret location: {p}");
        }
    }
    let id = uuid::Uuid::new_v4().to_string();
    st.db.write(|c| {
        if let Some(existing) = c
            .query_row("SELECT id FROM sources WHERE kind=?1 AND COALESCE(path,'')=COALESCE(?2,'')", params![kind, path], |r| r.get::<_, String>(0))
            .optional()?
        {
            return Ok(existing);
        }
        c.execute("INSERT INTO sources(id,kind,name,path,enabled,created_at) VALUES(?1,?2,?3,?4,1,?5)", params![id, kind, name, path, now_ms()])?;
        Ok(id.clone())
    })
}

fn set_status(st: &AppState, id: &str, status: &str, err: Option<&str>) {
    let _ = st.db.write(|c| {
        if status == "idle" {
            c.execute("UPDATE sources SET status=?1, error=?2, last_scan_at=?3 WHERE id=?4", params![status, err, now_ms(), id])?;
        } else {
            c.execute("UPDATE sources SET status=?1, error=?2 WHERE id=?3", params![status, err, id])?;
        }
        Ok(())
    });
}

fn file_sig(p: &Path) -> Option<(i64, i64)> {
    let m = std::fs::metadata(p).ok()?;
    let mt = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as i64;
    Some((mt, m.len() as i64))
}

fn unchanged(st: &AppState, p: &Path) -> bool {
    let Some((mt, sz)) = file_sig(p) else { return false };
    let key = p.to_string_lossy().to_string();
    st.db
        .read(|c| Ok(c.query_row("SELECT mtime,size FROM file_state WHERE path=?1", [&key], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))).optional()?))
        .ok()
        .flatten()
        == Some((mt, sz))
}

fn remember(st: &AppState, source: &str, p: &Path, uid: Option<&str>) {
    if let Some((mt, sz)) = file_sig(p) {
        let _ = st.db.write(|c| {
            c.execute(
                "INSERT INTO file_state(path,source_id,mtime,size,uid) VALUES(?1,?2,?3,?4,?5) ON CONFLICT(path) DO UPDATE SET mtime=excluded.mtime,size=excluded.size,uid=excluded.uid,source_id=excluded.source_id",
                params![p.to_string_lossy(), source, mt, sz, uid],
            )?;
            Ok(())
        });
    }
}

#[derive(Default, Debug, Clone, Serialize)]
pub struct ScanReport {
    pub seen: usize,
    pub inserted: usize,
    pub updated: usize,
    pub unchanged: usize,
    pub duplicates: usize,
    pub renamed: usize,
    pub missing: usize,
    pub errors: usize,
}

impl ScanReport {
    fn count(&mut self, o: Outcome) {
        match o {
            Outcome::Inserted => self.inserted += 1,
            Outcome::Updated => self.updated += 1,
            Outcome::Unchanged => self.unchanged += 1,
            Outcome::Duplicate => self.duplicates += 1,
            Outcome::Renamed => self.renamed += 1,
        }
    }
}

fn store(st: &AppState, src: &Source, p: &Parsed, rep: &mut ScanReport) {
    match st.db.write(|c| ingest::ingest(c, &src.id, &src.kind, p)) {
        Ok((o, id)) => {
            if o == Outcome::Updated {
                // The record's chunks were replaced: drop its old vectors and load the ones kept.
                let kept: Vec<(i64, Vec<u8>)> = st
                    .db
                    .read(|c| {
                        let mut s = c.prepare("SELECT id, embedding FROM chunks WHERE record_id=?1 AND embedding IS NOT NULL")?;
                        let v = s.query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?.flatten().collect();
                        Ok(v)
                    })
                    .unwrap_or_default();
                let mut idx = st.index.write();
                idx.remove_record(id);
                for (cid, b) in kept {
                    idx.add(cid, id, &blob_to_vec(&b));
                }
            }
            rep.count(o)
        }
        Err(e) => {
            rep.errors += 1;
            st.db.log("warn", Some(&src.name), &format!("{}: {e}", p.title));
        }
    }
}

pub fn is_excluded(path: &Path, excludes: &[String]) -> bool {
    let p = path.to_string_lossy().to_lowercase().replace('\\', "/");
    excludes.iter().filter(|e| !e.trim().is_empty()).any(|e| {
        let e = e.trim().to_lowercase().replace('\\', "/");
        p.starts_with(&e) || p.contains(&format!("/{}/", e.trim_matches('/')))
    })
}

fn index_one_file(st: &AppState, src: &Source, root: &Path, path: &Path, cfg: &Config, rep: &mut ScanReport) {
    let Some(kind) = files::file_kind(path, cfg.index_code) else { return };
    if files::is_sensitive(path) || is_excluded(path, &cfg.excludes) {
        return;
    }
    if let Ok(m) = std::fs::metadata(path) {
        // voice memos are only read for their header, so their size does not matter
        if kind != "voice_memo" && m.len() > cfg.max_file_mb * 1024 * 1024 {
            return;
        }
    }
    rep.seen += 1;
    if unchanged(st, path) {
        rep.unchanged += 1;
        return;
    }
    match files::parse_file(path, kind, 2 * 1024 * 1024) {
        Ok(mut p) => {
            if p.body.trim().is_empty() {
                remember(st, &src.id, path, None);
                return;
            }
            p.project_hint = files::project_for(path, root);
            store(st, src, &p, rep);
            remember(st, &src.id, path, Some(&p.uid));
        }
        Err(e) => {
            rep.errors += 1;
            remember(st, &src.id, path, None); // don't retry a broken file until it changes
            st.db.log("warn", Some(&src.name), &format!("{}: {e}", path.display()));
        }
    }
}

pub fn walk_folder(root: &Path, excludes: &[String]) -> impl Iterator<Item = PathBuf> {
    let ex = excludes.to_vec();
    walkdir::WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_entry(move |e| {
            if e.depth() == 0 {
                return true;
            }
            let name = e.file_name().to_string_lossy().to_lowercase();
            if e.file_type().is_dir() {
                if files::SKIP_DIRS.contains(&name.as_str()) || name.starts_with('.') || name == "appdata" {
                    return false;
                }
                if files::is_sensitive(&e.path().join("x")) || is_excluded(e.path(), &ex) {
                    return false;
                }
            }
            true
        })
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .map(|e| e.into_path())
}

pub fn scan_source(st: &AppState, src: &Source) -> Result<ScanReport> {
    let cfg = st.config();
    let started = crate::util::now_ms();
    let mut rep = ScanReport::default();
    set_status(st, &src.id, "scanning", None);
    st.progress.lock().insert(src.id.clone(), "scanning".into());
    let result = (|| -> Result<()> {
        let path = src.path.clone().map(PathBuf::from);
        match src.kind.as_str() {
            "folder" => {
                let root = path.ok_or_else(|| anyhow::anyhow!("folder source without path"))?;
                let mut seen_uids = HashSet::new();
                for (i, f) in walk_folder(&root, &cfg.excludes).enumerate() {
                    if st.is_paused(&src.id) {
                        bail!("paused");
                    }
                    index_one_file(st, src, &root, &f, &cfg, &mut rep);
                    seen_uids.insert(format!("file:{}", f.to_string_lossy().to_lowercase().replace('/', "\\")));
                    if i % 200 == 0 {
                        st.progress.lock().insert(src.id.clone(), format!("{} files checked", rep.seen));
                    }
                }
                // records whose file disappeared
                let known: Vec<String> = st.db.read(|c| {
                    let mut s = c.prepare("SELECT uid FROM records WHERE source_id=?1 AND deleted=0 AND uid LIKE 'file:%'")?;
                    let r = s.query_map([&src.id], |r| r.get::<_, String>(0))?.flatten().collect();
                    Ok(r)
                })?;
                for uid in known {
                    if !seen_uids.contains(&uid) && !Path::new(&uid[5..]).exists() {
                        st.db.write(|c| ingest::mark_missing(c, &uid))?;
                        rep.missing += 1;
                    }
                }
            }
            "claude_code" | "codex" => {
                let root = path.ok_or_else(|| anyhow::anyhow!("no path"))?;
                let mut list = if src.kind == "codex" { codex::list_files(&root) } else { claude_code::list_files(&root) };
                // newest first so recent work is searchable soonest
                list.sort_by_key(|p| std::cmp::Reverse(file_sig(p).map(|x| x.0).unwrap_or(0)));
                for (i, f) in list.iter().enumerate() {
                    if st.is_paused(&src.id) {
                        bail!("paused");
                    }
                    rep.seen += 1;
                    if unchanged(st, f) {
                        rep.unchanged += 1;
                        continue;
                    }
                    let parsed = if src.kind == "codex" { codex::parse_file(f) } else { claude_code::parse_file(f) };
                    match parsed {
                        Ok(Some(p)) => {
                            store(st, src, &p, &mut rep);
                            remember(st, &src.id, f, Some(&p.uid));
                        }
                        Ok(None) => remember(st, &src.id, f, None),
                        Err(e) => {
                            rep.errors += 1;
                            st.db.log("warn", Some(&src.name), &format!("{}: {e}", f.display()));
                        }
                    }
                    if i % 20 == 0 {
                        st.progress.lock().insert(src.id.clone(), format!("{}/{} sessions", i + 1, list.len()));
                    }
                }
            }
            "antigravity" => {
                let p = path.ok_or_else(|| anyhow::anyhow!("no path"))?;
                if !unchanged(st, &p) {
                    for r in antigravity::parse_all(&p)? {
                        rep.seen += 1;
                        store(st, src, &r, &mut rep);
                    }
                    remember(st, &src.id, &p, None);
                }
            }
            "chrome_bookmarks" => {
                let p = path.ok_or_else(|| anyhow::anyhow!("no path"))?;
                if !unchanged(st, &p) {
                    for r in bookmarks::parse(&p, &src.name)? {
                        rep.seen += 1;
                        store(st, src, &r, &mut rep);
                    }
                    remember(st, &src.id, &p, None);
                }
            }
            "chatgpt_export" | "claude_export" | "gemini_takeout" | "ai_export" => {
                let p = path.ok_or_else(|| anyhow::anyhow!("no path"))?;
                let (_, recs) = ai_exports::parse_any(&p)?;
                for r in recs {
                    rep.seen += 1;
                    store(st, src, &r, &mut rep);
                }
            }
            "capture" => {}
            k => bail!("unknown source kind {k}"),
        }
        Ok(())
    })();
    st.progress.lock().remove(&src.id);
    match &result {
        Ok(_) => {
            set_status(st, &src.id, "idle", None);
            if rep.inserted + rep.missing + rep.renamed > 0 || rep.errors > 0 || rep.updated > 2 {
                st.db.log(
                    "info",
                    Some(&src.name),
                    &format!("scan: {} new, {} updated, {} unchanged, {} duplicates, {} moved, {} missing, {} errors", rep.inserted, rep.updated, rep.unchanged, rep.duplicates, rep.renamed, rep.missing, rep.errors),
                );
            }
            st.wake_workers();
        }
        Err(e) if e.to_string() == "paused" => set_status(st, &src.id, "paused", None),
        Err(e) => {
            set_status(st, &src.id, "error", Some(&e.to_string()));
            st.db.log("error", Some(&src.name), &e.to_string());
        }
    }
    // Import history: every run that brought something in (or failed) is recorded.
    if rep.inserted + rep.updated + rep.errors > 0 || result.is_err() {
        let what = src.path.clone().unwrap_or_else(|| src.name.clone());
        let errs = rep.errors + result.is_err() as usize;
        let _ = st.db.write(|c| {
            let id = crate::brainx::start_run(c, &src.kind, &what)?;
            c.execute("UPDATE bring_in_history SET started_at=?1 WHERE id=?2", rusqlite::params![started, id])?;
            crate::brainx::finish_run(c, id, rep.inserted, rep.updated, errs)
        });
    }
    result.map(|_| rep)
}

/// Import an official export file (ChatGPT / Claude / Gemini) as its own source.
pub fn import_export(st: &AppState, path: &str) -> Result<(String, ScanReport)> {
    let p = Path::new(path);
    let (kinds, _) = ai_exports::parse_any(p)?; // validate first
    let kind = match kinds.as_str() {
        "chatgpt" => "chatgpt_export",
        "claude" => "claude_export",
        "gemini" => "gemini_takeout",
        _ => "ai_export",
    };
    let name = match kind {
        "chatgpt_export" => "ChatGPT export",
        "claude_export" => "Claude export",
        "gemini_takeout" => "Gemini Takeout",
        _ => "AI export",
    };
    let id = add_source(st, kind, name, Some(path))?;
    let src = list_sources(st)?.into_iter().find(|s| s.id == id).unwrap();
    let rep = scan_source(st, &src)?;
    Ok((kinds, rep))
}

pub fn scan_all(st: &AppState) {
    for s in list_sources(st).unwrap_or_default() {
        if s.enabled && s.kind != "capture" {
            let _ = scan_source(st, &s);
        }
    }
}

// ---------------- watching ----------------

pub fn start_watcher(st: Arc<AppState>) {
    std::thread::spawn(move || {
        let (tx, rx) = std::sync::mpsc::channel::<notify::Result<notify::Event>>();
        let mut watcher = match notify::recommended_watcher(tx) {
            Ok(w) => w,
            Err(e) => {
                st.db.log("error", Some("watcher"), &format!("file watcher unavailable: {e}"));
                return;
            }
        };
        let mut watched: HashMap<PathBuf, String> = HashMap::new();
        let mut pending: HashMap<String, HashSet<PathBuf>> = HashMap::new();
        let mut last_flush = std::time::Instant::now();
        let mut last_sync = std::time::Instant::now() - std::time::Duration::from_secs(60);
        loop {
            // keep the watch list in sync with sources
            if last_sync.elapsed().as_secs() >= 5 {
                last_sync = std::time::Instant::now();
                let sources = list_sources(&st).unwrap_or_default();
                let mut want: HashMap<PathBuf, String> = HashMap::new();
                for s in sources.iter().filter(|s| s.enabled && !st.is_paused(&s.id)) {
                    if let Some(p) = &s.path {
                        let p = PathBuf::from(p);
                        let target = if p.is_file() { p.parent().map(|x| x.to_path_buf()).unwrap_or(p) } else { p };
                        want.insert(target, s.id.clone());
                    }
                }
                for p in watched.keys().cloned().collect::<Vec<_>>() {
                    if !want.contains_key(&p) {
                        let _ = watcher.unwatch(&p);
                        watched.remove(&p);
                    }
                }
                for (p, id) in want {
                    if !watched.contains_key(&p) {
                        let mode = if p.join("Bookmarks").exists() || p.ends_with("antigravity") { RecursiveMode::NonRecursive } else { RecursiveMode::Recursive };
                        if watcher.watch(&p, mode).is_ok() {
                            watched.insert(p, id);
                        }
                    }
                }
            }
            if let Ok(Ok(ev)) = rx.recv_timeout(std::time::Duration::from_millis(500)) {
                for p in ev.paths {
                    if let Some((_, sid)) = watched.iter().filter(|(root, _)| p.starts_with(root)).max_by_key(|(root, _)| root.as_os_str().len()) {
                        pending.entry(sid.clone()).or_default().insert(p);
                    }
                }
            }
            if !pending.is_empty() && last_flush.elapsed().as_secs() >= 3 {
                last_flush = std::time::Instant::now();
                let batch = std::mem::take(&mut pending);
                let sources = list_sources(&st).unwrap_or_default();
                let cfg = st.config();
                for (sid, paths) in batch {
                    let Some(src) = sources.iter().find(|s| s.id == sid) else { continue };
                    if src.kind == "folder" {
                        let root = PathBuf::from(src.path.clone().unwrap_or_default());
                        let mut rep = ScanReport::default();
                        for p in paths {
                            let skip = p.components().any(|c| {
                                let n = c.as_os_str().to_string_lossy().to_lowercase();
                                files::SKIP_DIRS.contains(&n.as_str()) || (n.starts_with('.') && n.len() > 1)
                            });
                            if skip {
                                continue;
                            }
                            if p.is_file() {
                                index_one_file(&st, src, &root, &p, &cfg, &mut rep);
                            } else if !p.exists() {
                                let uid = format!("file:{}", p.to_string_lossy().to_lowercase().replace('/', "\\"));
                                let _ = st.db.write(|c| ingest::mark_missing(c, &uid));
                                rep.missing += 1;
                            }
                        }
                        if rep.inserted + rep.updated + rep.missing + rep.renamed > 0 {
                            st.db.log("info", Some(&src.name), &format!("watch: {} new, {} updated, {} moved, {} missing", rep.inserted, rep.updated, rep.renamed, rep.missing));
                            st.wake_workers();
                        }
                    } else {
                        let _ = scan_source(&st, src);
                    }
                }
            }
        }
    });
}

// ---------------- embeddings ----------------

pub async fn embed_worker(st: Arc<AppState>) {
    loop {
        let cfg = st.config();
        let pending: Vec<(i64, i64, String, String)> = st
            .db
            .read(|c| {
                let mut s = c.prepare(
                    "SELECT ch.id, ch.record_id, ch.text, r.title FROM chunks ch JOIN records r ON r.id=ch.record_id
                     WHERE ch.embedding IS NULL AND r.deleted=0 ORDER BY COALESCE(r.updated_at, r.created_at) DESC, ch.record_id, ch.idx LIMIT 64",
                )?;
                let r = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.flatten().collect();
                Ok(r)
            })
            .unwrap_or_default();
        if pending.is_empty() {
            finalize_record_vectors(&st);
            st.embed_status.lock().clone_from(&"idle".to_string());
            st.sleep_until_woken(15).await;
            continue;
        }
        let inputs: Vec<String> = pending.iter().map(|p| format!("{}\n{}", p.3, p.2)).collect();
        let _ = &cfg;
        match crate::embed::passages(inputs).await {
            Ok(vecs) => {
                let model = crate::embed::MODEL.to_string();
                let _ = st.db.write(|c| {
                    let tx = c.transaction()?;
                    for (p, v) in pending.iter().zip(&vecs) {
                        tx.execute("UPDATE chunks SET embedding=?1, embed_model=?2 WHERE id=?3", params![vec_to_blob(v), model, p.0])?;
                    }
                    tx.commit()?;
                    Ok(())
                });
                {
                    let mut idx = st.index.write();
                    for (p, v) in pending.iter().zip(&vecs) {
                        idx.add(p.0, p.1, v);
                    }
                }
                *st.embed_status.lock() = "embedding".into();
                finalize_record_vectors(&st);
                // breathe between batches so a big first import never pins the CPU
                tokio::time::sleep(std::time::Duration::from_millis(crate::embed::batch_pause_ms())).await;
            }
            Err(e) => {
                *st.embed_status.lock() = format!("embedding model unavailable: {e}");
                tokio::time::sleep(std::time::Duration::from_secs(60)).await;
            }
        }
    }
}

/// Records whose chunks are all embedded get a record-level vector (mean of chunk vectors).
fn finalize_record_vectors(st: &AppState) {
    let ready: Vec<i64> = st
        .db
        .read(|c| {
            let mut s = c.prepare(
                "SELECT r.id FROM records r WHERE r.embedding IS NULL AND r.deleted=0 AND r.status='new'
                 AND NOT EXISTS (SELECT 1 FROM chunks ch WHERE ch.record_id=r.id AND ch.embedding IS NULL) LIMIT 500",
            )?;
            let r = s.query_map([], |r| r.get(0))?.flatten().collect();
            Ok(r)
        })
        .unwrap_or_default();
    for rid in ready {
        let _ = st.db.write(|c| {
            let mut s = c.prepare("SELECT embedding FROM chunks WHERE record_id=?1 AND embedding IS NOT NULL")?;
            let vs: Vec<Vec<f32>> = s.query_map([rid], |r| r.get::<_, Vec<u8>>(0))?.flatten().map(|b| blob_to_vec(&b)).collect();
            drop(s);
            if vs.is_empty() {
                c.execute("UPDATE records SET status='embedded' WHERE id=?1", [rid])?;
                return Ok(());
            }
            let mut m = vec![0f32; vs[0].len()];
            for v in &vs {
                for (a, b) in m.iter_mut().zip(v) {
                    *a += b;
                }
            }
            normalize(&mut m);
            c.execute("UPDATE records SET embedding=?1, status='embedded' WHERE id=?2", params![vec_to_blob(&m), rid])?;
            Ok(())
        });
    }
}

pub fn parsed_capture(title: &str, text: &str, url: Option<&str>) -> Parsed {
    let now = now_ms();
    Parsed {
        uid: format!("capture:{}", uuid::Uuid::new_v4()),
        kind: "capture".into(),
        title: if title.trim().is_empty() { crate::util::truncate_chars(text.lines().next().unwrap_or("Capture"), 80) } else { title.to_string() },
        url: url.map(String::from),
        created_at: Some(now),
        updated_at: Some(now),
        body: text.to_string(),
        meta: serde_json::json!({"app": "Quick capture"}),
        ..Default::default()
    }
}

pub fn ensure_capture_source(st: &AppState) -> Result<Source> {
    let id = st.db.write(|c| {
        if let Some(id) = c.query_row("SELECT id FROM sources WHERE kind='capture'", [], |r| r.get::<_, String>(0)).optional()? {
            return Ok(id);
        }
        let id = uuid::Uuid::new_v4().to_string();
        c.execute("INSERT INTO sources(id,kind,name,enabled,created_at) VALUES(?1,'capture','Inbox captures',1,?2)", params![id, now_ms()])?;
        Ok(id)
    })?;
    Ok(list_sources(st)?.into_iter().find(|s| s.id == id).unwrap())
}

pub fn capture(st: &AppState, p: &Parsed) -> Result<i64> {
    let src = ensure_capture_source(st)?;
    let (_, id) = st.db.write(|c| ingest::ingest(c, &src.id, "capture", p))?;
    st.wake_workers();
    Ok(id)
}

