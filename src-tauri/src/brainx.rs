//! Extended brain (2026-11-27): entry versions, proposed tags and filings, "not mine",
//! import history, Markdown notes with versions, timeline and the résumé check.
//!
//! Rules kept here:
//! - The original text is never overwritten or deleted. Every change is a new version row.
//! - Anything an AI adds (tags, filings, note edits) is stored apart, with author = "agent:<name>",
//!   and tags/filings stay "proposed" until the user confirms them in the app.
//! - "Not mine" hides an entry (records.deleted = 3) without deleting anything; it can be undone.
use crate::memory::audit;
use crate::state::AppState;
use crate::util::now_ms;
use anyhow::{anyhow, bail, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::path::PathBuf;

pub const EXCLUDED: i64 = 3;

const SCHEMA_X: &str = r#"
CREATE TABLE IF NOT EXISTS entry_versions (
  id INTEGER PRIMARY KEY,
  record_id INTEGER NOT NULL REFERENCES records(id) ON DELETE CASCADE,
  created_at INTEGER NOT NULL,
  author TEXT NOT NULL,             -- import | user | agent:<name> | sync
  title TEXT,
  body TEXT NOT NULL,
  summary_of_change TEXT
);
CREATE INDEX IF NOT EXISTS entry_versions_rec ON entry_versions(record_id, id);

CREATE TABLE IF NOT EXISTS entry_tags (
  id INTEGER PRIMARY KEY,
  record_id INTEGER NOT NULL REFERENCES records(id) ON DELETE CASCADE,
  tag_name TEXT NOT NULL,
  schema_name TEXT NOT NULL DEFAULT 'default',
  run_id TEXT,
  author TEXT NOT NULL,
  status TEXT NOT NULL DEFAULT 'proposed',   -- proposed | confirmed | rejected
  created_at INTEGER NOT NULL,
  decided_at INTEGER,
  UNIQUE(record_id, tag_name, schema_name)
);
CREATE INDEX IF NOT EXISTS entry_tags_tag ON entry_tags(tag_name, status);

CREATE TABLE IF NOT EXISTS filing_proposals (
  id INTEGER PRIMARY KEY,
  folder TEXT NOT NULL,
  record_ids TEXT NOT NULL,           -- JSON array
  author TEXT NOT NULL,
  reason TEXT,
  status TEXT NOT NULL DEFAULT 'proposed',   -- proposed | accepted | rejected
  created_at INTEGER NOT NULL,
  decided_at INTEGER
);

CREATE TABLE IF NOT EXISTS bring_in_history (
  id INTEGER PRIMARY KEY,
  source TEXT NOT NULL,
  file_or_folder TEXT,
  started_at INTEGER NOT NULL,
  finished_at INTEGER,
  entries_added INTEGER NOT NULL DEFAULT 0,
  entries_updated INTEGER NOT NULL DEFAULT 0,
  errors INTEGER NOT NULL DEFAULT 0,
  status TEXT NOT NULL DEFAULT 'running'
);

CREATE TABLE IF NOT EXISTS md_notes (
  id INTEGER PRIMARY KEY,
  title TEXT NOT NULL UNIQUE COLLATE NOCASE,
  path TEXT NOT NULL,
  record_id INTEGER,                  -- the entry this note is about, if any
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS md_note_versions (
  id INTEGER PRIMARY KEY,
  note_id INTEGER NOT NULL REFERENCES md_notes(id) ON DELETE CASCADE,
  created_at INTEGER NOT NULL,
  author TEXT NOT NULL,               -- user | agent:<name>
  content TEXT NOT NULL,
  instruction TEXT
);
CREATE INDEX IF NOT EXISTS md_note_versions_note ON md_note_versions(note_id, id);
"#;

/// Additive schema changes, in one transaction (rolled back on any error). Never drops anything.
pub fn migrate(conn: &Connection) -> Result<()> {
    conn.execute_batch("BEGIN")?;
    let r = (|| -> Result<()> {
        conn.execute_batch(SCHEMA_X)?;
        conn.execute_batch(crate::sync::SCHEMA)?;
        crate::stamps::migrate(conn)?;
        if conn.prepare("SELECT excluded_at FROM records LIMIT 0").is_err() {
            conn.execute_batch("ALTER TABLE records ADD COLUMN excluded_at INTEGER; ALTER TABLE records ADD COLUMN excluded_reason TEXT;")?;
        }
        // Every existing entry gets its first version: the text exactly as imported.
        conn.execute(
            "INSERT INTO entry_versions(record_id, created_at, author, title, body, summary_of_change)
             SELECT r.id, r.indexed_at, 'import', r.title, rc.body, 'Original, as imported'
             FROM records r JOIN record_content rc ON rc.record_id=r.id
             WHERE r.deleted!=2 AND NOT EXISTS (SELECT 1 FROM entry_versions v WHERE v.record_id=r.id)",
            [],
        )?;
        Ok(())
    })();
    match r {
        Ok(()) => {
            conn.execute_batch("COMMIT")?;
            Ok(())
        }
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(e)
        }
    }
}

// ---------------- versions ----------------

thread_local! {
    /// Set while sync applies a patch: the patch carries the versions itself, so ingest must not add its own.
    pub static SKIP_VERSIONING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Record a new state of an entry. The first version is never touched. For automatic re-imports
/// of a source that keeps growing (a live chat), a recent import version (< 1 h old, not the first)
/// is updated in place so a live conversation doesn't create thousands of copies.
pub fn add_version(c: &Connection, rid: i64, author: &str, title: &str, body: &str, change: &str) -> Result<i64> {
    if SKIP_VERSIONING.with(|f| f.get()) {
        return Ok(0);
    }
    let last: Option<(i64, String, i64, String)> = c
        .query_row("SELECT id, author, created_at, body FROM entry_versions WHERE record_id=?1 ORDER BY id DESC LIMIT 1", [rid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .optional()?;
    let first: Option<i64> = c.query_row("SELECT MIN(id) FROM entry_versions WHERE record_id=?1", [rid], |r| r.get(0))?;
    if let Some((id, a, at, b)) = &last {
        if b == body {
            return Ok(*id); // nothing changed
        }
        if author == "import" && a == "import" && Some(*id) != first && now_ms() - at < 3_600_000 {
            c.execute("UPDATE entry_versions SET body=?1, title=?2, summary_of_change=?3 WHERE id=?4", params![body, title, change, id])?;
            return Ok(*id);
        }
    }
    c.execute(
        "INSERT INTO entry_versions(record_id, created_at, author, title, body, summary_of_change) VALUES(?1,?2,?3,?4,?5,?6)",
        params![rid, now_ms(), author, title, body, change],
    )?;
    Ok(c.last_insert_rowid())
}

pub fn versions(c: &Connection, rid: i64) -> Result<Vec<Value>> {
    let mut s = c.prepare("SELECT id, created_at, author, summary_of_change, length(body) FROM entry_versions WHERE record_id=?1 ORDER BY id DESC")?;
    let v = s
        .query_map([rid], |r| Ok(json!({"version_id": r.get::<_, i64>(0)?, "created_at": r.get::<_, i64>(1)?, "author": r.get::<_, String>(2)?, "summary_of_change": r.get::<_, Option<String>>(3)?, "chars": r.get::<_, i64>(4)?})))?
        .flatten()
        .collect();
    Ok(v)
}

pub fn version_body(c: &Connection, rid: i64, vid: i64) -> Result<Value> {
    c.query_row("SELECT id, created_at, author, title, body, summary_of_change FROM entry_versions WHERE id=?1 AND record_id=?2", params![vid, rid], |r| {
        Ok(json!({"version_id": r.get::<_, i64>(0)?, "created_at": r.get::<_, i64>(1)?, "author": r.get::<_, String>(2)?, "title": r.get::<_, Option<String>>(3)?, "body": r.get::<_, String>(4)?, "summary_of_change": r.get::<_, Option<String>>(5)?}))
    })
    .optional()?
    .ok_or_else(|| anyhow!("no version {vid} for entry {rid}"))
}

/// "Restore this version": a NEW version that copies the chosen one. No version is ever removed.
pub fn restore_version(c: &Connection, rid: i64, vid: i64) -> Result<i64> {
    let v = version_body(c, rid, vid)?;
    let body = v["body"].as_str().unwrap_or_default();
    let title = v["title"].as_str().unwrap_or_default();
    let new = add_version(c, rid, "user", title, body, &format!("Restored version {vid}"))?;
    audit(c, "user", "restore_version", &format!("record:{rid}"), json!({"from_version": vid}), json!({"version_id": new}), "History tab")?;
    Ok(new)
}

// ---------------- not mine ----------------

pub fn exclude(c: &Connection, rid: i64, reason: &str, actor: &str) -> Result<()> {
    let before: i64 = c.query_row("SELECT deleted FROM records WHERE id=?1", [rid], |r| r.get(0)).optional()?.ok_or_else(|| anyhow!("no entry {rid}"))?;
    if before == 2 {
        bail!("entry {rid} was deleted");
    }
    c.execute("UPDATE records SET deleted=?1, excluded_at=?2, excluded_reason=?3 WHERE id=?4", params![EXCLUDED, now_ms(), reason, rid])?;
    audit(c, actor, "exclude_entry", &format!("record:{rid}"), json!({"deleted": before}), json!({"deleted": EXCLUDED, "reason": reason}), reason)?;
    Ok(())
}

pub fn include(c: &Connection, rid: i64, actor: &str) -> Result<()> {
    c.execute("UPDATE records SET deleted=0, excluded_at=NULL WHERE id=?1 AND deleted=?2", params![rid, EXCLUDED])?;
    audit(c, actor, "include_entry", &format!("record:{rid}"), json!({"deleted": EXCLUDED}), json!({"deleted": 0}), "Put back in the brain")?;
    Ok(())
}

// ---------------- tags ----------------

/// Agent- or pipeline-proposed tags. They never touch the entry itself and stay "proposed"
/// until the user confirms them. A tag the user already decided on is left as decided.
pub fn propose_tags(c: &Connection, ids: &[i64], tags: &[String], schema: &str, author: &str) -> Result<usize> {
    let run = format!("run-{}", now_ms());
    let mut n = 0;
    for id in ids {
        let exists: bool = c.query_row("SELECT 1 FROM records WHERE id=?1 AND deleted=0", [id], |_| Ok(true)).optional()?.unwrap_or(false);
        if !exists {
            continue;
        }
        for t in tags {
            let t = t.trim();
            if t.is_empty() {
                continue;
            }
            n += c.execute(
                "INSERT OR IGNORE INTO entry_tags(record_id, tag_name, schema_name, run_id, author, status, created_at) VALUES(?1,?2,?3,?4,?5,'proposed',?6)",
                params![id, t, schema, run, author, now_ms()],
            )?;
        }
    }
    Ok(n)
}

pub fn decide_tag(c: &Connection, tag_id: i64, accept: bool) -> Result<()> {
    let st = if accept { "confirmed" } else { "rejected" };
    c.execute("UPDATE entry_tags SET status=?1, decided_at=?2 WHERE id=?3", params![st, now_ms(), tag_id])?;
    audit(c, "user", &format!("{st}_tag"), &format!("tag:{tag_id}"), json!(null), json!({"status": st}), "Tag review")?;
    Ok(())
}

pub fn list_tags(c: &Connection, schema: Option<&str>) -> Result<Vec<Value>> {
    let mut s = c.prepare(
        "SELECT t.tag_name, t.schema_name, SUM(t.status='confirmed'), SUM(t.status='proposed') FROM entry_tags t JOIN records r ON r.id=t.record_id
         WHERE r.deleted=0 AND t.status!='rejected' AND (?1 IS NULL OR t.schema_name=?1) GROUP BY t.tag_name, t.schema_name ORDER BY 3 DESC, 4 DESC",
    )?;
    let v = s
        .query_map([schema], |r| Ok(json!({"tag": r.get::<_, String>(0)?, "schema": r.get::<_, String>(1)?, "confirmed": r.get::<_, i64>(2)?, "proposed": r.get::<_, i64>(3)?})))?
        .flatten()
        .collect();
    Ok(v)
}

pub fn pending_tags(c: &Connection) -> Result<Vec<Value>> {
    let mut s = c.prepare(
        "SELECT t.id, t.record_id, r.title, t.tag_name, t.schema_name, t.author, t.created_at FROM entry_tags t JOIN records r ON r.id=t.record_id
         WHERE t.status='proposed' AND r.deleted=0 ORDER BY t.created_at DESC LIMIT 500",
    )?;
    let v = s
        .query_map([], |r| Ok(json!({"id": r.get::<_, i64>(0)?, "record_id": r.get::<_, i64>(1)?, "title": r.get::<_, String>(2)?, "tag": r.get::<_, String>(3)?, "schema": r.get::<_, String>(4)?, "author": r.get::<_, String>(5)?, "created_at": r.get::<_, i64>(6)?})))?
        .flatten()
        .collect();
    Ok(v)
}

pub fn record_tags(c: &Connection, rid: i64) -> Result<Vec<Value>> {
    let mut s = c.prepare("SELECT id, tag_name, schema_name, author, status FROM entry_tags WHERE record_id=?1 AND status!='rejected' ORDER BY status, tag_name")?;
    let v = s
        .query_map([rid], |r| Ok(json!({"id": r.get::<_, i64>(0)?, "tag": r.get::<_, String>(1)?, "schema": r.get::<_, String>(2)?, "author": r.get::<_, String>(3)?, "status": r.get::<_, String>(4)?})))?
        .flatten()
        .collect();
    Ok(v)
}

// ---------------- folders (projects) ----------------

pub fn list_folders(c: &Connection) -> Result<Vec<Value>> {
    let mut s = c.prepare(
        "SELECT p.name, p.status, COUNT(r.id), MAX(COALESCE(r.updated_at, r.created_at)) FROM projects p LEFT JOIN records r ON r.project_id=p.id AND r.deleted=0
         GROUP BY p.id HAVING COUNT(r.id)>0 ORDER BY 4 DESC",
    )?;
    let mut v: Vec<Value> = s
        .query_map([], |r| Ok(json!({"folder": r.get::<_, String>(0)?, "status": r.get::<_, String>(1)?, "entries": r.get::<_, i64>(2)?, "last_activity": r.get::<_, Option<i64>>(3)?})))?
        .flatten()
        .collect();
    let inbox: i64 = c.query_row("SELECT COUNT(*) FROM records WHERE deleted=0 AND project_id IS NULL", [], |r| r.get(0))?;
    v.insert(0, json!({"folder": "Inbox", "status": "virtual", "entries": inbox, "note": "entries not filed in any folder"}));
    Ok(v)
}

pub fn propose_filing(c: &Connection, ids: &[i64], folder: &str, author: &str, reason: &str) -> Result<i64> {
    let folder = folder.trim();
    if folder.is_empty() || ids.is_empty() {
        bail!("folder and entry_ids are needed");
    }
    c.execute(
        "INSERT INTO filing_proposals(folder, record_ids, author, reason, created_at) VALUES(?1,?2,?3,?4,?5)",
        params![folder, serde_json::to_string(ids)?, author, reason, now_ms()],
    )?;
    Ok(c.last_insert_rowid())
}

pub fn pending_filings(c: &Connection) -> Result<Vec<Value>> {
    let mut s = c.prepare("SELECT id, folder, record_ids, author, reason, created_at FROM filing_proposals WHERE status='proposed' ORDER BY id DESC LIMIT 100")?;
    let rows: Vec<(i64, String, String, String, Option<String>, i64)> = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?.flatten().collect();
    let mut out = vec![];
    for (id, folder, ids, author, reason, at) in rows {
        let ids: Vec<i64> = serde_json::from_str(&ids).unwrap_or_default();
        let mut titles = vec![];
        for rid in ids.iter().take(50) {
            if let Some(t) = c.query_row("SELECT title FROM records WHERE id=?1 AND deleted=0", [rid], |r| r.get::<_, String>(0)).optional()? {
                titles.push(json!({"id": rid, "title": t}));
            }
        }
        out.push(json!({"id": id, "folder": folder, "entries": titles, "author": author, "reason": reason, "created_at": at}));
    }
    Ok(out)
}

/// The user's answer to a filing suggestion. Accepting moves the entries (audited, undoable).
pub fn decide_filing(c: &Connection, id: i64, accept: bool, rename: Option<&str>) -> Result<usize> {
    let (folder, ids): (String, String) = c.query_row("SELECT folder, record_ids FROM filing_proposals WHERE id=?1 AND status='proposed'", [id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?.ok_or_else(|| anyhow!("no open suggestion {id}"))?;
    let mut moved = 0;
    if accept {
        let name = rename.map(str::trim).filter(|s| !s.is_empty()).unwrap_or(&folder).to_string();
        let pid = crate::ingest::get_or_create_project(c, &name, "user")?;
        for rid in serde_json::from_str::<Vec<i64>>(&ids).unwrap_or_default() {
            let ok: bool = c.query_row("SELECT 1 FROM records WHERE id=?1 AND deleted=0", [rid], |_| Ok(true)).optional()?.unwrap_or(false);
            if ok {
                crate::memory::set_record_project(c, rid, Some(pid), "user")?;
                moved += 1;
            }
        }
    }
    c.execute("UPDATE filing_proposals SET status=?1, decided_at=?2 WHERE id=?3", params![if accept { "accepted" } else { "rejected" }, now_ms(), id])?;
    Ok(moved)
}

// ---------------- import history ----------------

pub fn start_run(c: &Connection, source: &str, what: &str) -> Result<i64> {
    c.execute("INSERT INTO bring_in_history(source, file_or_folder, started_at) VALUES(?1,?2,?3)", params![source, what, now_ms()])?;
    Ok(c.last_insert_rowid())
}

pub fn finish_run(c: &Connection, id: i64, added: usize, updated: usize, errors: usize) -> Result<()> {
    c.execute(
        "UPDATE bring_in_history SET finished_at=?1, entries_added=?2, entries_updated=?3, errors=?4, status=?5 WHERE id=?6",
        params![now_ms(), added as i64, updated as i64, errors as i64, if errors > 0 { "finished with errors" } else { "done" }, id],
    )?;
    Ok(())
}

pub fn import_status(c: &Connection) -> Result<Vec<Value>> {
    let mut s = c.prepare("SELECT id, source, file_or_folder, started_at, finished_at, entries_added, entries_updated, errors, status FROM bring_in_history ORDER BY id DESC LIMIT 30")?;
    let v = s
        .query_map([], |r| {
            Ok(json!({"id": r.get::<_, i64>(0)?, "source": r.get::<_, String>(1)?, "file_or_folder": r.get::<_, Option<String>>(2)?, "started_at": r.get::<_, i64>(3)?,
                "finished_at": r.get::<_, Option<i64>>(4)?, "entries_added": r.get::<_, i64>(5)?, "entries_updated": r.get::<_, i64>(6)?, "errors": r.get::<_, i64>(7)?, "status": r.get::<_, String>(8)?}))
        })?
        .flatten()
        .collect();
    Ok(v)
}

// ---------------- Markdown notes ----------------

pub fn notes_dir(st: &AppState) -> PathBuf {
    st.data_dir.join("notes")
}

pub(crate) fn file_name_for(title: &str) -> String {
    let mut s: String = title.chars().map(|ch| if r#"<>:"/\|?*"#.contains(ch) || ch.is_control() { '-' } else { ch }).collect();
    s = s.trim().trim_matches('.').to_string();
    if s.is_empty() {
        s = "Untitled".into();
    }
    let s: String = s.chars().take(120).collect();
    format!("{s}.md")
}

fn note_by_key(c: &Connection, key: &str) -> Result<Option<(i64, String, String)>> {
    if let Ok(id) = key.trim().parse::<i64>() {
        if let Some(r) = c.query_row("SELECT id, title, path FROM md_notes WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()? {
            return Ok(Some(r));
        }
    }
    Ok(c.query_row("SELECT id, title, path FROM md_notes WHERE title=?1", [key.trim()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?)
}

/// Write (or create) a note. The .md file always holds the latest version (so Obsidian sees it);
/// every save is also a version row, and earlier versions are never removed.
pub fn write_note(st: &AppState, key: &str, content: &str, author: &str, instruction: Option<&str>, record_id: Option<i64>) -> Result<(i64, i64)> {
    let dir = notes_dir(st);
    std::fs::create_dir_all(&dir)?;
    st.db.write(|c| {
        let now = now_ms();
        let (nid, path) = match note_by_key(c, key)? {
            Some((id, _, p)) => (id, p),
            None => {
                let title = key.trim();
                if title.is_empty() {
                    bail!("note title needed");
                }
                let mut p = dir.join(file_name_for(title));
                let mut n = 2;
                while p.exists() {
                    p = dir.join(file_name_for(&format!("{title} ({n})")));
                    n += 1;
                }
                c.execute("INSERT INTO md_notes(title, path, record_id, created_at, updated_at) VALUES(?1,?2,?3,?4,?4)", params![title, p.to_string_lossy(), record_id, now])?;
                (c.last_insert_rowid(), p.to_string_lossy().to_string())
            }
        };
        let last: Option<String> = c.query_row("SELECT content FROM md_note_versions WHERE note_id=?1 ORDER BY id DESC LIMIT 1", [nid], |r| r.get(0)).optional()?;
        let vid = if last.as_deref() == Some(content) {
            c.query_row("SELECT id FROM md_note_versions WHERE note_id=?1 ORDER BY id DESC LIMIT 1", [nid], |r| r.get(0))?
        } else {
            c.execute("INSERT INTO md_note_versions(note_id, created_at, author, content, instruction) VALUES(?1,?2,?3,?4,?5)", params![nid, now, author, content, instruction])?;
            c.last_insert_rowid()
        };
        c.execute("UPDATE md_notes SET updated_at=?1 WHERE id=?2", params![now, nid])?;
        let tmp = format!("{path}.tmp");
        std::fs::write(&tmp, content)?;
        std::fs::rename(&tmp, &path)?;
        Ok((nid, vid))
    })
}

pub fn read_note(st: &AppState, key: &str) -> Result<Value> {
    st.db.read(|c| {
        let (id, title, path) = note_by_key(c, key)?.ok_or_else(|| anyhow!("no note \"{key}\""))?;
        let (content, author, at): (String, String, i64) =
            c.query_row("SELECT content, author, created_at FROM md_note_versions WHERE note_id=?1 ORDER BY id DESC LIMIT 1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        // If the file was edited outside the app (e.g. in Obsidian), the file wins and is shown.
        let on_disk = std::fs::read_to_string(&path).ok();
        let edited_outside = on_disk.as_deref().is_some_and(|d| d != content);
        let versions: i64 = c.query_row("SELECT COUNT(*) FROM md_note_versions WHERE note_id=?1", [id], |r| r.get(0))?;
        Ok(json!({"note_id": id, "title": title, "path": path, "content": on_disk.unwrap_or(content), "latest_author": author, "updated_at": at, "versions": versions, "edited_outside_app": edited_outside}))
    })
}

pub fn list_notes(st: &AppState, contains: Option<&str>) -> Result<Vec<Value>> {
    st.db.read(|c| {
        let mut s = c.prepare(
            "SELECT n.id, n.title, n.path, n.updated_at, (SELECT content FROM md_note_versions v WHERE v.note_id=n.id ORDER BY v.id DESC LIMIT 1),
             (SELECT author FROM md_note_versions v WHERE v.note_id=n.id ORDER BY v.id DESC LIMIT 1), n.record_id FROM md_notes n ORDER BY n.updated_at DESC",
        )?;
        let needle = contains.map(|s| s.to_lowercase()).filter(|s| !s.is_empty());
        let v = s
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, i64>(3)?, r.get::<_, Option<String>>(4)?, r.get::<_, Option<String>>(5)?, r.get::<_, Option<i64>>(6)?)))?
            .flatten()
            .filter(|row| needle.as_ref().is_none_or(|n| row.1.to_lowercase().contains(n) || row.4.as_deref().unwrap_or("").to_lowercase().contains(n)))
            .map(|(id, title, path, at, content, author, rid)| {
                json!({"note_id": id, "title": title, "path": path, "updated_at": at, "word_count": content.as_deref().unwrap_or("").split_whitespace().count(), "latest_author": author, "record_id": rid})
            })
            .collect();
        Ok(v)
    })
}

pub fn note_versions(st: &AppState, key: &str) -> Result<Vec<Value>> {
    st.db.read(|c| {
        let (id, _, _) = note_by_key(c, key)?.ok_or_else(|| anyhow!("no note \"{key}\""))?;
        let mut s = c.prepare("SELECT id, created_at, author, instruction, length(content) FROM md_note_versions WHERE note_id=?1 ORDER BY id DESC")?;
        let v = s
            .query_map([id], |r| Ok(json!({"version_id": r.get::<_, i64>(0)?, "created_at": r.get::<_, i64>(1)?, "author": r.get::<_, String>(2)?, "instruction": r.get::<_, Option<String>>(3)?, "chars": r.get::<_, i64>(4)?})))?
            .flatten()
            .collect();
        Ok(v)
    })
}

/// One-click revert of agent changes: the last version written by the user becomes a new version.
pub fn revert_agent_changes(st: &AppState, key: &str) -> Result<i64> {
    let (title, content) = st.db.read(|c| {
        let (id, title, _) = note_by_key(c, key)?.ok_or_else(|| anyhow!("no note \"{key}\""))?;
        let content: String = c
            .query_row("SELECT content FROM md_note_versions WHERE note_id=?1 AND author='user' ORDER BY id DESC LIMIT 1", [id], |r| r.get(0))
            .optional()?
            .ok_or_else(|| anyhow!("this note has no version written by you to go back to"))?;
        Ok((title, content))
    })?;
    Ok(write_note(st, &title, &content, "user", Some("Reverted agent changes"), None)?.1)
}

/// Append text to today's daily note (quick capture).
pub fn append_daily(st: &AppState, text: &str, author: &str) -> Result<(i64, i64)> {
    let title = format!("Daily {}", chrono::Local::now().format("%Y-%m-%d"));
    let current = read_note(st, &title).ok().and_then(|v| v["content"].as_str().map(String::from)).unwrap_or_else(|| format!("# {title}\n"));
    let line = format!("{}- {} {}\n", if current.ends_with('\n') { "" } else { "\n" }, chrono::Local::now().format("%H:%M"), text.trim());
    write_note(st, &title, &format!("{current}{line}"), author, Some("Quick capture"), None)
}

// ---------------- timeline ----------------

pub fn parse_date(s: &str, end_of_day: bool) -> Option<i64> {
    let d = chrono::NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok()?;
    let t = if end_of_day { d.and_hms_milli_opt(23, 59, 59, 999)? } else { d.and_hms_opt(0, 0, 0)? };
    Some(t.and_local_timezone(chrono::Local).single()?.timestamp_millis())
}

pub fn timeline(c: &Connection, start: i64, end: i64, folder: Option<&str>, tag: Option<&str>, source: Option<&str>, limit: usize) -> Result<Vec<Value>> {
    let mut s = c.prepare(
        "SELECT r.id, COALESCE(r.created_at, r.updated_at) d, r.title, r.source_kind, p.name, substr(COALESCE(r.summary, rc.body, ''), 1, 240)
         FROM records r LEFT JOIN projects p ON p.id=r.project_id LEFT JOIN record_content rc ON rc.record_id=r.id
         WHERE r.deleted=0 AND d IS NOT NULL AND d BETWEEN ?1 AND ?2
           AND (?3 IS NULL OR lower(p.name)=lower(?3))
           AND (?4 IS NULL OR r.source_kind=?4)
           AND (?5 IS NULL OR EXISTS (SELECT 1 FROM entry_tags t WHERE t.record_id=r.id AND t.tag_name=?5 AND t.status!='rejected'))
         ORDER BY d ASC LIMIT ?6",
    )?;
    let v = s
        .query_map(params![start, end, folder, source, tag, limit as i64], |r| {
            Ok(json!({"item_id": r.get::<_, i64>(0)?, "date": r.get::<_, i64>(1)?, "title": r.get::<_, String>(2)?, "source": r.get::<_, String>(3)?, "folder": r.get::<_, Option<String>>(4)?, "snippet": r.get::<_, String>(5)?.replace('\n', " ")}))
        })?
        .flatten()
        .collect();
    Ok(v)
}

// ---------------- résumé check ----------------

/// Split a résumé into checkable line items (bullets and lines with real content).
pub fn resume_items(text: &str) -> Vec<String> {
    text.lines()
        .map(|l| l.trim().trim_start_matches(['-', '*', '•', '·', '–', '—', '>']).trim().to_string())
        .filter(|l| l.split_whitespace().count() >= 3 && l.chars().any(|c| c.is_alphabetic()))
        .take(80)
        .collect()
}

fn years_in(s: &str) -> Vec<i32> {
    let re = regex::Regex::new(r"\b(19[89]\d|20[0-4]\d)\b").unwrap();
    re.find_iter(s).filter_map(|m| m.as_str().parse().ok()).collect()
}

/// Cosine similarity a passage must reach to count as evidence. Calibrated 2026-11-27 against
/// nonsense queries on the user's data (see DEVLOG); below it, matches are noise.
pub const EVIDENCE_COSINE: f32 = 0.68;

pub async fn check_resume(st: &AppState, text: &str) -> Result<Vec<Value>> {
    let items = resume_items(text);
    if items.is_empty() {
        bail!("no résumé lines found (paste one item per line)");
    }
    let mut out = vec![];
    for item in items {
        let qv = crate::embed::query(&item).await?;
        let hits = st.index.read().search(&qv, 40, None);
        let years = years_in(&item);
        let (lo, hi) = (years.iter().min().copied(), years.iter().max().copied());
        let mut best: std::collections::HashMap<i64, f32> = Default::default();
        for (_, rid, score) in hits {
            if score >= EVIDENCE_COSINE {
                let e = best.entry(rid).or_insert(score);
                *e = e.max(score);
            }
        }
        let mut evidence = vec![];
        st.db.read(|c| {
            let mut ranked: Vec<_> = best.iter().collect();
            ranked.sort_by(|a, b| b.1.total_cmp(a.1));
            for (rid, score) in ranked {
                let row: Option<(String, Option<i64>)> = c.query_row("SELECT title, COALESCE(created_at, updated_at) FROM records WHERE id=?1 AND deleted=0", [rid], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
                let Some((title, date)) = row else { continue };
                let year = date.and_then(chrono::DateTime::from_timestamp_millis).map(|d| d.format("%Y").to_string().parse::<i32>().unwrap_or(0));
                let date_ok = match (lo, hi, year) {
                    (Some(l), Some(h), Some(y)) => y >= l && y <= h.max(l),
                    (Some(_), _, None) => false,
                    _ => true,
                };
                evidence.push(json!({"item_id": rid, "title": title, "date": date, "similarity": (score * 100.0).round() / 100.0, "date_matches": date_ok}));
            }
            Ok(())
        })?;
        let dated = evidence.iter().filter(|e| e["date_matches"] == json!(true)).count();
        let status = if dated >= 3 { "supported" } else if !evidence.is_empty() { "thin" } else { "missing" };
        evidence.truncate(8);
        out.push(json!({"resume_item": item, "status": status, "evidence": evidence}));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mem() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        crate::db::migrate(&c).unwrap();
        c
    }

    #[test]
    fn first_version_is_never_overwritten() {
        let mut c = mem();
        let p = crate::importers::Parsed { uid: "x".into(), kind: "note".into(), title: "t".into(), body: "one two three".into(), ..Default::default() };
        let (_, id) = crate::ingest::ingest(&mut c, "s", "folder", &p).unwrap();
        let mut p2 = p.clone();
        p2.body = "one two three four".into();
        crate::ingest::ingest(&mut c, "s", "folder", &p2).unwrap();
        let mut p3 = p.clone();
        p3.body = "one two three four five".into();
        crate::ingest::ingest(&mut c, "s", "folder", &p3).unwrap();
        let bodies: Vec<String> = c.prepare("SELECT body FROM entry_versions WHERE record_id=?1 ORDER BY id").unwrap().query_map([id], |r| r.get(0)).unwrap().flatten().collect();
        assert_eq!(bodies.first().map(String::as_str), Some("one two three"), "original kept");
        assert_eq!(bodies.last().map(String::as_str), Some("one two three four five"), "latest recorded");
        assert_eq!(bodies.len(), 2, "re-imports within an hour share one version after the original");
        let new = restore_version(&c, id, c.query_row("SELECT MIN(id) FROM entry_versions WHERE record_id=?1", [id], |r| r.get(0)).unwrap()).unwrap();
        let n: i64 = c.query_row("SELECT COUNT(*) FROM entry_versions WHERE record_id=?1", [id], |r| r.get(0)).unwrap();
        assert_eq!(n, 3, "restore adds a version");
        assert!(new > 0);
    }

    #[test]
    fn excluded_entries_stay_excluded_after_reimport() {
        let mut c = mem();
        let p = crate::importers::Parsed { uid: "y".into(), kind: "note".into(), title: "t".into(), body: "alpha beta gamma".into(), ..Default::default() };
        let (_, id) = crate::ingest::ingest(&mut c, "s", "folder", &p).unwrap();
        exclude(&c, id, "not mine", "user").unwrap();
        let mut p2 = p.clone();
        p2.body = "alpha beta gamma delta".into();
        crate::ingest::ingest(&mut c, "s", "folder", &p2).unwrap();
        let d: i64 = c.query_row("SELECT deleted FROM records WHERE id=?1", [id], |r| r.get(0)).unwrap();
        assert_eq!(d, EXCLUDED);
        include(&c, id, "user").unwrap();
        let d: i64 = c.query_row("SELECT deleted FROM records WHERE id=?1", [id], |r| r.get(0)).unwrap();
        assert_eq!(d, 0);
    }

    #[test]
    fn tags_are_proposed_apart_from_the_entry() {
        let mut c = mem();
        let p = crate::importers::Parsed { uid: "z".into(), kind: "note".into(), title: "t".into(), body: "some text here".into(), ..Default::default() };
        let (_, id) = crate::ingest::ingest(&mut c, "s", "folder", &p).unwrap();
        let body_before: String = c.query_row("SELECT body FROM record_content WHERE record_id=?1", [id], |r| r.get(0)).unwrap();
        assert_eq!(propose_tags(&c, &[id], &["react".into(), "react".into()], "default", "agent:test").unwrap(), 1);
        let t: (String, String) = c.query_row("SELECT status, author FROM entry_tags WHERE record_id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(t, ("proposed".into(), "agent:test".into()));
        let body_after: String = c.query_row("SELECT body FROM record_content WHERE record_id=?1", [id], |r| r.get(0)).unwrap();
        assert_eq!(body_before, body_after);
        let fid = propose_filing(&c, &[id], "React App", "agent:test", "").unwrap();
        assert_eq!(decide_filing(&c, fid, true, None).unwrap(), 1);
    }

    #[test]
    fn resume_lines_and_years() {
        let items = resume_items("John Doe\n- Built a React dashboard for sales (2024)\n* Led a team of 5 engineers\nSkills: Rust");
        assert_eq!(items.len(), 2);
        assert_eq!(years_in(&items[0]), vec![2024]);
    }
}
