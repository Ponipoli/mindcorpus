//! The memory engine: turns raw records into structured memories.
//! - keyword topics (always, no model needed)
//! - related-record links from embeddings
//! - AI extraction (summary, topics, entities, decisions/ideas/tasks…) with evidence verification
//! - the organization agent (project discovery, assignment, duplicates, stale projects) with audit + undo
use crate::ai::{self, Config};
use crate::ingest::get_or_create_project;
use crate::state::AppState;
use crate::util::{blob_to_vec, dot, norm_name, norm_plain, now_ms, truncate_chars, STOPWORDS};
use anyhow::{bail, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;

pub const MEMORY_KINDS: &[&str] = &["decision", "idea", "task", "question", "goal", "preference", "plan", "fact"];

fn upsert_entity(c: &Connection, kind: &str, name: &str) -> Result<i64> {
    let norm = norm_plain(name);
    if let Some(id) = c.query_row("SELECT id FROM entities WHERE kind=?1 AND norm=?2", params![kind, norm], |r| r.get(0)).optional()? {
        return Ok(id);
    }
    c.execute("INSERT INTO entities(kind,name,norm) VALUES(?1,?2,?3)", params![kind, name.trim(), norm])?;
    Ok(c.last_insert_rowid())
}

pub fn audit(c: &Connection, actor: &str, action: &str, target: &str, before: Value, after: Value, reason: &str) -> Result<i64> {
    c.execute(
        "INSERT INTO audit(ts,actor,action,target,before,after,reason) VALUES(?1,?2,?3,?4,?5,?6,?7)",
        params![now_ms(), actor, action, target, before.to_string(), after.to_string(), reason],
    )?;
    Ok(c.last_insert_rowid())
}

// ---------------- keyword topics ----------------

/// TF-IDF keywords using the FTS vocabulary for document frequencies.
pub fn keywords(c: &Connection, record_id: i64, n: usize) -> Result<Vec<(String, f64)>> {
    let total: f64 = c.query_row("SELECT COUNT(*) FROM chunks", [], |r| r.get::<_, i64>(0))?.max(1) as f64;
    let mut st = c.prepare("SELECT text FROM chunks WHERE record_id=?1 AND (role IS NULL OR role='user') LIMIT 200")?;
    let mut tf: HashMap<String, f64> = HashMap::new();
    for t in st.query_map([record_id], |r| r.get::<_, String>(0))?.flatten() {
        for w in t.split(|ch: char| !ch.is_alphanumeric()) {
            let w = w.to_lowercase();
            if w.len() < 4 || w.len() > 24 || STOPWORDS.contains(w.as_str()) || w.chars().all(|ch| ch.is_ascii_digit()) || w.chars().any(|ch| ch.is_ascii_digit()) && w.len() > 6 {
                continue;
            }
            *tf.entry(w).or_default() += 1.0;
        }
    }
    let mut df = c.prepare("SELECT doc FROM chunks_vocab WHERE term=?1")?;
    let mut scored: Vec<(String, f64)> = tf
        .into_iter()
        .filter(|(_, f)| *f >= 2.0)
        .map(|(w, f)| {
            // porter stemming in FTS: look up the stem-ish prefix as a fallback
            let d: f64 = df.query_row([&w], |r| r.get::<_, i64>(0)).optional().ok().flatten().unwrap_or(1) as f64;
            let idf = (total / (1.0 + d)).ln();
            (w, (1.0 + f.ln()) * idf.max(0.0))
        })
        .collect();
    scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
    scored.truncate(n);
    Ok(scored)
}

// ---------------- related records ----------------

pub fn link_similar(st: &AppState, record_id: i64) -> Result<usize> {
    let mine: Option<Vec<u8>> = st.db.read(|c| Ok(c.query_row("SELECT embedding FROM records WHERE id=?1", [record_id], |r| r.get(0)).optional()?.flatten()))?;
    let Some(mine) = mine else { return Ok(0) };
    let q = blob_to_vec(&mine);
    let all: Vec<(i64, Vec<u8>)> = st.db.read(|c| {
        let mut s = c.prepare("SELECT id, embedding FROM records WHERE embedding IS NOT NULL AND deleted=0 AND id!=?1")?;
        let r = s.query_map([record_id], |r| Ok((r.get(0)?, r.get(1)?)))?.flatten().collect();
        Ok(r)
    })?;
    let mut scored: Vec<(i64, f32)> = all.into_iter().map(|(id, b)| (id, dot(&q, &blob_to_vec(&b)))).filter(|x| x.1 >= 0.82).collect();
    scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
    scored.truncate(5);
    st.db.write(|c| {
        c.execute("DELETE FROM links WHERE src=?1 AND kind IN ('similar','duplicate')", [record_id])?;
        for (id, s) in &scored {
            let kind = if *s >= 0.985 { "duplicate" } else { "similar" };
            c.execute("INSERT OR REPLACE INTO links(src,dst,kind,weight) VALUES(?1,?2,?3,?4)", params![record_id, id, kind, s])?;
        }
        Ok(())
    })?;
    Ok(scored.len())
}

// ---------------- AI extraction ----------------

const EXTRACT_SYSTEM: &str = r#"You turn one item from a person's digital archive into structured memory.
Return ONLY a JSON object with these keys:
"summary": 2-3 plain sentences on what this is about and what came out of it.
"topics": 2-6 broad categories (e.g. "AI software", "SaaS", "Startup ideas", "Game development", "Personal finance").
"people": names of people mentioned. "organizations": companies/orgs. "technologies": languages, frameworks, tools, models. "products": named products or apps.
"project": the name of the project this belongs to, or null if none is clear.
"items": up to 10 objects {"kind": one of decision|idea|task|question|goal|preference|plan, "text": short standalone statement,
  "evidence": a short EXACT quote copied character-for-character from the text below that supports it, "speaker": "user" or "assistant" or "document",
  "status": "open" | "done" | "abandoned"}.
Rules: never invent facts. Only include items supported by the text. Prefer what the USER said or decided. If the assistant proposed something the user did not confirm, speaker is "assistant"."#;

fn source_excerpt(c: &Connection, record_id: i64, max: usize) -> Result<(String, String, String, Vec<(String, String)>)> {
    let (title, kind, date): (String, String, Option<i64>) =
        c.query_row("SELECT title, kind, COALESCE(created_at, updated_at) FROM records WHERE id=?1", [record_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    let date = date.and_then(chrono::DateTime::from_timestamp_millis).map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_else(|| "unknown date".into());
    let mut msgs: Vec<(String, String)> = {
        let mut s = c.prepare("SELECT role, text FROM messages WHERE record_id=?1 ORDER BY idx")?;
        let v = s.query_map([record_id], |r| Ok((r.get(0)?, r.get(1)?)))?.flatten().collect();
        v
    };
    if msgs.is_empty() {
        let body: String = c.query_row("SELECT body FROM record_content WHERE record_id=?1", [record_id], |r| r.get(0)).unwrap_or_default();
        msgs.push(("document".into(), body));
    }
    // Budget: user turns get most of the space; assistant turns are clipped.
    let mut out = String::new();
    for (role, text) in &msgs {
        let cap = if role == "assistant" { 600 } else { 2500 };
        let piece = format!("[{role}] {}\n\n", truncate_chars(text.trim(), cap));
        if out.len() + piece.len() > max {
            out.push_str("[…truncated…]\n");
            break;
        }
        out.push_str(&piece);
    }
    Ok((out, format!("{title} ({kind})"), date, msgs))
}

fn squash(s: &str) -> String {
    s.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Verify a quote really occurs in the source and find who said it.
pub fn verify_evidence(quote: &str, msgs: &[(String, String)]) -> Option<String> {
    let q = squash(quote.trim_matches(|c: char| c == '"' || c == '\'' || c == '…' || c == '.'));
    if q.len() < 8 {
        return None;
    }
    for (role, text) in msgs {
        if squash(text).contains(&q) {
            return Some(role.clone());
        }
    }
    None
}

pub async fn process_record(st: &AppState, cfg: &Config, record_id: i64) -> Result<()> {
    let (excerpt, header, date, msgs) = st.db.read(|c| source_excerpt(c, record_id, 12_000))?;
    let provider = cfg.process_provider.clone();
    let model = cfg.process_model.clone();
    let prompt = format!("Item: {header}\nDate: {date}\n\n---\n{excerpt}\n---\nReturn the JSON object now.");
    // External requests are logged before sending (the data leaves even if the call fails);
    // local ones only when they succeed, to keep the log readable during outages.
    let external = ai::is_external(&provider, cfg);
    if external {
        ai::log_request(&st.db, cfg, &provider, &model, "memory extraction", prompt.len(), &[record_id]);
    }
    let raw = ai::complete(cfg, &provider, &model, EXTRACT_SYSTEM, &prompt, true).await?;
    if !external {
        ai::log_request(&st.db, cfg, &provider, &model, "memory extraction", prompt.len(), &[record_id]);
    }
    let Some(v) = ai::extract_json(&raw) else { bail!("model did not return JSON") };
    let date_ms: Option<i64> = st.db.read(|c| Ok(c.query_row("SELECT COALESCE(created_at, updated_at) FROM records WHERE id=?1", [record_id], |r| r.get(0))?))?;
    st.db.write(|c| {
        let tx = c.transaction()?;
        let summary = v.get("summary").and_then(Value::as_str).unwrap_or("").trim().to_string();
        if !summary.is_empty() {
            tx.execute("UPDATE records SET summary=?1, summary_model=?2 WHERE id=?3", params![summary, format!("{provider}:{model}"), record_id])?;
        }
        tx.execute("DELETE FROM record_entities WHERE record_id=?1 AND origin='ai'", [record_id])?;
        for (key, kind) in [("topics", "topic"), ("people", "person"), ("organizations", "org"), ("technologies", "technology"), ("products", "product")] {
            for name in v.get(key).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).take(12) {
                let name = name.trim();
                if name.len() < 2 || name.len() > 60 {
                    continue;
                }
                let eid = upsert_entity(&tx, kind, name)?;
                tx.execute("INSERT OR IGNORE INTO record_entities(record_id,entity_id,weight,origin) VALUES(?1,?2,1.0,'ai')", params![record_id, eid])?;
            }
        }
        let project_id: Option<i64> = tx.query_row("SELECT project_id FROM records WHERE id=?1", [record_id], |r| r.get(0))?;
        tx.execute("DELETE FROM memories WHERE record_id=?1 AND model IS NOT NULL", [record_id])?;
        for it in v.get("items").and_then(Value::as_array).into_iter().flatten().take(12) {
            let kind = it.get("kind").and_then(Value::as_str).unwrap_or("").to_lowercase();
            let text = it.get("text").and_then(Value::as_str).unwrap_or("").trim();
            if !MEMORY_KINDS.contains(&kind.as_str()) || text.len() < 6 {
                continue;
            }
            let quote = it.get("evidence").and_then(Value::as_str).unwrap_or("");
            let found_role = verify_evidence(quote, &msgs);
            // Origin is decided by where the verified quote appears, never by what the model claims.
            let (origin, confidence, evidence, ev_role) = match found_role.as_deref() {
                Some("user") => ("user_stated", 0.9, Some(quote), Some("user")),
                Some("document") => ("user_stated", 0.8, Some(quote), Some("document")),
                Some(r) => ("ai_inferred", 0.6, Some(quote), Some(r)),
                None => ("ai_inferred", 0.35, None, None),
            };
            let status = match it.get("status").and_then(Value::as_str) {
                Some("done") => "done",
                Some("abandoned") => "abandoned",
                _ => "active",
            };
            tx.execute(
                "INSERT INTO memories(record_id,project_id,kind,text,evidence,evidence_role,origin,confidence,status,ts,model,created_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
                params![record_id, project_id, kind, text, evidence, ev_role, origin, confidence, status, date_ms, format!("{provider}:{model}"), now_ms()],
            )?;
        }
        // Project suggestion: attach directly only when it matches an existing project.
        if project_id.is_none() {
            if let Some(pname) = v.get("project").and_then(Value::as_str).filter(|s| s.len() >= 3 && s.len() <= 60) {
                let norm = norm_name(pname);
                if let Some(pid) = tx.query_row("SELECT id FROM projects WHERE norm=?1", [&norm], |r| r.get::<_, i64>(0)).optional()? {
                    let before = json!({"project_id": null});
                    tx.execute("UPDATE records SET project_id=?1, project_origin='ai', project_confidence=0.7 WHERE id=?2", params![pid, record_id])?;
                    audit(&tx, "agent", "set_record_project", &format!("record:{record_id}"), before, json!({"project_id": pid}), &format!("model named project \"{pname}\""))?;
                } else {
                    let meta: String = tx.query_row("SELECT meta FROM records WHERE id=?1", [record_id], |r| r.get(0))?;
                    let mut m: Value = serde_json::from_str(&meta).unwrap_or(json!({}));
                    m["suggestedProject"] = json!(pname);
                    tx.execute("UPDATE records SET meta=?1 WHERE id=?2", params![m.to_string(), record_id])?;
                }
            }
        }
        tx.execute("UPDATE records SET ai_status='done', status='processed' WHERE id=?1", [record_id])?;
        tx.commit()?;
        Ok(())
    })
}

/// Background loop: keyword topics + links for every embedded record, then AI extraction when allowed.
pub async fn process_worker(st: Arc<AppState>) {
    loop {
        let cfg = st.config();
        // 1) cheap, model-free enrichment for embedded records
        let todo: Vec<i64> = st
            .db
            .read(|c| {
                let mut s = c.prepare("SELECT id FROM records WHERE status='embedded' AND deleted=0 ORDER BY COALESCE(updated_at, created_at) DESC LIMIT 100")?;
                let r = s.query_map([], |r| r.get(0))?.flatten().collect();
                Ok(r)
            })
            .unwrap_or_default();
        for rid in &todo {
            let _ = st.db.write(|c| {
                let kw = keywords(c, *rid, 6)?;
                c.execute("DELETE FROM record_entities WHERE record_id=?1 AND origin='heuristic'", [rid])?;
                for (w, s) in kw {
                    let eid = upsert_entity(c, "keyword", &w)?;
                    c.execute("INSERT OR IGNORE INTO record_entities(record_id,entity_id,weight,origin) VALUES(?1,?2,?3,'heuristic')", params![rid, eid, s])?;
                }
                c.execute("UPDATE records SET status='processed' WHERE id=?1", [rid])?;
                Ok(())
            });
            let _ = link_similar(&st, *rid);
        }
        if !todo.is_empty() {
            continue;
        }

        // 2) AI extraction, one record at a time, newest first
        let allowed = cfg.ai_ready() && cfg.ai_processing && (!ai::is_external(&cfg.process_provider, &cfg) || cfg.allow_cloud_processing);
        if !allowed {
            *st.ai_status.lock() = if !cfg.ai_ready() {
                "no AI connected".into()
            } else if !cfg.ai_processing || !cfg.allow_cloud_processing {
                "memory extraction is off".into()
            } else {
                "off".into()
            };
            st.sleep_until_woken(30).await;
            continue;
        }
        let next: Option<(i64, String)> = st
            .db
            .read(|c| {
                Ok(c.query_row(
                    "SELECT id, title FROM records WHERE ai_status='pending' AND status='processed' AND deleted=0 AND word_count >= 30
                     ORDER BY CASE WHEN kind='conversation' THEN 0 WHEN kind='capture' THEN 0 ELSE 1 END, COALESCE(updated_at, created_at) DESC LIMIT 1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?)
            })
            .unwrap_or(None);
        let Some((rid, title)) = next else {
            *st.ai_status.lock() = "idle".into();
            st.sleep_until_woken(30).await;
            continue;
        };
        *st.ai_status.lock() = format!("reading \"{}\"", truncate_chars(&title, 50));
        match process_record(&st, &cfg, rid).await {
            Ok(_) => {}
            Err(e) => {
                let msg = e.to_string();
                let _ = st.db.write(|c| {
                    c.execute("UPDATE records SET ai_status='error' WHERE id=?1", [rid])?;
                    Ok(())
                });
                let waiting = msg.contains("connect") || msg.contains("Ollama 404") || msg.contains("not found");
                // log a model outage once, not once per retry
                let last = st.ai_status.lock().clone();
                if !waiting || !last.starts_with("waiting for model") {
                    st.db.log("warn", Some("memory engine"), &format!("{title}: {msg}"));
                }
                if waiting || msg.contains("Ollama 404") || msg.contains("not found") {
                    *st.ai_status.lock() = format!("waiting for model {}: {msg}", cfg.process_model);
                    let _ = st.db.write(|c| {
                        c.execute("UPDATE records SET ai_status='pending' WHERE id=?1", [rid])?;
                        Ok(())
                    });
                    tokio::time::sleep(std::time::Duration::from_secs(60)).await;
                }
            }
        }
    }
}

// ---------------- organization agent ----------------

fn project_centroids(c: &Connection) -> Result<Vec<(i64, Vec<f32>, usize)>> {
    let mut s = c.prepare("SELECT project_id, embedding FROM records WHERE project_id IS NOT NULL AND embedding IS NOT NULL AND deleted=0")?;
    let mut acc: HashMap<i64, (Vec<f32>, usize)> = HashMap::new();
    for (pid, b) in s.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?)))?.flatten() {
        let v = blob_to_vec(&b);
        let e = acc.entry(pid).or_insert((vec![0.0; v.len()], 0));
        if e.0.len() == v.len() {
            for (a, x) in e.0.iter_mut().zip(&v) {
                *a += x;
            }
            e.1 += 1;
        }
    }
    Ok(acc
        .into_iter()
        .map(|(p, (mut v, n))| {
            crate::util::normalize(&mut v);
            (p, v, n)
        })
        .collect())
}

pub async fn run_agent(st: &AppState) -> Result<Value> {
    let cfg = st.config();
    *st.agent_status.lock() = "organizing".into();
    let auto = cfg.agent_auto_apply;
    let mut report = json!({"projectsCreated": 0, "assigned": 0, "duplicatesProposed": 0, "projectsPaused": 0, "summaries": 0});

    st.db.write(|c| {
        // 1. Projects named by the model in at least two different records become real projects.
        let mut s = c.prepare("SELECT id, json_extract(meta,'$.suggestedProject') FROM records WHERE project_id IS NULL AND deleted=0 AND json_extract(meta,'$.suggestedProject') IS NOT NULL")?;
        let rows: Vec<(i64, String)> = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.flatten().collect();
        drop(s);
        let mut groups: HashMap<String, Vec<(i64, String)>> = HashMap::new();
        for (id, name) in rows {
            groups.entry(norm_name(&name)).or_default().push((id, name));
        }
        for (_, recs) in groups.into_iter().filter(|(k, v)| v.len() >= 2 && k.len() >= 3) {
            if !auto {
                c.execute("INSERT INTO proposals(ts,kind,payload,reason) VALUES(?1,'create_project',?2,?3)", params![now_ms(), json!({"name": recs[0].1, "records": recs.iter().map(|r| r.0).collect::<Vec<_>>()}).to_string(), format!("{} items mention this project", recs.len())])?;
                continue;
            }
            let pid = get_or_create_project(c, &recs[0].1, "auto")?;
            audit(c, "agent", "create_project", &format!("project:{pid}"), json!(null), json!({"name": recs[0].1}), &format!("named in {} items", recs.len()))?;
            for (rid, _) in &recs {
                c.execute("UPDATE records SET project_id=?1, project_origin='ai', project_confidence=0.7 WHERE id=?2", params![pid, rid])?;
                audit(c, "agent", "set_record_project", &format!("record:{rid}"), json!({"project_id": null}), json!({"project_id": pid}), "suggested project")?;
            }
            report["projectsCreated"] = json!(report["projectsCreated"].as_i64().unwrap_or(0) + 1);
        }

        // 2. Unassigned records that sit very close to a project's centroid join it.
        let cents = project_centroids(c)?;
        let mut s = c.prepare("SELECT id, embedding FROM records WHERE project_id IS NULL AND embedding IS NOT NULL AND deleted=0 AND kind IN ('conversation','capture','note','document')")?;
        let rows: Vec<(i64, Vec<u8>)> = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.flatten().collect();
        drop(s);
        for (rid, b) in rows {
            let v = blob_to_vec(&b);
            let mut best: Option<(i64, f32)> = None;
            for (pid, cv, n) in &cents {
                if *n < 2 || cv.len() != v.len() {
                    continue;
                }
                let s = dot(&v, cv);
                if best.is_none_or(|b| s > b.1) {
                    best = Some((*pid, s));
                }
            }
            if let Some((pid, s)) = best.filter(|b| b.1 >= 0.82) {
                c.execute("UPDATE records SET project_id=?1, project_origin='similarity', project_confidence=?2 WHERE id=?3", params![pid, s, rid])?;
                audit(c, "agent", "set_record_project", &format!("record:{rid}"), json!({"project_id": null}), json!({"project_id": pid}), &format!("similar to project content ({s:.2})"))?;
                report["assigned"] = json!(report["assigned"].as_i64().unwrap_or(0) + 1);
            }
        }

        // 3. Near-identical records → deletion proposals (never deleted without approval).
        let mut s = c.prepare("SELECT l.src, l.dst, l.weight FROM links l WHERE l.kind='duplicate' AND l.src < l.dst
            AND NOT EXISTS (SELECT 1 FROM proposals p WHERE p.kind='delete_duplicate' AND json_extract(p.payload,'$.keep')=l.src AND json_extract(p.payload,'$.remove')=l.dst)")?;
        let dups: Vec<(i64, i64, f64)> = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.flatten().collect();
        drop(s);
        for (a, b, w) in dups {
            c.execute("INSERT INTO proposals(ts,kind,payload,reason) VALUES(?1,'delete_duplicate',?2,?3)", params![now_ms(), json!({"keep": a, "remove": b}).to_string(), format!("content is {:.1}% similar", w * 100.0)])?;
            report["duplicatesProposed"] = json!(report["duplicatesProposed"].as_i64().unwrap_or(0) + 1);
        }

        // 4. Projects with no activity for 60 days and open ideas/tasks → marked paused (unfinished).
        let cutoff = now_ms() - 60 * 86_400_000;
        let mut s = c.prepare("SELECT p.id, p.status, MAX(COALESCE(r.updated_at, r.created_at)) FROM projects p JOIN records r ON r.project_id=p.id AND r.deleted=0 WHERE p.status='active' AND p.origin!='user' GROUP BY p.id")?;
        let rows: Vec<(i64, String, Option<i64>)> = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.flatten().collect();
        drop(s);
        for (pid, status, last) in rows {
            if last.is_some_and(|l| l < cutoff) {
                let open: i64 = c.query_row("SELECT COUNT(*) FROM memories WHERE project_id=?1 AND kind IN ('task','idea','plan','goal') AND status='active'", [pid], |r| r.get(0))?;
                c.execute("UPDATE projects SET status='paused' WHERE id=?1", [pid])?;
                audit(c, "agent", "set_project_status", &format!("project:{pid}"), json!({"status": status}), json!({"status": "paused"}), &format!("no activity for 60+ days; {open} open ideas/tasks"))?;
                report["projectsPaused"] = json!(report["projectsPaused"].as_i64().unwrap_or(0) + 1);
            }
        }
        // memories inherit their record's project
        c.execute("UPDATE memories SET project_id=(SELECT project_id FROM records r WHERE r.id=memories.record_id) WHERE project_id IS NOT (SELECT project_id FROM records r WHERE r.id=memories.record_id)", [])?;
        Ok(())
    })?;

    // 5. Project summaries for projects that changed since their last summary (needs a model).
    let allowed = cfg.ai_ready() && cfg.ai_processing && (!ai::is_external(&cfg.process_provider, &cfg) || cfg.allow_cloud_processing);
    if allowed {
        let stale: Vec<i64> = st.db.read(|c| {
            let mut s = c.prepare("SELECT p.id FROM projects p WHERE (SELECT COUNT(*) FROM records r WHERE r.project_id=p.id AND r.summary IS NOT NULL) >= 1
              AND (p.summary IS NULL OR COALESCE((SELECT value FROM settings WHERE key='project_summary_n:'||p.id),'') != CAST((SELECT COUNT(*) FROM records r WHERE r.project_id=p.id AND r.summary IS NOT NULL) AS TEXT)) ORDER BY p.updated_at DESC LIMIT 5")?;
            let r = s.query_map([], |r| r.get(0))?.flatten().collect();
            Ok(r)
        })?;
        for pid in stale {
            if summarize_project(st, &cfg, pid).await.is_ok() {
                report["summaries"] = json!(report["summaries"].as_i64().unwrap_or(0) + 1);
            }
        }
    }
    let _ = st.db.set_setting("agent_last_run", &now_ms().to_string());
    st.db.log("info", Some("organizer"), &format!("agent run: {report}"));
    *st.agent_status.lock() = "idle".into();
    Ok(report)
}

pub async fn summarize_project(st: &AppState, cfg: &Config, pid: i64) -> Result<()> {
    let (name, items) = st.db.read(|c| {
        let name: String = c.query_row("SELECT name FROM projects WHERE id=?1", [pid], |r| r.get(0))?;
        let mut s = c.prepare("SELECT COALESCE(created_at,updated_at), title, summary FROM records WHERE project_id=?1 AND deleted=0 AND summary IS NOT NULL ORDER BY COALESCE(created_at,updated_at) LIMIT 60")?;
        let mut items = String::new();
        for (d, t, sm) in s.query_map([pid], |r| Ok((r.get::<_, Option<i64>>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?.flatten() {
            let d = d.and_then(chrono::DateTime::from_timestamp_millis).map(|x| x.format("%Y-%m-%d").to_string()).unwrap_or("?".into());
            items.push_str(&format!("- {d} {t}: {sm}\n"));
        }
        Ok((name, items))
    })?;
    let prompt = format!("Project: {name}\nDated summaries of related items:\n{items}\nWrite a 3-5 sentence description of this project: what it is, how it evolved, and its current state. Use only the information above.");
    ai::log_request(&st.db, cfg, &cfg.process_provider, &cfg.process_model, "project summary", prompt.len(), &[]);
    let out = ai::complete(cfg, &cfg.process_provider, &cfg.process_model, "You write concise, factual project descriptions.", &prompt, false).await?;
    st.db.write(|c| {
        c.execute("UPDATE projects SET summary=?1, summary_model=?2 WHERE id=?3", params![out.trim(), format!("{}:{}", cfg.process_provider, cfg.process_model), pid])?;
        let n: i64 = c.query_row("SELECT COUNT(*) FROM records WHERE project_id=?1 AND summary IS NOT NULL", [pid], |r| r.get(0))?;
        c.execute("INSERT INTO settings(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value", params![format!("project_summary_n:{pid}"), n.to_string()])?;
        Ok(())
    })
}

pub async fn agent_worker(st: Arc<AppState>) {
    tokio::time::sleep(std::time::Duration::from_secs(90)).await;
    loop {
        let cfg = st.config();
        if cfg.agent_enabled {
            if let Err(e) = run_agent(&st).await {
                st.db.log("error", Some("organizer"), &e.to_string());
                *st.agent_status.lock() = format!("error: {e}");
            }
        }
        tokio::time::sleep(std::time::Duration::from_secs(cfg.agent_interval_min.max(5) * 60)).await;
    }
}

// ---------------- user-facing project operations (audited) ----------------

pub fn set_record_project(c: &Connection, rid: i64, pid: Option<i64>, actor: &str) -> Result<()> {
    let before: Option<i64> = c.query_row("SELECT project_id FROM records WHERE id=?1", [rid], |r| r.get(0))?;
    c.execute("UPDATE records SET project_id=?1, project_origin='user', project_confidence=1.0 WHERE id=?2", params![pid, rid])?;
    c.execute("UPDATE memories SET project_id=?1 WHERE record_id=?2", params![pid, rid])?;
    audit(c, actor, "set_record_project", &format!("record:{rid}"), json!({"project_id": before}), json!({"project_id": pid}), "manual")?;
    Ok(())
}

pub fn merge_projects(c: &mut Connection, keep: i64, remove: i64) -> Result<()> {
    let tx = c.transaction()?;
    let moved: Vec<i64> = {
        let mut s = tx.prepare("SELECT id FROM records WHERE project_id=?1")?;
        let v = s.query_map([remove], |r| r.get(0))?.flatten().collect();
        v
    };
    let row: (String, String, String) = tx.query_row("SELECT name, norm, aliases FROM projects WHERE id=?1", [remove], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    tx.execute("UPDATE records SET project_id=?1 WHERE project_id=?2", params![keep, remove])?;
    tx.execute("UPDATE memories SET project_id=?1 WHERE project_id=?2", params![keep, remove])?;
    let mut aliases: Vec<String> = serde_json::from_str(&tx.query_row("SELECT aliases FROM projects WHERE id=?1", [keep], |r| r.get::<_, String>(0))?).unwrap_or_default();
    aliases.extend(serde_json::from_str::<Vec<String>>(&row.2).unwrap_or_default());
    aliases.sort();
    aliases.dedup();
    tx.execute("UPDATE projects SET aliases=?1, origin='user' WHERE id=?2", params![serde_json::to_string(&aliases)?, keep])?;
    tx.execute("DELETE FROM projects WHERE id=?1", [remove])?;
    audit(&tx, "user", "merge_projects", &format!("project:{keep}"), json!({"removed": {"id": remove, "name": row.0, "norm": row.1, "aliases": row.2}, "records": moved}), json!({"into": keep}), "manual merge")?;
    tx.commit()?;
    Ok(())
}

pub fn undo(c: &mut Connection, audit_id: i64) -> Result<()> {
    let (action, target, before, undone): (String, String, String, i64) =
        c.query_row("SELECT action, target, COALESCE(before,'null'), undone FROM audit WHERE id=?1", [audit_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
    if undone == 1 {
        bail!("already undone");
    }
    let before: Value = serde_json::from_str(&before)?;
    let id: i64 = target.split(':').nth(1).and_then(|x| x.parse().ok()).unwrap_or(0);
    let tx = c.transaction()?;
    match action.as_str() {
        "set_record_project" => {
            let pid = before.get("project_id").and_then(Value::as_i64);
            tx.execute("UPDATE records SET project_id=?1, project_origin='user' WHERE id=?2", params![pid, id])?;
            tx.execute("UPDATE memories SET project_id=?1 WHERE record_id=?2", params![pid, id])?;
        }
        "set_project_status" => {
            tx.execute("UPDATE projects SET status=?1 WHERE id=?2", params![before["status"].as_str().unwrap_or("active"), id])?;
        }
        "rename_project" => {
            tx.execute("UPDATE projects SET name=?1 WHERE id=?2", params![before["name"].as_str().unwrap_or(""), id])?;
        }
        "create_project" => {
            tx.execute("UPDATE records SET project_id=NULL WHERE project_id=?1 AND project_origin!='user'", [id])?;
            tx.execute("DELETE FROM projects WHERE id=?1 AND NOT EXISTS (SELECT 1 FROM records WHERE project_id=?1)", [id])?;
        }
        "merge_projects" => {
            let r = &before["removed"];
            tx.execute(
                "INSERT INTO projects(id,name,norm,aliases,origin,created_at,updated_at) VALUES(?1,?2,?3,?4,'user',?5,?5)",
                params![r["id"].as_i64(), r["name"].as_str(), r["norm"].as_str(), r["aliases"].as_str(), now_ms()],
            )?;
            for rid in before["records"].as_array().into_iter().flatten().filter_map(Value::as_i64) {
                tx.execute("UPDATE records SET project_id=?1 WHERE id=?2", params![r["id"].as_i64(), rid])?;
                tx.execute("UPDATE memories SET project_id=?1 WHERE record_id=?2", params![r["id"].as_i64(), rid])?;
            }
        }
        "create_note" => {
            tx.execute("DELETE FROM notes WHERE id=?1", [id])?;
        }
        "update_note" => {
            tx.execute(
                "UPDATE notes SET text=?1, status=?2, origin=COALESCE(?3, origin), evidence=CASE WHEN ?3 IS NULL THEN evidence ELSE ?4 END, updated_at=?5 WHERE id=?6",
                params![before["text"].as_str().unwrap_or(""), before["status"].as_str().unwrap_or("active"), before["origin"].as_str(), before["evidence"].as_str(), now_ms(), id],
            )?;
        }
        "set_memory_status" => {
            tx.execute("UPDATE memories SET status=?1 WHERE id=?2", params![before["status"].as_str().unwrap_or("active"), id])?;
        }
        other => bail!("{other} cannot be undone"),
    }
    tx.execute("UPDATE audit SET undone=1 WHERE id=?1", [audit_id])?;
    audit(&tx, "user", "undo", &format!("audit:{audit_id}"), json!(null), json!(null), &format!("undo {action}"))?;
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn evidence_must_exist() {
        let msgs = vec![("user".to_string(), "I decided to use   Tauri for the desktop shell.".to_string()), ("assistant".to_string(), "You could add OCR later.".to_string())];
        assert_eq!(verify_evidence("decided to use Tauri for the desktop", &msgs).as_deref(), Some("user"));
        assert_eq!(verify_evidence("You could add OCR later", &msgs).as_deref(), Some("assistant"));
        assert_eq!(verify_evidence("I chose Electron", &msgs), None);
    }
    #[test]
    fn merge_and_undo() {
        let mut c = Connection::open_in_memory().unwrap();
        crate::db::migrate(&c).unwrap();
        let a = get_or_create_project(&c, "MeetBot", "auto").unwrap();
        let b = get_or_create_project(&c, "Meeting Assistant", "auto").unwrap();
        c.execute("INSERT INTO records(uid,source_id,source_kind,kind,title,indexed_at,content_hash,project_id) VALUES('x','s','k','conversation','t',0,'h',?1)", [b]).unwrap();
        merge_projects(&mut c, a, b).unwrap();
        let pid: i64 = c.query_row("SELECT project_id FROM records", [], |r| r.get(0)).unwrap();
        assert_eq!(pid, a);
        let aid: i64 = c.query_row("SELECT id FROM audit WHERE action='merge_projects'", [], |r| r.get(0)).unwrap();
        undo(&mut c, aid).unwrap();
        let pid: i64 = c.query_row("SELECT project_id FROM records", [], |r| r.get(0)).unwrap();
        assert_eq!(pid, b);
        assert!(undo(&mut c, aid).is_err());
    }
}
