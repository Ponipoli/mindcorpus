//! Writes parsed records into the store: dedupe, rename detection, chunking, FTS, project hints.
use crate::importers::Parsed;
use crate::util::{chunk_text, hash_str, now_ms, norm_name, word_count};
use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};

pub const CHUNK_CHARS: usize = 1200;
pub const MAX_CHUNKS: usize = 600;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Outcome {
    Inserted,
    Updated,
    Unchanged,
    Duplicate,
    Renamed,
}

pub fn get_or_create_project(c: &Connection, name: &str, origin: &str) -> Result<i64> {
    let norm = norm_name(name);
    if let Some(id) = c.query_row("SELECT id FROM projects WHERE norm=?1", [&norm], |r| r.get::<_, i64>(0)).optional()? {
        // remember the spelling as an alias
        let aliases: String = c.query_row("SELECT aliases FROM projects WHERE id=?1", [id], |r| r.get(0))?;
        let mut a: Vec<String> = serde_json::from_str(&aliases).unwrap_or_default();
        if !a.iter().any(|x| x == name) {
            a.push(name.to_string());
            c.execute("UPDATE projects SET aliases=?1 WHERE id=?2", params![serde_json::to_string(&a)?, id])?;
        }
        return Ok(id);
    }
    // also match any alias normalizing to the same key
    let now = now_ms();
    c.execute(
        "INSERT INTO projects(name,norm,origin,aliases,created_at,updated_at) VALUES(?1,?2,?3,?4,?5,?5)",
        params![name, norm, origin, serde_json::to_string(&vec![name])?, now],
    )?;
    Ok(c.last_insert_rowid())
}

fn build_chunks(p: &Parsed) -> Vec<(String, Option<String>)> {
    let mut out: Vec<(String, Option<String>)> = Vec::new();
    if p.messages.is_empty() {
        for c in chunk_text(&p.body, CHUNK_CHARS) {
            out.push((c, None));
        }
    } else {
        // Each chunk stays within one speaker so we know whether text was said by the user.
        for m in &p.messages {
            for c in chunk_text(&m.text, CHUNK_CHARS) {
                out.push((c, Some(m.role.clone())));
            }
        }
        // Merge adjacent tiny chunks from the same role.
        let mut merged: Vec<(String, Option<String>)> = Vec::new();
        for (t, r) in out {
            if let Some(last) = merged.last_mut() {
                if last.1 == r && last.0.len() + t.len() < CHUNK_CHARS / 2 {
                    last.0.push_str("\n\n");
                    last.0.push_str(&t);
                    continue;
                }
            }
            merged.push((t, r));
        }
        out = merged;
    }
    if out.len() > MAX_CHUNKS {
        // keep the beginning and the end of very long sessions
        let head = MAX_CHUNKS * 2 / 3;
        let tail = MAX_CHUNKS - head;
        let n = out.len();
        let mut v: Vec<_> = out[..head].to_vec();
        v.extend_from_slice(&out[n - tail..]);
        out = v;
    }
    out
}

