//! REST endpoints for the 2026-11-27 features (merged into /api, behind the same token check).
use crate::api::ApiError;
use crate::brainx;
use crate::importers::{Msg, Parsed};
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use rusqlite::OptionalExtension;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

type S = State<Arc<AppState>>;
type R = Result<Json<Value>, ApiError>;

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/ingest", post(ingest))
        .route("/records/{id}/versions", get(versions))
        .route("/records/{id}/versions/{vid}", get(version))
        .route("/records/{id}/versions/{vid}/restore", post(restore))
        .route("/records/{id}/exclude", post(exclude))
        .route("/records/{id}/include", post(include))
        .route("/records/{id}/tags", get(record_tags).post(add_tags))
        .route("/records/{id}/extra", get(record_extra))
        .route("/records/{id}/transcript", post(transcript))
        .route("/excluded", get(excluded))
        .route("/tags", get(tags))
        .route("/tags/pending", get(pending_tags))
        .route("/tags/entries", get(tag_entries))
        .route("/tags/{id}/{decision}", post(decide_tag))
        .route("/filings", get(filings))
        .route("/filings/{id}", post(decide_filing))
        .route("/imports", get(imports))
        .route("/mdnotes", get(list_notes).post(save_note))
        .route("/mdnotes/daily", post(daily))
        .route("/mdnotes/{key}", get(read_note))
        .route("/mdnotes/{key}/versions", get(note_versions))
        .route("/mdnotes/{key}/revert", post(revert_note))
        .route("/resume", post(resume))
        .route("/ai/organise", post(ai_organise))
        .route("/extras", get(extras))
        .route("/stamps/run", post(stamp_run))
        .route("/aggregate", post(aggregate))
        .route("/records/{id}/stamp/verify", post(stamp_verify))
}

// ---------------- live capture (browser extension) ----------------

#[derive(Deserialize)]
struct InMsg {
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    conversation_id: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(alias = "speaker")]
    role: String,
    text: String,
    #[serde(default)]
    ts: Option<i64>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum IngestBody {
    Conversation { source: String, conversation_id: String, #[serde(default)] title: Option<String>, #[serde(default)] url: Option<String>, messages: Vec<InMsg> },
    Many(Vec<InMsg>),
    One(InMsg),
}

fn norm_role(r: &str) -> &'static str {
    match r.to_lowercase().as_str() {
        "user" | "human" | "me" => "user",
        _ => "assistant",
    }
}

