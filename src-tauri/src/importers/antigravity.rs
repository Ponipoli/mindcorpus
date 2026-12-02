//! Google Antigravity / Gemini agent conversations.
//! ~/.gemini/antigravity/conversation_summaries.db holds per-conversation metadata
//! and an FTS table whose content rows carry the user and agent text of each turn.
//! Opened strictly read-only. Per-turn timestamps are not stored, so messages keep ts = None.
use super::{project_from_cwd, Msg, Parsed};
use anyhow::Result;
use rusqlite::{Connection, OpenFlags};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub fn default_db() -> Option<PathBuf> {
    dirs::home_dir().map(|h| h.join(".gemini/antigravity/conversation_summaries.db")).filter(|p| p.exists())
}

fn parse_dt(s: &str) -> Option<i64> {
    // "2026-07-25 03:37:18.2576087+00:00"
    chrono::DateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S%.f%:z").ok().map(|d| d.timestamp_millis()).or_else(|| crate::util::parse_ts(s))
}

fn uri_to_path(u: &str) -> String {
    let s = u.trim_start_matches("file:///").replace("%3A", ":").replace("%3a", ":").replace("%20", " ");
    s.replace('/', "\\")
}

pub fn parse_all(db: &Path) -> Result<Vec<Parsed>> {
    // copy to temp so we never hold a lock on the live database
    let tmp = std::env::temp_dir().join(format!("mindcorpus-agy-{}.db", std::process::id()));
    std::fs::copy(db, &tmp)?;
    let wal = db.with_extension("db-wal");
    if wal.exists() {
        let _ = std::fs::copy(&wal, tmp.with_extension("db-wal"));
    }
    let conn = Connection::open_with_flags(&tmp, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut meta: BTreeMap<String, (String, String, Option<i64>, Option<i64>, String)> = BTreeMap::new();
    {
        let mut st = conn.prepare("SELECT conversation_id, title, preview, last_modified_time, last_user_input_time, workspace_uris FROM conversation_summaries")?;
        let rows = st.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?))
        })?;
        for r in rows.flatten() {
            meta.insert(r.0, (r.1, r.2, parse_dt(&r.3), parse_dt(&r.4), r.5));
        }
    }
    let mut turns: BTreeMap<String, Vec<(i64, String, String)>> = BTreeMap::new();
    let mut fts_meta: BTreeMap<String, (String, String)> = BTreeMap::new();
    {
        let mut st = conn.prepare("SELECT c0, c1, c10, c11, c13, c14 FROM conversations_fts_content")?;
        let rows = st.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                r.get::<_, Option<String>>(5)?.unwrap_or_default(),
            ))
        })?;
        for (id, idx, title, ws, user, agent) in rows.flatten() {
            if idx < 0 {
                fts_meta.insert(id, (title, ws));
            } else {
                turns.entry(id).or_default().push((idx, user, agent));
            }
        }
    }
    drop(conn);
    let _ = std::fs::remove_file(&tmp);
    let _ = std::fs::remove_file(tmp.with_extension("db-wal"));

    let mut out = Vec::new();
    for (id, mut t) in turns {
        t.sort_by_key(|x| x.0);
        let mut msgs = Vec::new();
        for (_, u, a) in t {
            if !u.trim().is_empty() {
                msgs.push(Msg { role: "user".into(), ts: None, text: u.trim().to_string() });
            }
            if !a.trim().is_empty() {
                msgs.push(Msg { role: "assistant".into(), ts: None, text: a.trim().to_string() });
            }
        }
        if !msgs.iter().any(|m| m.role == "user") {
            continue;
        }
        let (mut title, preview, modified, last_input, ws) = meta.get(&id).cloned().unwrap_or_default();
        let (fts_title, fts_ws) = fts_meta.get(&id).cloned().unwrap_or_default();
        if title.is_empty() {
            title = fts_title;
        }
        if title.is_empty() {
            title = crate::util::truncate_chars(if preview.is_empty() { &msgs[0].text } else { &preview }, 80);
        }
        let workspace: Option<String> = serde_json::from_str::<Vec<String>>(&ws).ok().and_then(|v| v.first().map(|u| uri_to_path(u)));
        let project_hint = workspace.as_deref().and_then(project_from_cwd).or(if fts_ws.is_empty() { None } else { Some(fts_ws) });
        out.push(Parsed {
            uid: format!("antigravity:{id}"),
            kind: "conversation".into(),
            title: title.lines().next().unwrap_or("").to_string(),
            path: Some(db.to_string_lossy().to_string()),
            created_at: None, // not recorded by Antigravity; never guessed
            updated_at: modified.or(last_input),
            messages: msgs,
            meta: serde_json::json!({"app": "Gemini (Antigravity)", "workspace": workspace, "lastUserInput": last_input}),
            project_hint,
            ..Default::default()
        });
    }
    Ok(out)
}