pub fn ingest(c: &mut Connection, source_id: &str, source_kind: &str, p: &Parsed) -> Result<(Outcome, i64)> {
    let text = p.full_text();
    let is_file = matches!(p.kind.as_str(), "document" | "code" | "image" | "voice_memo");
    // Files are identified by content alone so copies and renames are recognised.
    let hash = if is_file { hash_str(&text) } else { hash_str(&format!("{}\n{}", p.title, text)) };
    let now = now_ms();
    let tx = c.transaction()?;

    let existing: Option<(i64, String, i64, Option<String>)> = tx
        .query_row("SELECT id, content_hash, deleted, project_origin FROM records WHERE uid=?1", [&p.uid], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })
        .optional()?;

    if let Some((id, h, deleted, _)) = &existing {
        if *h == hash && *deleted == 0 {
            tx.commit()?;
            return Ok((Outcome::Unchanged, *id));
        }
        if *deleted == 2 {
            // 2 = deleted by the user: never re-import silently
            tx.commit()?;
            return Ok((Outcome::Unchanged, *id));
        }
    }

    if existing.is_none() && is_file {
        // Same bytes already indexed under another path? Prefer a live record; a record whose
        // file just disappeared (deleted=1) is a rename when its old path is gone.
        let dup: Option<(i64, Option<String>, String)> = tx
            .query_row(
                "SELECT id, path, meta FROM records WHERE content_hash=?1 AND deleted IN (0,1) AND kind=?2 ORDER BY deleted ASC, indexed_at DESC LIMIT 1",
                params![hash, p.kind],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        if let Some((did, dpath, dmeta)) = dup {
            let old_exists = dpath.as_deref().map(|x| std::path::Path::new(x).exists()).unwrap_or(false);
            if !old_exists {
                // the file moved: follow it instead of creating a second record
                tx.execute("UPDATE records SET uid=?1, path=?2, title=?3, deleted=0, updated_at=COALESCE(?4,updated_at), indexed_at=?5 WHERE id=?6",
                    params![p.uid, p.path, p.title, p.updated_at, now, did])?;
                tx.commit()?;
                return Ok((Outcome::Renamed, did));
            }
            let mut m: serde_json::Value = serde_json::from_str(&dmeta).unwrap_or_default();
            let also = m.get("alsoAt").and_then(|x| x.as_array()).cloned().unwrap_or_default();
            if let Some(pp) = &p.path {
                if !also.iter().any(|x| x.as_str() == Some(pp)) && also.len() < 50 {
                    let mut a = also;
                    a.push(serde_json::json!(pp));
                    m["alsoAt"] = serde_json::Value::Array(a);
                    tx.execute("UPDATE records SET meta=?1 WHERE id=?2", params![m.to_string(), did])?;
                }
            }
            tx.commit()?;
            return Ok((Outcome::Duplicate, did));
        }
    }

    let project_id = match &p.project_hint {
        Some(h) => Some(get_or_create_project(&tx, h, "auto")?),
        None => None,
    };
    let project_origin = if project_id.is_some() { Some(if p.kind == "conversation" { "workspace" } else { "path" }) } else { None };

    // Embeddings of chunks whose text (and the record title, which is part of the embedded input)
    // did not change are kept, so a growing conversation is not re-embedded in full on every save.
    let mut reuse: std::collections::HashMap<String, (Vec<u8>, Option<String>)> = Default::default();
    if let Some((id, _, _, _)) = &existing {
        let old_title: String = tx.query_row("SELECT title FROM records WHERE id=?1", [id], |r| r.get(0)).unwrap_or_default();
        if old_title == p.title {
            let mut s = tx.prepare("SELECT text, embedding, embed_model FROM chunks WHERE record_id=?1 AND embedding IS NOT NULL")?;
            for row in s.query_map([id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?, r.get::<_, Option<String>>(2)?)))?.flatten() {
                reuse.insert(row.0, (row.1, row.2));
            }
        }
    }
    let id = if let Some((id, _, _, porigin)) = &existing {
        let keep_user_project = porigin.as_deref() == Some("user");
        tx.execute(
            "UPDATE records SET source_id=?1, source_kind=?2, kind=?3, title=?4, path=?5, url=?6, created_at=?7, updated_at=?8, indexed_at=?9,
             content_hash=?10, size=?11, word_count=?12, meta=?13, deleted=CASE WHEN deleted=3 THEN 3 ELSE 0 END, status='new', ai_status='pending', embedding=NULL WHERE id=?14",
            params![source_id, source_kind, p.kind, p.title, p.path, p.url, p.created_at, p.updated_at, now, hash, text.len() as i64,
                word_count(&text) as i64, p.meta.to_string(), id],
        )?;
        if !keep_user_project && project_id.is_some() {
            tx.execute("UPDATE records SET project_id=?1, project_origin=?2, project_confidence=1.0 WHERE id=?3", params![project_id, project_origin, id])?;
        }
        tx.execute("DELETE FROM chunks_fts WHERE rowid IN (SELECT id FROM chunks WHERE record_id=?1)", [id])?;
        tx.execute("DELETE FROM chunks WHERE record_id=?1", [id])?;
        tx.execute("DELETE FROM messages WHERE record_id=?1", [id])?;
        tx.execute("DELETE FROM links WHERE src=?1 OR dst=?1", [id])?;
        // AI-derived metadata is regenerated; user-entered metadata is kept.
        tx.execute("DELETE FROM memories WHERE record_id=?1 AND model IS NOT NULL", [id])?;
        tx.execute("DELETE FROM record_entities WHERE record_id=?1 AND origin!='user'", [id])?;
        *id
    } else {
        tx.execute(
            "INSERT INTO records(uid,source_id,source_kind,kind,title,path,url,created_at,updated_at,indexed_at,content_hash,size,word_count,project_id,project_origin,project_confidence,meta)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17)",
            params![p.uid, source_id, source_kind, p.kind, p.title, p.path, p.url, p.created_at, p.updated_at, now, hash, text.len() as i64,
                word_count(&text) as i64, project_id, project_origin, project_id.map(|_| 1.0), p.meta.to_string()],
        )?;
        tx.last_insert_rowid()
    };

    tx.execute("INSERT OR REPLACE INTO record_content(record_id, body) VALUES(?1, ?2)", params![id, text])?;
    crate::brainx::add_version(&tx, id, "import", &p.title, &text, if existing.is_some() { "Source changed; re-imported" } else { "Original, as imported" })?;
    {
        let mut st = tx.prepare("INSERT INTO messages(record_id, idx, role, ts, text) VALUES(?1,?2,?3,?4,?5)")?;
        for (i, m) in p.messages.iter().enumerate() {
            st.execute(params![id, i as i64, m.role, m.ts, m.text])?;
        }
        let mut ci = tx.prepare("INSERT INTO chunks(record_id, idx, text, role, embedding, embed_model) VALUES(?1,?2,?3,?4,?5,?6)")?;
        let mut fi = tx.prepare("INSERT INTO chunks_fts(rowid, text, title) VALUES(?1,?2,?3)")?;
        for (i, (t, role)) in build_chunks(p).iter().enumerate() {
            let (emb, model) = match reuse.get(t.as_str()) {
                Some((e, m)) => (Some(e.as_slice()), m.as_deref()),
                None => (None, None),
            };
            ci.execute(params![id, i as i64, t, role, emb, model])?;
            let cid = tx.last_insert_rowid();
            fi.execute(params![cid, t, if i == 0 { p.title.as_str() } else { "" }])?;
        }
    }
    if let Some(pid) = project_id {
        tx.execute("UPDATE projects SET updated_at=MAX(updated_at, COALESCE(?1, updated_at)) WHERE id=?2", params![p.updated_at.or(p.created_at), pid])?;
    }
    tx.commit()?;
    Ok((if existing.is_some() { Outcome::Updated } else { Outcome::Inserted }, id))
}