/// Messages captured live from claude.ai / ChatGPT / Gemini. Messages of one tab session share a
/// conversation id and become one entry; new messages are appended, nothing is removed.
async fn ingest(State(st): S, Json(b): Json<IngestBody>) -> R {
    if !st.config().capture_enabled {
        return Err(anyhow::anyhow!("Browser capture is off. Turn it on in Mindcorpus → Settings → Capture & proofs.").into());
    }
    let msgs: Vec<InMsg> = match b {
        IngestBody::Conversation { source, conversation_id, title, url, messages } => messages
            .into_iter()
            .map(|mut m| {
                m.source.get_or_insert(source.clone());
                m.conversation_id.get_or_insert(conversation_id.clone());
                if m.title.is_none() {
                    m.title = title.clone();
                }
                if m.url.is_none() {
                    m.url = url.clone();
                }
                m
            })
            .collect(),
        IngestBody::Many(v) => v,
        IngestBody::One(m) => vec![m],
    };
    let mut groups: std::collections::BTreeMap<(String, String), Vec<InMsg>> = Default::default();
    for m in msgs {
        if m.text.trim().is_empty() {
            continue;
        }
        let src = m.source.clone().unwrap_or_else(|| "browser".into()).to_lowercase();
        let src = match src.as_str() {
            s if s.contains("claude") => "claude",
            s if s.contains("openai") || s.contains("chatgpt") => "chatgpt",
            s if s.contains("gemini") => "gemini",
            _ => "browser",
        }
        .to_string();
        let cid = m.conversation_id.clone().unwrap_or_else(|| format!("{}", chrono::Local::now().format("%Y%m%d")));
        groups.entry((src, cid)).or_default().push(m);
    }
    if groups.is_empty() {
        return Err(anyhow::anyhow!("no messages with text").into());
    }
    let mut ids = vec![];
    for ((src, cid), new) in groups {
        let uid = format!("live:{src}:{cid}");
        let st2 = st.clone();
        let id = tokio::task::spawn_blocking(move || -> anyhow::Result<i64> {
            st2.db.write(|c| {
                let existing: Option<(i64, String, Option<String>)> = c.query_row("SELECT id, title, url FROM records WHERE uid=?1", [&uid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?;
                let mut messages: Vec<Msg> = match &existing {
                    Some((id, _, _)) => {
                        let mut s = c.prepare("SELECT role, ts, text FROM messages WHERE record_id=?1 ORDER BY idx")?;
                        let v = s.query_map([id], |r| Ok(Msg { role: r.get(0)?, ts: r.get(1)?, text: r.get(2)? }))?.flatten().collect();
                        v
                    }
                    None => vec![],
                };
                let first_title = new.iter().find_map(|m| m.title.clone()).filter(|t| !t.trim().is_empty());
                let url = new.iter().find_map(|m| m.url.clone()).or(existing.as_ref().and_then(|e| e.2.clone()));
                for m in &new {
                    let role = norm_role(&m.role).to_string();
                    let text = m.text.trim().to_string();
                    // Reopening a chat re-sends it: skip messages already stored. Short ones ("ok",
                    // "continue") repeat legitimately, so for those only the last few are compared.
                    let seen = if text.chars().count() > 40 {
                        messages.iter().any(|x| x.role == role && x.text == text)
                    } else {
                        messages.iter().rev().take(4).any(|x| x.role == role && x.text == text)
                    };
                    if seen {
                        continue;
                    }
                    messages.push(Msg { role, ts: Some(m.ts.unwrap_or_else(crate::util::now_ms)), text });
                }
                let title = first_title
                    .or(existing.as_ref().map(|e| e.1.clone()))
                    .unwrap_or_else(|| crate::importers::title_from(messages.first().map(|m| m.text.as_str()).unwrap_or(""), "Captured chat"));
                let p = Parsed {
                    uid: uid.clone(),
                    kind: "conversation".into(),
                    title,
                    url,
                    created_at: messages.first().and_then(|m| m.ts),
                    updated_at: messages.last().and_then(|m| m.ts),
                    meta: json!({"captured_by": "browser extension", "conversation_id": cid}),
                    messages,
                    ..Default::default()
                };
                Ok(crate::ingest::ingest(c, "browser-capture", &src, &p)?.1)
            })
        })
        .await??;
        ids.push(id);
    }
    st.wake_workers();
    Ok(Json(json!({"ok": true, "entry_id": ids[0], "entry_ids": ids})))
}

// ---------------- versions, not mine, tags, filings ----------------

async fn versions(State(st): S, Path(id): Path<i64>) -> R {
    Ok(Json(json!(st.db.read(|c| brainx::versions(c, id))?)))
}
async fn version(State(st): S, Path((id, vid)): Path<(i64, i64)>) -> R {
    Ok(Json(st.db.read(|c| brainx::version_body(c, id, vid))?))
}
async fn restore(State(st): S, Path((id, vid)): Path<(i64, i64)>) -> R {
    let new = st.db.write(|c| brainx::restore_version(c, id, vid))?;
    Ok(Json(json!({"ok": true, "version_id": new})))
}

#[derive(Deserialize)]
struct TranscriptBody {
    text: String,
    #[serde(default)]
    service: String,
}
/// Hook for a transcription service: puts the words of a voice memo into its entry. The stub made at import
/// stays as the first version, the transcript is saved as a new version authored by the service (machine words,
/// kept apart from what the user wrote), and a later folder rescan of the unchanged audio file leaves it alone.
async fn transcript(State(st): S, Path(id): Path<i64>, Json(b): Json<TranscriptBody>) -> R {
    let text = b.text.trim().to_string();
    if text.is_empty() {
        return Err(anyhow::anyhow!("the transcript is empty").into());
    }
    let service = if b.service.trim().is_empty() { "unknown".to_string() } else { b.service.trim().to_string() };
    let vid = st.db.write(|c| {
        type Row = (String, String, String, String, String, Option<String>, Option<i64>, Option<i64>, String, String);
        let row: Option<Row> = c
            .query_row(
                "SELECT uid, source_id, source_kind, kind, title, path, created_at, updated_at, meta, content_hash FROM records WHERE id=?1 AND deleted IN (0,1)",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?, r.get(9)?)),
            )
            .optional()?;
        let Some((uid, sid, skind, kind, title, path, created, updated, meta, stub_hash)) = row else { anyhow::bail!("no such entry") };
        if kind != "voice_memo" {
            anyhow::bail!("only voice memos take a transcript");
        }
        let mut meta: Value = serde_json::from_str(&meta).unwrap_or(json!({}));
        meta["transcription_pending"] = json!(false);
        meta["transcribed_by"] = json!(service);
        meta["transcribed_at"] = json!(crate::util::now_ms());
        let p = Parsed { uid, kind, title: title.clone(), path, url: None, created_at: created, updated_at: updated, messages: vec![], body: text.clone(), meta, project_hint: None };
        brainx::SKIP_VERSIONING.with(|f| f.set(true));
        let r = crate::ingest::ingest(c, &sid, &skind, &p);
        brainx::SKIP_VERSIONING.with(|f| f.set(false));
        let (_, rid) = r?;
        let vid = brainx::add_version(c, rid, &format!("transcription:{service}"), &title, &p.full_text(), "Transcript added")?;
        // keep the audio file's own fingerprint, so rescanning the same file does not put the stub back
        c.execute("UPDATE records SET content_hash=?1 WHERE id=?2", rusqlite::params![stub_hash, rid])?;
        Ok(vid)
    })?;
    st.index.write().remove_record(id);
    st.db.log("info", Some("voice memo"), &format!("Transcript added to entry {id} by {service}"));
    Ok(Json(json!({"ok": true, "version_id": vid})))
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Reason {
    reason: String,
}
async fn exclude(State(st): S, Path(id): Path<i64>, body: Option<Json<Reason>>) -> R {
    let reason = body.map(|b| b.0.reason).filter(|r| !r.trim().is_empty()).unwrap_or_else(|| "Not mine".into());
    st.db.write(|c| brainx::exclude(c, id, &reason, "user"))?;
    st.index.write().remove_record(id);
    Ok(Json(json!({"ok": true})))
}
async fn include(State(st): S, Path(id): Path<i64>) -> R {
    st.db.write(|c| brainx::include(c, id, "user"))?;
    // Put its vectors back in the search index.
    let kept: Vec<(i64, Vec<u8>)> = st.db.read(|c| {
        let mut s = c.prepare("SELECT id, embedding FROM chunks WHERE record_id=?1 AND embedding IS NOT NULL")?;
        let v = s.query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?.flatten().collect();
        Ok(v)
    })?;
    let mut idx = st.index.write();
    idx.remove_record(id);
    for (cid, b) in kept {
        idx.add(cid, id, &crate::util::blob_to_vec(&b));
    }
    Ok(Json(json!({"ok": true})))
}
async fn excluded(State(st): S) -> R {
    let v = st.db.read(|c| {
        let mut s = c.prepare("SELECT id, title, excluded_at, excluded_reason FROM records WHERE deleted=3 ORDER BY excluded_at DESC LIMIT 500")?;
        let v: Vec<Value> = s.query_map([], |r| Ok(json!({"id": r.get::<_, i64>(0)?, "title": r.get::<_, String>(1)?, "excluded_at": r.get::<_, Option<i64>>(2)?, "reason": r.get::<_, Option<String>>(3)?})))?.flatten().collect();
        Ok(v)
    })?;
    Ok(Json(json!(v)))
}
async fn record_tags(State(st): S, Path(id): Path<i64>) -> R {
    Ok(Json(json!(st.db.read(|c| brainx::record_tags(c, id))?)))
}
#[derive(Deserialize)]
struct TagsBody {
    tags: Vec<String>,
}
/// Tags the user adds themself are confirmed straight away.
async fn add_tags(State(st): S, Path(id): Path<i64>, Json(b): Json<TagsBody>) -> R {
    st.db.write(|c| {
        brainx::propose_tags(c, &[id], &b.tags, "default", "user")?;
        c.execute("UPDATE entry_tags SET status='confirmed', decided_at=?1 WHERE record_id=?2 AND author='user' AND status='proposed'", rusqlite::params![crate::util::now_ms(), id])?;
        Ok(())
    })?;
    Ok(Json(json!(st.db.read(|c| brainx::record_tags(c, id))?)))
}
/// Everything the entry panel shows besides the original: tags, version count, date proof, exclusion.
async fn record_extra(State(st): S, Path(id): Path<i64>) -> R {
    let v = st.db.read(|c| {
        let n: i64 = c.query_row("SELECT COUNT(*) FROM entry_versions WHERE record_id=?1", [id], |r| r.get(0))?;
        let (deleted, reason): (i64, Option<String>) = c.query_row("SELECT deleted, excluded_reason FROM records WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(json!({"versions": n, "tags": brainx::record_tags(c, id)?, "stamp": crate::stamps::stamp_info(c, id)?, "excluded": deleted == brainx::EXCLUDED, "excluded_reason": reason}))
    })?;
    Ok(Json(v))
}
async fn tags(State(st): S) -> R {
    Ok(Json(json!(st.db.read(|c| brainx::list_tags(c, None))?)))
}
async fn pending_tags(State(st): S) -> R {
    Ok(Json(json!(st.db.read(brainx::pending_tags)?)))
}
async fn decide_tag(State(st): S, Path((id, decision)): Path<(i64, String)>) -> R {
    st.db.write(|c| brainx::decide_tag(c, id, decision == "confirm"))?;
    Ok(Json(json!({"ok": true})))
}
async fn filings(State(st): S) -> R {
    Ok(Json(json!(st.db.read(brainx::pending_filings)?)))
}
#[derive(Deserialize)]
struct FilingBody {
    accept: bool,
    #[serde(default)]
    folder: Option<String>,
}
async fn decide_filing(State(st): S, Path(id): Path<i64>, Json(b): Json<FilingBody>) -> R {
    let moved = st.db.write(|c| brainx::decide_filing(c, id, b.accept, b.folder.as_deref()))?;
    Ok(Json(json!({"ok": true, "moved": moved})))
}
async fn imports(State(st): S) -> R {
    Ok(Json(json!(st.db.read(brainx::import_status)?)))
}

// ---------------- notes ----------------

async fn list_notes(State(st): S) -> R {
    Ok(Json(json!(brainx::list_notes(&st, None)?)))
}
#[derive(Deserialize)]
struct NoteBody {
    title: String,
    content: String,
    #[serde(default)]
    record_id: Option<i64>,
}
async fn save_note(State(st): S, Json(b): Json<NoteBody>) -> R {
    let (nid, vid) = brainx::write_note(&st, &b.title, &b.content, "user", None, b.record_id)?;
    Ok(Json(json!({"ok": true, "note_id": nid, "version_id": vid, "title": format!("Daily {}", chrono::Local::now().format("%Y-%m-%d"))})))
}
async fn read_note(State(st): S, Path(key): Path<String>) -> R {
    Ok(Json(brainx::read_note(&st, &key)?))
}
async fn note_versions(State(st): S, Path(key): Path<String>) -> R {
    Ok(Json(json!(brainx::note_versions(&st, &key)?)))
}
async fn revert_note(State(st): S, Path(key): Path<String>) -> R {
    let vid = brainx::revert_agent_changes(&st, &key)?;
    Ok(Json(json!({"ok": true, "version_id": vid})))
}
#[derive(Deserialize)]
struct TextBody {
    text: String,
}
async fn daily(State(st): S, Json(b): Json<TextBody>) -> R {
    if b.text.trim().is_empty() {
        return Err(anyhow::anyhow!("nothing to add").into());
    }
    let (nid, vid) = brainx::append_daily(&st, &b.text, "user")?;
    Ok(Json(json!({"ok": true, "note_id": nid, "version_id": vid, "title": format!("Daily {}", chrono::Local::now().format("%Y-%m-%d"))})))
}

// ---------------- résumé, date proofs ----------------

async fn resume(State(st): S, Json(b): Json<TextBody>) -> R {
    let items = brainx::check_resume(&st, &b.text).await?;
    let count = |s: &str| items.iter().filter(|i| i["status"] == s).count();
    Ok(Json(json!({"items": items, "supported": count("supported"), "thin": count("thin"), "missing": count("missing")})))
}
async fn stamp_run(State(st): S) -> R {
    Ok(Json(crate::stamps::stamp_now(&st, None).await?))
}
async fn stamp_verify(State(st): S, Path(id): Path<i64>) -> R {
    Ok(Json(crate::stamps::verify(&st, id).await?))
}

// ---------------- table builder / waves ----------------

#[derive(Deserialize)]
struct AggBody {
    x: String,
    #[serde(default)]
    y: Option<String>,
    #[serde(default)]
    filter_dim: Option<String>,
    #[serde(default)]
    filter_value: Option<String>,
}

struct Row {
    date: Option<i64>,
    folder: String,
    source: String,
    kind: String,
    tags: Vec<String>,
    speakers: Vec<String>,
}

fn dim_values(r: &Row, dim: &str) -> Vec<String> {
    let time = |fmt: &str| r.date.and_then(chrono::DateTime::from_timestamp_millis).map(|d| d.with_timezone(&chrono::Local).format(fmt).to_string());
    match dim {
        "day" => time("%Y-%m-%d").into_iter().collect(),
        "week" => time("%G-W%V").into_iter().collect(),
        "month" => time("%Y-%m").into_iter().collect(),
        "year" => time("%Y").into_iter().collect(),
        "folder" | "project" => vec![r.folder.clone()],
        "source" => vec![r.source.clone()],
        "kind" => vec![r.kind.clone()],
        "speaker" => r.speakers.clone(),
        "tag" => if r.tags.is_empty() { vec!["(no tag)".into()] } else { r.tags.clone() },
        d if d.starts_with("tag:") => vec![if r.tags.iter().any(|t| t == &d[4..]) { format!("{}: yes", &d[4..]) } else { format!("{}: no", &d[4..]) }],
        _ => vec![],
    }
}

/// Counts entries along one or two dimensions (each entry counted once per value it has).
async fn aggregate(State(st): S, Json(b): Json<AggBody>) -> R {
    let rows: Vec<Row> = st.db.read(|c| {
        let mut tags: std::collections::HashMap<i64, Vec<String>> = Default::default();
        let mut s = c.prepare("SELECT record_id, tag_name FROM entry_tags WHERE status!='rejected'")?;
        for (rid, t) in s.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?.flatten() {
            tags.entry(rid).or_default().push(t);
        }
        let mut sp: std::collections::HashMap<i64, Vec<String>> = Default::default();
        let mut s = c.prepare("SELECT DISTINCT record_id, role FROM messages")?;
        for (rid, role) in s.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?.flatten() {
            sp.entry(rid).or_default().push(if role == "user" { "user".into() } else { "AI".into() });
        }
        let mut s = c.prepare("SELECT r.id, COALESCE(r.created_at, r.updated_at), COALESCE(p.name, 'Inbox'), r.source_kind, r.kind FROM records r LEFT JOIN projects p ON p.id=r.project_id WHERE r.deleted=0")?;
        let v = s
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?)))?
            .flatten()
            .map(|(id, date, folder, source, kind)| Row { date, folder, source, kind, tags: tags.remove(&id).unwrap_or_default(), speakers: sp.remove(&id).unwrap_or_else(|| vec!["user".into()]) })
            .collect();
        Ok(v)
    })?;
    let mut cells: std::collections::BTreeMap<(String, String), i64> = Default::default();
    for r in &rows {
        if let (Some(fd), Some(fv)) = (b.filter_dim.as_deref(), b.filter_value.as_deref()) {
            if !fd.is_empty() && !dim_values(r, fd).iter().any(|v| v == fv) {
                continue;
            }
        }
        let ys = match b.y.as_deref().filter(|y| !y.is_empty()) {
            Some(y) => dim_values(r, y),
            None => vec!["entries".into()],
        };
        for x in dim_values(r, &b.x) {
            for y in &ys {
                *cells.entry((x.clone(), y.clone())).or_default() += 1;
            }
        }
    }
    let cells: Vec<Value> = cells.into_iter().map(|((x, y), n)| json!({"x": x, "y": y, "count": n})).collect();
    Ok(Json(json!({"cells": cells, "entries": rows.len()})))
}

// ---------------- AI tagging and filing (proposals only; the user decides) ----------------
#[derive(Deserialize)]
struct OrgBody {
    /// "tags" or "folders"
    task: String,
    #[serde(default)]
    limit: Option<usize>,
    /// Optional fixed tag list ("schema"); the model may only pick from it.
    #[serde(default)]
    schema: Option<String>,
    #[serde(default)]
    allowed: Vec<String>,
    /// Must be true for an external model, every time.
    #[serde(default)]
    consent: bool,
}

async fn ai_organise(State(st): S, Json(b): Json<OrgBody>) -> R {
    let cfg = crate::ai::Config::load(&st.db);
    if !cfg.ai_ready() {
        return Err(anyhow::anyhow!("no AI model is set up (Settings → AI)").into());
    }
    let (provider, model) = (cfg.process_provider.clone(), cfg.process_model.clone());
    let limit = b.limit.unwrap_or(40).clamp(1, 200);
    // Inbox = entries not filed in any folder, newest first. Only title + a short excerpt leaves this computer.
    let rows: Vec<(i64, String, String)> = st.db.read(|c| {
        let mut q = c.prepare("SELECT r.id, r.title, COALESCE(r.summary, substr(rc.body,1,500), '') FROM records r LEFT JOIN record_content rc ON rc.record_id=r.id WHERE r.deleted=0 AND r.project_id IS NULL ORDER BY COALESCE(r.updated_at, r.created_at) DESC LIMIT ?1")?;
        let v = q.query_map([limit as i64], |r| Ok((r.get(0)?, r.get::<_, Option<String>>(1)?.unwrap_or_default(), r.get(2)?)))?.collect::<Result<Vec<_>, _>>()?;
        Ok(v)
    })?;
    if rows.is_empty() {
        return Ok(Json(json!({"proposed": 0, "note": "the inbox is empty"})));
    }
    let listing: String = rows.iter().map(|(id, t, x)| format!("[{id}] {} — {}\n", crate::util::truncate_chars(t, 120), crate::util::truncate_chars(&x.replace('\n', " "), 300))).collect();
    let external = crate::ai::is_external(&provider, &cfg);
    if external && !b.consent {
        return Ok(Json(json!({"needs_consent": true, "provider": crate::ai::provider_label(&provider), "model": model, "entries": rows.len(), "chars": listing.len()})));
    }
    let folders: Vec<String> = st.db.read(|c| Ok(brainx::list_folders(c)?.into_iter().filter_map(|f| f["folder"].as_str().map(String::from)).filter(|f| f != "Inbox").take(60).collect()))?;
    let (system, user) = if b.task == "folders" {
        ("You file notes into folders. Reply with JSON only.".to_string(),
         format!("Existing folders: {}\n\nGroup these entries into folders. Prefer an existing folder; invent a short new folder name only when none fits. Leave out entries you are unsure about.\nReply as {{\"filings\":[{{\"folder\":\"...\",\"ids\":[1,2],\"reason\":\"one short sentence\"}}]}}\n\nEntries:\n{listing}", folders.join(", ")))
    } else {
        let rule = if b.allowed.is_empty() { "Use 1 to 3 short lowercase tags per entry.".to_string() } else { format!("Use only these tags: {}.", b.allowed.join(", ")) };
        ("You tag notes. Reply with JSON only.".to_string(),
         format!("{rule} Leave out entries you are unsure about.\nReply as {{\"tags\":[{{\"id\":1,\"tags\":[\"...\"]}}]}}\n\nEntries:\n{listing}"))
    };
    let ids: Vec<i64> = rows.iter().map(|r| r.0).collect();
    crate::ai::log_request(&st.db, &cfg, &provider, &model, if b.task == "folders" { "make my folders" } else { "tag inbox items" }, user.len(), &ids);
    let raw = crate::ai::complete(&cfg, &provider, &model, &system, &user, true).await?;
    let v = crate::ai::extract_json(&raw).ok_or_else(|| anyhow::anyhow!("the model did not reply with JSON"))?;
    let author = format!("agent:{}", provider);
    let mut proposed = 0usize;
    if b.task == "folders" {
        for f in v["filings"].as_array().cloned().unwrap_or_default() {
            let fids: Vec<i64> = f["ids"].as_array().map(|a| a.iter().filter_map(|x| x.as_i64()).filter(|x| ids.contains(x)).collect()).unwrap_or_default();
            let name = f["folder"].as_str().unwrap_or("").trim().to_string();
            if fids.is_empty() || name.is_empty() {
                continue;
            }
            let reason = f["reason"].as_str().unwrap_or("").to_string();
            st.db.write(|c| brainx::propose_filing(c, &fids, &name, &author, &reason))?;
            proposed += 1;
        }
    } else {
        let schema = b.schema.clone().unwrap_or_else(|| "general".into());
        let allowed: Vec<String> = b.allowed.iter().map(|t| t.to_lowercase()).collect();
        for t in v["tags"].as_array().cloned().unwrap_or_default() {
            let Some(id) = t["id"].as_i64().filter(|x| ids.contains(x)) else { continue };
            let tags: Vec<String> = t["tags"].as_array().map(|a| a.iter().filter_map(|x| x.as_str()).map(|x| x.trim().to_lowercase()).filter(|x| !x.is_empty() && x.len() < 40 && (allowed.is_empty() || allowed.contains(x))).take(3).collect()).unwrap_or_default();
            if tags.is_empty() {
                continue;
            }
            proposed += st.db.write(|c| brainx::propose_tags(c, &[id], &tags, &schema, &author))?;
        }
    }
    Ok(Json(json!({"proposed": proposed, "entries": rows.len(), "provider": crate::ai::provider_label(&provider)})))
}