/// Mark a record whose source file disappeared. Content stays until the user deletes it.
pub fn mark_missing(c: &Connection, uid: &str) -> Result<()> {
    c.execute("UPDATE records SET deleted=1 WHERE uid=?1 AND deleted=0", [uid])?;
    Ok(())
}

/// User-requested deletion: removes content and keeps a tombstone so it is not re-imported.
pub fn delete_record(c: &mut Connection, id: i64) -> Result<()> {
    let tx = c.transaction()?;
    tx.execute("DELETE FROM chunks_fts WHERE rowid IN (SELECT id FROM chunks WHERE record_id=?1)", [id])?;
    tx.execute("DELETE FROM chunks WHERE record_id=?1", [id])?;
    tx.execute("DELETE FROM messages WHERE record_id=?1", [id])?;
    tx.execute("DELETE FROM record_content WHERE record_id=?1", [id])?;
    tx.execute("DELETE FROM memories WHERE record_id=?1", [id])?;
    tx.execute("DELETE FROM record_entities WHERE record_id=?1", [id])?;
    tx.execute("DELETE FROM links WHERE src=?1 OR dst=?1", [id])?;
    tx.execute("UPDATE records SET deleted=2, summary=NULL, embedding=NULL, title='(deleted)' WHERE id=?1", [id])?;
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::importers::Msg;

    fn mem() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        crate::db::migrate(&c).unwrap();
        c
    }
    fn conv(uid: &str, text: &str) -> Parsed {
        Parsed {
            uid: uid.into(),
            kind: "conversation".into(),
            title: "t".into(),
            messages: vec![Msg { role: "user".into(), ts: Some(1), text: text.into() }],
            project_hint: Some("MeetBot".into()),
            ..Default::default()
        }
    }

    #[test]
    fn dedupe_and_update() {
        let mut c = mem();
        let (o, id) = ingest(&mut c, "s", "claude_code", &conv("a", "hello world")).unwrap();
        assert_eq!(o, Outcome::Inserted);
        let (o2, id2) = ingest(&mut c, "s", "claude_code", &conv("a", "hello world")).unwrap();
        assert_eq!((o2, id2), (Outcome::Unchanged, id));
        let (o3, _) = ingest(&mut c, "s", "claude_code", &conv("a", "hello world, more")).unwrap();
        assert_eq!(o3, Outcome::Updated);
        let n: i64 = c.query_row("SELECT COUNT(*) FROM chunks_fts WHERE chunks_fts MATCH 'more'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
        let pn: i64 = c.query_row("SELECT COUNT(*) FROM projects", [], |r| r.get(0)).unwrap();
        assert_eq!(pn, 1);
    }

    #[test]
    fn growing_conversation_keeps_embeddings() {
        let mut c = mem();
        let first = "first message ".repeat(200);
        let (_, id) = ingest(&mut c, "s", "claude_code", &conv("g", &first)).unwrap();
        c.execute("UPDATE chunks SET embedding=x'0000803f', embed_model='m' WHERE record_id=?1", [id]).unwrap();
        let mut p = conv("g", &first);
        p.messages.push(Msg { role: "assistant".into(), ts: Some(2), text: "a brand new reply ".repeat(200) });
        let (o, _) = ingest(&mut c, "s", "claude_code", &p).unwrap();
        assert_eq!(o, Outcome::Updated);
        let (kept, fresh): (i64, i64) = c
            .query_row("SELECT SUM(embedding IS NOT NULL), SUM(embedding IS NULL) FROM chunks WHERE record_id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert!(kept >= 1, "unchanged chunks keep their embedding");
        assert!(fresh >= 1, "new text still needs embedding");
    }

    #[test]
    fn project_entity_resolution() {
        let mut c = mem();
        let mut a = conv("a", "x");
        a.project_hint = Some("Aether".into());
        let mut b = conv("b", "y");
        b.project_hint = Some("Aether02".into());
        ingest(&mut c, "s", "k", &a).unwrap();
        ingest(&mut c, "s", "k", &b).unwrap();
        let pn: i64 = c.query_row("SELECT COUNT(*) FROM projects", [], |r| r.get(0)).unwrap();
        assert_eq!(pn, 1);
    }

    #[test]
    fn duplicate_files_and_renames() {
        let mut c = mem();
        let d = tempfile::tempdir().unwrap();
        let p1 = d.path().join("a.md");
        std::fs::write(&p1, "same").unwrap();
        let mk = |p: &std::path::Path| Parsed { uid: format!("file:{}", p.display()), kind: "document".into(), title: "same".into(), body: "same".into(), path: Some(p.display().to_string()), ..Default::default() };
        let (_, id) = ingest(&mut c, "s", "folder", &mk(&p1)).unwrap();
        let p2 = d.path().join("copy.md");
        std::fs::write(&p2, "same").unwrap();
        assert_eq!(ingest(&mut c, "s", "folder", &mk(&p2)).unwrap(), (Outcome::Duplicate, id));
        // rename: original path gone, new path appears
        std::fs::remove_file(&p1).unwrap();
        let p3 = d.path().join("renamed.md");
        std::fs::write(&p3, "same").unwrap();
        assert_eq!(ingest(&mut c, "s", "folder", &mk(&p3)).unwrap(), (Outcome::Renamed, id));
        // delete event processed before the create event
        mark_missing(&c, &format!("file:{}", p3.display())).unwrap();
        std::fs::remove_file(&p3).unwrap();
        let p4 = d.path().join("moved-again.md");
        std::fs::write(&p4, "same").unwrap();
        assert_eq!(ingest(&mut c, "s", "folder", &mk(&p4)).unwrap(), (Outcome::Renamed, id));
        let del: i64 = c.query_row("SELECT deleted FROM records WHERE id=?1", [id], |r| r.get(0)).unwrap();
        assert_eq!(del, 0);
    }

    #[test]
    fn deleted_records_stay_deleted() {
        let mut c = mem();
        let (_, id) = ingest(&mut c, "s", "k", &conv("a", "secret")).unwrap();
        delete_record(&mut c, id).unwrap();
        let (o, _) = ingest(&mut c, "s", "k", &conv("a", "secret changed")).unwrap();
        assert_eq!(o, Outcome::Unchanged);
        let body: Option<String> = c.query_row("SELECT body FROM record_content WHERE record_id=?1", [id], |r| r.get(0)).optional().unwrap();
        assert!(body.is_none());
    }
}