/// Settings page: the browser-extension connection code and the date-proof counters.
async fn extras(State(st): S) -> R {
    let port = st.db.get_setting("api_port").unwrap_or_default();
    let (stamped, pending, confirmed): (i64, i64, i64) = st.db.read(|c| {
        Ok(c.query_row("SELECT COUNT(DISTINCT record_id), SUM(status='pending'), SUM(status!='pending') FROM entry_stamps", [], |r| Ok((r.get(0)?, r.get::<_, Option<i64>>(1)?.unwrap_or(0), r.get::<_, Option<i64>>(2)?.unwrap_or(0))))?)
    })?;
    let last: Option<i64> = st.db.get_setting("stamps_last_digest").and_then(|s| s.parse().ok());
    Ok(Json(json!({"connection_code": format!("{}:{}", port, st.token), "stamped_entries": stamped, "stamps_pending": pending, "stamps_confirmed": confirmed, "last_digest": last,
        "timestamps_dir": st.data_dir.join("timestamps").to_string_lossy(), "notes_dir": brainx::notes_dir(&st).to_string_lossy()})))
}

#[derive(Deserialize)]
struct TagQ {
    tag: String,
}
async fn tag_entries(State(st): S, axum::extract::Query(q): axum::extract::Query<TagQ>) -> R {
    Ok(Json(json!(st.db.read(|c| brainx::timeline(c, i64::MIN, i64::MAX, None, Some(&q.tag), None, 40))?)))
}
