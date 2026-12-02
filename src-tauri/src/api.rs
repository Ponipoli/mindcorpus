//! Local HTTP API (127.0.0.1 only, token-protected). The desktop UI talks to this,
//! and so can the browser-capture bookmarklet.
use crate::ai::{self, Config};
use crate::chat;
use crate::indexer;
use crate::ingest;
use crate::memory;
use crate::search::{self, Filters};
use crate::state::AppState;
use crate::util::{now_ms, truncate_chars};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::sse::{Event, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use rusqlite::{params, params_from_iter, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use std::convert::Infallible;
use std::sync::Arc;

type S = State<Arc<AppState>>;

pub struct ApiError(anyhow::Error);
impl<E: Into<anyhow::Error>> From<E> for ApiError {
    fn from(e: E) -> Self {
        ApiError(e.into())
    }
}
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (StatusCode::BAD_REQUEST, Json(json!({"error": self.0.to_string()}))).into_response()
    }
}
type R = Result<Json<Value>, ApiError>;

async fn auth(State(st): S, req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    if req.method() == Method::OPTIONS {
        return next.run(req).await;
    }
    let ok_header = req.headers().get("x-mc-token").and_then(|v| v.to_str().ok()) == Some(st.token.as_str())
        || req.headers().get("authorization").and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer ")).map(str::trim) == Some(st.token.as_str());
    let ok_query = req.uri().query().is_some_and(|q| q.split('&').any(|kv| kv == format!("token={}", st.token)));
    if ok_header || ok_query {
        next.run(req).await
    } else {
        (StatusCode::UNAUTHORIZED, Json(json!({"error": "missing or wrong API token"}))).into_response()
    }
}

pub fn router(st: Arc<AppState>) -> Router {
    use tower_http::cors::{AllowOrigin, CorsLayer};
    let cors = CorsLayer::new()
        .allow_origin(AllowOrigin::predicate(|o: &HeaderValue, _| {
            let o = o.to_str().unwrap_or("");
            o.starts_with("tauri://") || o.starts_with("http://tauri.localhost") || o.starts_with("http://localhost:") || o.starts_with("http://127.0.0.1:")
        }))
        .allow_methods([Method::GET, Method::POST, Method::PUT, Method::PATCH, Method::DELETE])
        .allow_headers(tower_http::cors::Any);
    let api = Router::new()
        .route("/status", get(status))
        .route("/stats", get(stats))
        .route("/sources", get(sources).post(add_source))
        .route("/sources/{id}", axum::routing::delete(delete_source))
        .route("/sources/{id}/scan", post(scan_source))
        .route("/sources/{id}/pause", post(pause_source))
        .route("/detect", get(detect))
        .route("/import", post(import_export))
        .route("/records", get(records))
        .route("/records/{id}", get(record).delete(delete_record).patch(patch_record))
        .route("/search", post(search_api))
        .route("/memories", get(memories))
        .route("/memories/{id}", axum::routing::patch(patch_memory))
        .route("/entities", get(entities))
        .route("/projects", get(projects).post(create_project))
        .route("/projects/{id}", get(project).patch(patch_project))
        .route("/projects/{id}/merge", post(merge_project))
        .route("/projects/{id}/summarize", post(summarize_project))
        .route("/graph", get(graph))
        .route("/timeline", get(timeline))
        .route("/chat", post(chat_api))
        .route("/chat/threads", get(threads))
        .route("/chat/threads/{id}", get(thread).delete(delete_thread))
        .route("/capture", post(capture))
        .route("/capture/file", post(capture_file))
        .route("/inbox", get(inbox))
        .route("/activity", get(activity))
        .route("/audit", get(audit))
        .route("/audit/{id}/undo", post(undo))
        .route("/notes", get(notes))
        .route("/mcp", post(mcp_api))
        .route("/local-ais", get(local_ais))
        .route("/local-ais/{id}/{action}", post(local_ai_action))
        .route("/records/{id}/continue/{app}", post(continue_in_app))
        .route("/window/show", post(show_window))
        .route("/notes/{id}", post(set_note_status))
        .route("/proposals", get(proposals))
        .route("/proposals/{id}", post(decide_proposal))
        .route("/agent/run", post(agent_run))
        .route("/settings", get(get_settings).put(put_settings))
        .route("/ai", get(ai_info))
        .route("/ai/connect", post(ai_connect))
        .route("/ai/models", get(ai_models))
        .route("/ai/disconnect", post(ai_disconnect))
        .route("/ai/test", post(ai_test))
        .route("/privacy", get(privacy))
        .route("/backup", post(backup))
        .route("/restore", post(restore))
        .route("/export", post(export))
        .route("/reveal", post(reveal))
        .route("/reprocess", post(reprocess))
        .merge(crate::apix::routes())
        .merge(crate::sync::routes())
        .merge(crate::lock::routes())
        .layer(axum::middleware::from_fn_with_state(st.clone(), auth));
    Router::new().nest("/api", api).route("/health", get(|| async { "ok" })).layer(cors).with_state(st)
}

// ---------------- status ----------------

async fn status(State(st): S) -> R {
    let (pending_chunks, pending_ai, ai_errors): (i64, i64, i64) = st.db.read(|c| {
        Ok((
            c.query_row("SELECT COUNT(*) FROM chunks WHERE embedding IS NULL", [], |r| r.get(0))?,
            c.query_row("SELECT COUNT(*) FROM records WHERE ai_status='pending' AND deleted=0 AND word_count>=30", [], |r| r.get(0))?,
            c.query_row("SELECT COUNT(*) FROM records WHERE ai_status='error' AND deleted=0", [], |r| r.get(0))?,
        ))
    })?;
    let (entries, projects): (i64, i64) = st.db.read(|c| {
        Ok((
            c.query_row("SELECT COUNT(*) FROM records WHERE deleted=0", [], |r| r.get(0))?,
            c.query_row("SELECT COUNT(DISTINCT project_id) FROM records WHERE deleted=0 AND project_id IS NOT NULL", [], |r| r.get(0))?,
        ))
    })?;
    Ok(Json(json!({
        "progress": *st.progress.lock(),
        "embed": *st.embed_status.lock(),
        "ai": *st.ai_status.lock(),
        "agent": *st.agent_status.lock(),
        "vectors": st.index.read().len(),
        "pendingChunks": pending_chunks,
        "pendingAi": pending_ai,
        "aiErrors": ai_errors,
        "paused": *st.paused.lock(),
        "dbHealth": crate::DB_HEALTH.read().clone(),
        "version": env!("CARGO_PKG_VERSION"),
        "entries": entries,
        "projects": projects,
    })))
}

async fn stats(State(st): S) -> R {
    let v = st.db.read(|c| {
        let mut by_kind = serde_json::Map::new();
        let mut s = c.prepare("SELECT kind, COUNT(*) FROM records WHERE deleted=0 GROUP BY kind")?;
        for (k, n) in s.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?.flatten() {
            by_kind.insert(k, json!(n));
        }
        let mut by_source = serde_json::Map::new();
        let mut s = c.prepare("SELECT source_kind, COUNT(*) FROM records WHERE deleted=0 GROUP BY source_kind")?;
        for (k, n) in s.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?.flatten() {
            by_source.insert(k, json!(n));
        }
        let one = |sql: &str| c.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap_or(0);
        let mut by_year = vec![];
        let mut s = c.prepare("SELECT strftime('%Y', COALESCE(created_at,updated_at)/1000, 'unixepoch') y, COUNT(*) FROM records WHERE deleted=0 AND COALESCE(created_at,updated_at) IS NOT NULL GROUP BY y ORDER BY y")?;
        for (y, n) in s.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?.flatten() {
            by_year.push(json!({"year": y, "count": n}));
        }
        Ok(json!({
            "records": one("SELECT COUNT(*) FROM records WHERE deleted=0"),
            "byKind": by_kind, "bySource": by_source, "byYear": by_year,
            "chunks": one("SELECT COUNT(*) FROM chunks"),
            "embedded": one("SELECT COUNT(*) FROM chunks WHERE embedding IS NOT NULL"),
            "processed": one("SELECT COUNT(*) FROM records WHERE ai_status='done'"),
            "projects": one("SELECT COUNT(*) FROM projects"),
            "memories": one("SELECT COUNT(*) FROM memories"),
            "entities": one("SELECT COUNT(*) FROM entities WHERE kind!='keyword'"),
            "links": one("SELECT COUNT(*) FROM links"),
            "words": one("SELECT COALESCE(SUM(word_count),0) FROM records WHERE deleted=0"),
            "dbBytes": std::fs::metadata(&st.db.path).map(|m| m.len()).unwrap_or(0),
        }))
    })?;
    Ok(Json(v))
}

// ---------------- sources ----------------

async fn sources(State(st): S) -> R {
    let mut list = serde_json::to_value(indexer::list_sources(&st)?)?;
    let paused = st.paused.lock().clone();
    let progress = st.progress.lock().clone();
    for s in list.as_array_mut().unwrap() {
        let id = s["id"].as_str().unwrap_or("").to_string();
        s["paused"] = json!(paused.contains(&id));
        s["progress"] = json!(progress.get(&id));
    }
    Ok(Json(list))
}

#[derive(Deserialize)]
struct NewSource {
    kind: String,
    name: Option<String>,
    path: Option<String>,
}

async fn add_source(State(st): S, Json(b): Json<NewSource>) -> R {
    let name = b.name.clone().unwrap_or_else(|| {
        b.path.as_deref().and_then(|p| std::path::Path::new(p).file_name().map(|n| n.to_string_lossy().to_string())).unwrap_or(b.kind.clone())
    });
    let id = indexer::add_source(&st, &b.kind, &name, b.path.as_deref())?;
    spawn_scan(st.clone(), id.clone());
    Ok(Json(json!({"id": id})))
}

fn spawn_scan(st: Arc<AppState>, id: String) {
    std::thread::spawn(move || {
        if let Some(s) = indexer::list_sources(&st).ok().and_then(|l| l.into_iter().find(|s| s.id == id)) {
            let _ = indexer::scan_source(&st, &s);
        }
    });
}

async fn scan_source(State(st): S, Path(id): Path<String>) -> R {
    st.set_paused(&id, false);
    spawn_scan(st.clone(), id);
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct PauseBody {
    paused: bool,
}
async fn pause_source(State(st): S, Path(id): Path<String>, Json(b): Json<PauseBody>) -> R {
    st.set_paused(&id, b.paused);
    st.db.write(|c| {
        c.execute("UPDATE sources SET enabled=?1, status=CASE WHEN ?1=0 THEN 'paused' ELSE 'idle' END WHERE id=?2", params![!b.paused as i64, id])?;
        Ok(())
    })?;
    if !b.paused {
        spawn_scan(st.clone(), id);
    }
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct DeleteSourceQ {
    purge: Option<bool>,
}
async fn delete_source(State(st): S, Path(id): Path<String>, Query(q): Query<DeleteSourceQ>) -> R {
    let ids: Vec<i64> = st.db.read(|c| {
        let mut s = c.prepare("SELECT id FROM records WHERE source_id=?1")?;
        let r = s.query_map([&id], |r| r.get(0))?.flatten().collect();
        Ok(r)
    })?;
    if q.purge.unwrap_or(false) {
        for rid in &ids {
            st.db.write(|c| ingest::delete_record(c, *rid))?;
            st.index.write().remove_record(*rid);
        }
        st.db.write(|c| {
            c.execute("DELETE FROM records WHERE source_id=?1", [&id])?;
            Ok(())
        })?;
    }
    st.db.write(|c| {
        c.execute("DELETE FROM file_state WHERE source_id=?1", [&id])?;
        c.execute("DELETE FROM sources WHERE id=?1", [&id])?;
        Ok(())
    })?;
    st.db.log("info", Some("sources"), &format!("source removed ({} records {})", ids.len(), if q.purge.unwrap_or(false) { "deleted" } else { "kept" }));
    Ok(Json(json!({"ok": true, "records": ids.len()})))
}

async fn detect(State(st): S) -> R {
    Ok(Json(serde_json::to_value(indexer::detect(&st))?))
}

#[derive(Deserialize)]
struct PathBody {
    path: String,
}
async fn import_export(State(st): S, Json(b): Json<PathBody>) -> R {
    let st2 = st.clone();
    let (kinds, rep) = tokio::task::spawn_blocking(move || indexer::import_export(&st2, &b.path)).await??;
    Ok(Json(json!({"format": kinds, "report": rep})))
}

// ---------------- records ----------------

#[derive(Deserialize, Default)]
#[serde(default)]
struct RecordsQ {
    kind: Option<String>,
    source: Option<String>,
    project_id: Option<i64>,
    entity_id: Option<i64>,
    from: Option<i64>,
    to: Option<i64>,
    q: Option<String>,
    sort: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
    unassigned: Option<bool>,
}

fn record_row(r: &rusqlite::Row) -> rusqlite::Result<Value> {
    Ok(json!({
        "id": r.get::<_, i64>(0)?, "title": r.get::<_, String>(1)?, "kind": r.get::<_, String>(2)?, "source_kind": r.get::<_, String>(3)?,
        "path": r.get::<_, Option<String>>(4)?, "url": r.get::<_, Option<String>>(5)?, "created_at": r.get::<_, Option<i64>>(6)?,
        "updated_at": r.get::<_, Option<i64>>(7)?, "project_id": r.get::<_, Option<i64>>(8)?, "project": r.get::<_, Option<String>>(9)?,
        "summary": r.get::<_, Option<String>>(10)?, "word_count": r.get::<_, i64>(11)?, "status": r.get::<_, String>(12)?,
        "ai_status": r.get::<_, String>(13)?, "deleted": r.get::<_, i64>(14)?, "indexed_at": r.get::<_, i64>(15)?,
        "project_origin": r.get::<_, Option<String>>(16)?,
    }))
}
const RECORD_COLS: &str = "r.id, r.title, r.kind, r.source_kind, r.path, r.url, r.created_at, r.updated_at, r.project_id, p.name, r.summary, r.word_count, r.status, r.ai_status, r.deleted, r.indexed_at, r.project_origin";

async fn records(State(st): S, Query(q): Query<RecordsQ>) -> R {
    let f = Filters {
        kinds: q.kind.map(|k| k.split(',').map(String::from).collect()).unwrap_or_default(),
        sources: q.source.map(|k| k.split(',').map(String::from).collect()).unwrap_or_default(),
        project_id: q.project_id,
        from: q.from,
        to: q.to,
        entity_id: q.entity_id,
    };
    let (mut w, mut p) = f.sql();
    if let Some(text) = q.q.filter(|s| !s.trim().is_empty()) {
        w.push_str(" AND r.title LIKE ?");
        p.push(rusqlite::types::Value::Text(format!("%{}%", text.trim())));
    }
    if q.unassigned.unwrap_or(false) {
        w.push_str(" AND r.project_id IS NULL");
    }
    let order = match q.sort.as_deref() {
        Some("oldest") => "COALESCE(r.created_at, r.updated_at) ASC",
        Some("indexed") => "r.indexed_at DESC",
        Some("title") => "r.title COLLATE NOCASE",
        Some("size") => "r.word_count DESC",
        _ => "COALESCE(r.updated_at, r.created_at) DESC",
    };
    let limit = q.limit.unwrap_or(100).clamp(1, 2000);
    let offset = q.offset.unwrap_or(0).max(0);
    let v = st.db.read(|c| {
        let total: i64 = c.query_row(&format!("SELECT COUNT(*) FROM records r WHERE {w}"), params_from_iter(p.iter()), |r| r.get(0))?;
        let mut s = c.prepare(&format!("SELECT {RECORD_COLS} FROM records r LEFT JOIN projects p ON p.id=r.project_id WHERE {w} ORDER BY {order} LIMIT {limit} OFFSET {offset}"))?;
        let items: Vec<Value> = s.query_map(params_from_iter(p.iter()), record_row)?.flatten().collect();
        Ok(json!({"total": total, "items": items}))
    })?;
    Ok(Json(v))
}

async fn record(State(st): S, Path(id): Path<i64>) -> R {
    let v = st.db.read(|c| {
        let mut rec = c.query_row(&format!("SELECT {RECORD_COLS} FROM records r LEFT JOIN projects p ON p.id=r.project_id WHERE r.id=?1"), [id], record_row)?;
        let meta: String = c.query_row("SELECT meta FROM records WHERE id=?1", [id], |r| r.get(0))?;
        rec["meta"] = serde_json::from_str(&meta).unwrap_or(json!({}));
        rec["summary_model"] = json!(c.query_row("SELECT summary_model FROM records WHERE id=?1", [id], |r| r.get::<_, Option<String>>(0))?);
        let mut s = c.prepare("SELECT role, ts, text FROM messages WHERE record_id=?1 ORDER BY idx LIMIT 3000")?;
        let msgs: Vec<Value> = s.query_map([id], |r| Ok(json!({"role": r.get::<_, String>(0)?, "ts": r.get::<_, Option<i64>>(1)?, "text": r.get::<_, String>(2)?})))?.flatten().collect();
        rec["messages"] = json!(msgs);
        if msgs.is_empty() {
            let body: Option<String> = c.query_row("SELECT body FROM record_content WHERE record_id=?1", [id], |r| r.get(0)).optional()?;
            rec["body"] = json!(body.map(|b| truncate_chars(&b, 300_000)));
        }
        let mut s = c.prepare("SELECT id, kind, text, evidence, evidence_role, origin, confidence, status, ts, model FROM memories WHERE record_id=?1 ORDER BY confidence DESC")?;
        rec["memories"] = json!(s.query_map([id], memory_row)?.flatten().collect::<Vec<_>>());
        let mut s = c.prepare("SELECT e.id, e.kind, e.name, re.origin, re.weight FROM record_entities re JOIN entities e ON e.id=re.entity_id WHERE re.record_id=?1 ORDER BY re.origin, re.weight DESC")?;
        rec["entities"] = json!(s.query_map([id], |r| Ok(json!({"id": r.get::<_, i64>(0)?, "kind": r.get::<_, String>(1)?, "name": r.get::<_, String>(2)?, "origin": r.get::<_, String>(3)?})))?.flatten().collect::<Vec<_>>());
        let mut s = c.prepare(
            "SELECT r.id, r.title, r.kind, r.source_kind, COALESCE(r.created_at, r.updated_at), l.kind, l.weight FROM links l JOIN records r ON r.id = CASE WHEN l.src=?1 THEN l.dst ELSE l.src END
             WHERE (l.src=?1 OR l.dst=?1) AND r.deleted=0 ORDER BY l.weight DESC LIMIT 12",
        )?;
        let mut related: Vec<Value> = vec![];
        for row in s.query_map([id], |r| Ok(json!({"id": r.get::<_, i64>(0)?, "title": r.get::<_, String>(1)?, "kind": r.get::<_, String>(2)?, "source_kind": r.get::<_, String>(3)?, "date": r.get::<_, Option<i64>>(4)?, "link": r.get::<_, String>(5)?, "weight": r.get::<_, f64>(6)?})))?.flatten() {
            if !related.iter().any(|x| x["id"] == row["id"]) {
                related.push(row);
            }
        }
        rec["related"] = json!(related);
        Ok(rec)
    })?;
    Ok(Json(v))
}

fn memory_row(r: &rusqlite::Row) -> rusqlite::Result<Value> {
    Ok(json!({"id": r.get::<_, i64>(0)?, "kind": r.get::<_, String>(1)?, "text": r.get::<_, String>(2)?, "evidence": r.get::<_, Option<String>>(3)?,
        "evidence_role": r.get::<_, Option<String>>(4)?, "origin": r.get::<_, String>(5)?, "confidence": r.get::<_, f64>(6)?, "status": r.get::<_, String>(7)?,
        "ts": r.get::<_, Option<i64>>(8)?, "model": r.get::<_, Option<String>>(9)?}))
}

async fn delete_record(State(st): S, Path(id): Path<i64>) -> R {
    st.db.write(|c| {
        ingest::delete_record(c, id)?;
        memory::audit(c, "user", "delete_record", &format!("record:{id}"), json!(null), json!(null), "deleted by user")?;
        Ok(())
    })?;
    st.index.write().remove_record(id);
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct PatchRecord {
    project_id: Option<Option<i64>>,
    project_name: Option<String>,
    title: Option<String>,
}
async fn patch_record(State(st): S, Path(id): Path<i64>, Json(b): Json<PatchRecord>) -> R {
    st.db.write(|c| {
        if let Some(name) = b.project_name.filter(|s| !s.trim().is_empty()) {
            let pid = ingest::get_or_create_project(c, name.trim(), "user")?;
            memory::set_record_project(c, id, Some(pid), "user")?;
        } else if let Some(pid) = b.project_id {
            memory::set_record_project(c, id, pid, "user")?;
        }
        if let Some(t) = b.title {
            let before: String = c.query_row("SELECT title FROM records WHERE id=?1", [id], |r| r.get(0))?;
            c.execute("UPDATE records SET title=?1 WHERE id=?2", params![t, id])?;
            memory::audit(c, "user", "rename_record", &format!("record:{id}"), json!({"title": before}), json!({"title": t}), "manual")?;
        }
        Ok(())
    })?;
    Ok(Json(json!({"ok": true})))
}

// ---------------- search ----------------

#[derive(Deserialize)]
struct SearchBody {
    q: String,
    #[serde(default)]
    filters: Filters,
    #[serde(default)]
    mode: Option<String>, // hybrid | keyword | semantic
    #[serde(default)]
    limit: Option<usize>,
}

async fn search_api(State(st): S, Json(b): Json<SearchBody>) -> R {
    let t0 = std::time::Instant::now();
    let limit = b.limit.unwrap_or(40).min(200);
    let mode = b.mode.unwrap_or_else(|| "hybrid".into());
    let fts = if mode != "semantic" { search::fts_search(&st.db, &b.q, &b.filters, 150)? } else { vec![] };
    let mut vec = vec![];
    let mut semantic_error = None;
    if mode != "keyword" && st.index.read().len() > 0 {
        match crate::embed::query(&b.q).await {
            Ok(v) => {
                let allow = search::allowed_records(&st.db, &b.filters)?;
                vec = st.index.read().search(&v, 150, allow.as_ref());
            }
            Err(e) => semantic_error = Some(e.to_string()),
        }
    }
    let fused = search::fuse(&fts, &vec, 1);
    let hits = search::hydrate(&st.db, &fused.into_iter().take(limit).collect::<Vec<_>>(), &b.q)?;
    // matching projects / entities for the side panel
    let like = format!("%{}%", b.q.trim());
    let (projects, ents) = st.db.read(|c| {
        let mut s = c.prepare("SELECT id, name FROM projects WHERE name LIKE ?1 OR aliases LIKE ?1 LIMIT 8")?;
        let p: Vec<Value> = s.query_map([&like], |r| Ok(json!({"id": r.get::<_, i64>(0)?, "name": r.get::<_, String>(1)?})))?.flatten().collect();
        let mut s = c.prepare("SELECT e.id, e.kind, e.name, COUNT(re.record_id) n FROM entities e JOIN record_entities re ON re.entity_id=e.id WHERE e.name LIKE ?1 AND e.kind!='keyword' GROUP BY e.id ORDER BY n DESC LIMIT 10")?;
        let e: Vec<Value> = s.query_map([&like], |r| Ok(json!({"id": r.get::<_, i64>(0)?, "kind": r.get::<_, String>(1)?, "name": r.get::<_, String>(2)?, "count": r.get::<_, i64>(3)?})))?.flatten().collect();
        Ok((p, e))
    })?;
    Ok(Json(json!({"hits": hits, "projects": projects, "entities": ents, "ms": t0.elapsed().as_millis(), "semanticError": semantic_error, "keywordHits": fts.len(), "semanticHits": vec.len()})))
}

// ---------------- memories & entities ----------------

#[derive(Deserialize, Default)]
#[serde(default)]
struct MemQ {
    kind: Option<String>,
    project_id: Option<i64>,
    origin: Option<String>,
    status: Option<String>,
    q: Option<String>,
    limit: Option<i64>,
}
async fn memories(State(st): S, Query(q): Query<MemQ>) -> R {
    let mut w = vec!["r.deleted=0".to_string()];
    let mut p: Vec<rusqlite::types::Value> = vec![];
    use rusqlite::types::Value as V;
    if let Some(k) = q.kind {
        let ks: Vec<String> = k.split(',').map(String::from).collect();
        w.push(format!("m.kind IN ({})", vec!["?"; ks.len()].join(",")));
        p.extend(ks.into_iter().map(V::Text));
    }
    if let Some(pid) = q.project_id {
        w.push("m.project_id=?".into());
        p.push(V::Integer(pid));
    }
    if let Some(o) = q.origin {
        w.push("m.origin=?".into());
        p.push(V::Text(o));
    }
    if let Some(s) = q.status {
        w.push("m.status=?".into());
        p.push(V::Text(s));
    }
    if let Some(t) = q.q.filter(|s| !s.is_empty()) {
        w.push("m.text LIKE ?".into());
        p.push(V::Text(format!("%{t}%")));
    }
    let limit = q.limit.unwrap_or(300).clamp(1, 3000);
    let v = st.db.read(|c| {
        let mut s = c.prepare(&format!(
            "SELECT m.id, m.kind, m.text, m.evidence, m.evidence_role, m.origin, m.confidence, m.status, m.ts, m.model, r.id, r.title, r.source_kind, pr.name, m.project_id
             FROM memories m JOIN records r ON r.id=m.record_id LEFT JOIN projects pr ON pr.id=m.project_id WHERE {} ORDER BY COALESCE(m.ts, m.created_at) DESC LIMIT {limit}",
            w.join(" AND ")
        ))?;
        let rows: Vec<Value> = s
            .query_map(params_from_iter(p.iter()), |r| {
                let mut m = memory_row(r)?;
                m["record_id"] = json!(r.get::<_, i64>(10)?);
                m["record_title"] = json!(r.get::<_, String>(11)?);
                m["source_kind"] = json!(r.get::<_, String>(12)?);
                m["project"] = json!(r.get::<_, Option<String>>(13)?);
                m["project_id"] = json!(r.get::<_, Option<i64>>(14)?);
                Ok(m)
            })?
            .flatten()
            .collect();
        Ok(json!(rows))
    })?;
    Ok(Json(v))
}

#[derive(Deserialize)]
struct PatchMem {
    status: Option<String>,
}
async fn patch_memory(State(st): S, Path(id): Path<i64>, Json(b): Json<PatchMem>) -> R {
    if let Some(s) = b.status {
        st.db.write(|c| {
            let before: String = c.query_row("SELECT status FROM memories WHERE id=?1", [id], |r| r.get(0))?;
            c.execute("UPDATE memories SET status=?1 WHERE id=?2", params![s, id])?;
            memory::audit(c, "user", "set_memory_status", &format!("memory:{id}"), json!({"status": before}), json!({"status": s}), "manual")?;
            Ok(())
        })?;
    }
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct EntQ {
    kind: Option<String>,
    limit: Option<i64>,
}
async fn entities(State(st): S, Query(q): Query<EntQ>) -> R {
    let kind = q.kind.unwrap_or_else(|| "topic".into());
    let limit = q.limit.unwrap_or(100).clamp(1, 1000);
    let v = st.db.read(|c| {
        let mut s = c.prepare(&format!(
            "SELECT e.id, e.kind, e.name, COUNT(DISTINCT re.record_id) n, MAX(COALESCE(r.updated_at,r.created_at)) FROM entities e JOIN record_entities re ON re.entity_id=e.id JOIN records r ON r.id=re.record_id AND r.deleted=0
             WHERE e.kind=?1 GROUP BY e.id ORDER BY n DESC LIMIT {limit}"
        ))?;
        let rows: Vec<Value> = s.query_map([&kind], |r| Ok(json!({"id": r.get::<_, i64>(0)?, "kind": r.get::<_, String>(1)?, "name": r.get::<_, String>(2)?, "count": r.get::<_, i64>(3)?, "last": r.get::<_, Option<i64>>(4)?})))?.flatten().collect();
        Ok(json!(rows))
    })?;
    Ok(Json(v))
}

// ---------------- projects ----------------

async fn projects(State(st): S) -> R {
    let v = st.db.read(|c| {
        let mut s = c.prepare(
            "SELECT p.id, p.name, p.status, p.origin, p.summary, p.aliases,
               COUNT(r.id), MIN(COALESCE(r.created_at, r.updated_at)), MAX(COALESCE(r.updated_at, r.created_at)),
               SUM(CASE WHEN r.kind='conversation' THEN 1 ELSE 0 END), SUM(CASE WHEN r.kind!='conversation' THEN 1 ELSE 0 END),
               (SELECT COUNT(*) FROM memories m WHERE m.project_id=p.id AND m.kind IN ('idea','task','plan','goal') AND m.status='active'),
               (SELECT COUNT(*) FROM memories m WHERE m.project_id=p.id AND m.kind='decision')
             FROM projects p LEFT JOIN records r ON r.project_id=p.id AND r.deleted=0 GROUP BY p.id HAVING COUNT(r.id) > 0 ORDER BY 9 DESC",
        )?;
        let rows: Vec<Value> = s
            .query_map([], |r| {
                Ok(json!({"id": r.get::<_, i64>(0)?, "name": r.get::<_, String>(1)?, "status": r.get::<_, String>(2)?, "origin": r.get::<_, String>(3)?,
                "summary": r.get::<_, Option<String>>(4)?, "aliases": serde_json::from_str::<Value>(&r.get::<_, String>(5)?).unwrap_or(json!([])),
                "count": r.get::<_, i64>(6)?, "first": r.get::<_, Option<i64>>(7)?, "last": r.get::<_, Option<i64>>(8)?,
                "conversations": r.get::<_, i64>(9)?, "files": r.get::<_, i64>(10)?, "open": r.get::<_, i64>(11)?, "decisions": r.get::<_, i64>(12)?}))
            })?
            .flatten()
            .collect();
        Ok(json!(rows))
    })?;
    Ok(Json(v))
}

async fn project(State(st): S, Path(id): Path<i64>) -> R {
    let v = st.db.read(|c| {
        let mut p = c.query_row("SELECT id, name, status, origin, summary, summary_model, aliases, created_at FROM projects WHERE id=?1", [id], |r| {
            Ok(json!({"id": r.get::<_, i64>(0)?, "name": r.get::<_, String>(1)?, "status": r.get::<_, String>(2)?, "origin": r.get::<_, String>(3)?,
                "summary": r.get::<_, Option<String>>(4)?, "summary_model": r.get::<_, Option<String>>(5)?, "aliases": serde_json::from_str::<Value>(&r.get::<_, String>(6)?).unwrap_or(json!([]))}))
        })?;
        let mut s = c.prepare(&format!("SELECT {RECORD_COLS} FROM records r LEFT JOIN projects p ON p.id=r.project_id WHERE r.project_id=?1 AND r.deleted=0 ORDER BY COALESCE(r.created_at, r.updated_at) ASC LIMIT 2000"))?;
        let recs: Vec<Value> = s.query_map([id], record_row)?.flatten().collect();
        p["first"] = recs.first().map(|r| r["created_at"].clone()).unwrap_or(json!(null));
        p["last"] = json!(recs.iter().filter_map(|r| r["updated_at"].as_i64().or(r["created_at"].as_i64())).max());
        p["records"] = json!(recs);
        let mut s = c.prepare("SELECT m.id, m.kind, m.text, m.evidence, m.evidence_role, m.origin, m.confidence, m.status, m.ts, m.model, m.record_id FROM memories m JOIN records r ON r.id=m.record_id AND r.deleted=0 WHERE m.project_id=?1 ORDER BY COALESCE(m.ts, m.created_at) ASC")?;
        p["memories"] = json!(s.query_map([id], |r| { let mut m = memory_row(r)?; m["record_id"] = json!(r.get::<_, i64>(10)?); Ok(m) })?.flatten().collect::<Vec<_>>());
        let mut s = c.prepare("SELECT e.id, e.kind, e.name, COUNT(*) n FROM record_entities re JOIN entities e ON e.id=re.entity_id JOIN records r ON r.id=re.record_id WHERE r.project_id=?1 AND r.deleted=0 AND e.kind!='keyword' GROUP BY e.id ORDER BY n DESC LIMIT 40")?;
        p["entities"] = json!(s.query_map([id], |r| Ok(json!({"id": r.get::<_, i64>(0)?, "kind": r.get::<_, String>(1)?, "name": r.get::<_, String>(2)?, "count": r.get::<_, i64>(3)?})))?.flatten().collect::<Vec<_>>());
        // related projects: share entities or similarity links
        let mut s = c.prepare(
            "SELECT p2.id, p2.name, COUNT(*) n FROM links l JOIN records a ON a.id=l.src JOIN records b ON b.id=l.dst JOIN projects p2 ON p2.id=b.project_id
             WHERE a.project_id=?1 AND b.project_id!=?1 GROUP BY p2.id ORDER BY n DESC LIMIT 8",
        )?;
        p["related"] = json!(s.query_map([id], |r| Ok(json!({"id": r.get::<_, i64>(0)?, "name": r.get::<_, String>(1)?, "links": r.get::<_, i64>(2)?})))?.flatten().collect::<Vec<_>>());
        Ok(p)
    })?;
    Ok(Json(v))
}

#[derive(Deserialize)]
struct NewProject {
    name: String,
    #[serde(default)]
    record_ids: Vec<i64>,
}
async fn create_project(State(st): S, Json(b): Json<NewProject>) -> R {
    let id = st.db.write(|c| {
        let id = ingest::get_or_create_project(c, b.name.trim(), "user")?;
        c.execute("UPDATE projects SET origin='user' WHERE id=?1", [id])?;
        memory::audit(c, "user", "create_project", &format!("project:{id}"), json!(null), json!({"name": b.name}), "manual")?;
        for rid in &b.record_ids {
            memory::set_record_project(c, *rid, Some(id), "user")?;
        }
        Ok(id)
    })?;
    Ok(Json(json!({"id": id})))
}

#[derive(Deserialize)]
struct PatchProject {
    name: Option<String>,
    status: Option<String>,
}
async fn patch_project(State(st): S, Path(id): Path<i64>, Json(b): Json<PatchProject>) -> R {
    st.db.write(|c| {
        if let Some(n) = b.name.filter(|s| !s.trim().is_empty()) {
            let before: String = c.query_row("SELECT name FROM projects WHERE id=?1", [id], |r| r.get(0))?;
            c.execute("UPDATE projects SET name=?1, origin='user' WHERE id=?2", params![n.trim(), id])?;
            memory::audit(c, "user", "rename_project", &format!("project:{id}"), json!({"name": before}), json!({"name": n}), "manual")?;
        }
        if let Some(s) = b.status {
            let before: String = c.query_row("SELECT status FROM projects WHERE id=?1", [id], |r| r.get(0))?;
            c.execute("UPDATE projects SET status=?1, origin='user' WHERE id=?2", params![s, id])?;
            memory::audit(c, "user", "set_project_status", &format!("project:{id}"), json!({"status": before}), json!({"status": s}), "manual")?;
        }
        Ok(())
    })?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct MergeBody {
    from: i64,
}
async fn merge_project(State(st): S, Path(id): Path<i64>, Json(b): Json<MergeBody>) -> R {
    st.db.write(|c| memory::merge_projects(c, id, b.from))?;
    Ok(Json(json!({"ok": true})))
}

async fn summarize_project(State(st): S, Path(id): Path<i64>) -> R {
    let cfg = st.config();
    memory::summarize_project(&st, &cfg, id).await?;
    Ok(Json(json!({"ok": true})))
}

// ---------------- graph ----------------

#[derive(Deserialize, Default)]
#[serde(default)]
struct GraphQ {
    mode: Option<String>,
    project_id: Option<i64>,
    entity_id: Option<i64>,
    limit: Option<i64>,
    days: Option<i64>,
}

/// Nodes are records, projects and topics. Edges are only real relationships:
/// record→project membership, record→topic tags, and record↔record similarity links.
async fn graph(State(st): S, Query(q): Query<GraphQ>) -> R {
    let mode = q.mode.unwrap_or_else(|| "brain".into());
    let limit = q.limit.unwrap_or(20000).clamp(100, 60000);
    let v = st.db.read(|c| {
        let mut w = "r.deleted=0".to_string();
        let mut p: Vec<rusqlite::types::Value> = vec![];
        if let Some(pid) = q.project_id {
            w.push_str(" AND r.project_id=?");
            p.push(rusqlite::types::Value::Integer(pid));
        }
        if let Some(eid) = q.entity_id {
            w.push_str(" AND r.id IN (SELECT record_id FROM record_entities WHERE entity_id=?)");
            p.push(rusqlite::types::Value::Integer(eid));
        }
        if mode == "recent" {
            w.push_str(" AND COALESCE(r.updated_at, r.created_at, r.indexed_at) >= ?");
            p.push(rusqlite::types::Value::Integer(now_ms() - q.days.unwrap_or(30) * 86_400_000));
        }
        let mut s = c.prepare(&format!(
            "SELECT r.id, r.title, r.kind, r.source_kind, COALESCE(r.created_at, r.updated_at), r.project_id, r.word_count, (SELECT COUNT(*) FROM chunks ch WHERE ch.record_id=r.id) FROM records r WHERE {w}
             ORDER BY COALESCE(r.updated_at, r.created_at) DESC LIMIT {limit}"
        ))?;
        let mut nodes: Vec<Value> = vec![];
        let mut ids = std::collections::HashSet::new();
        let mut projects_used = std::collections::HashSet::new();
        for row in s.query_map(params_from_iter(p.iter()), |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, Option<i64>>(4)?, r.get::<_, Option<i64>>(5)?, r.get::<_, i64>(6)?, r.get::<_, i64>(7)?)))?.flatten() {
            ids.insert(row.0);
            if let Some(pid) = row.5 {
                projects_used.insert(pid);
            }
            nodes.push(json!([row.0, row.1, row.2, row.3, row.4, row.5, row.6, row.7]));
        }
        let mut projects = vec![];
        let mut s = c.prepare("SELECT id, name, status FROM projects")?;
        for (id, name, status) in s.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?.flatten() {
            if projects_used.contains(&id) {
                projects.push(json!([id, name, status]));
            }
        }
        // topics: AI topics if present, else strongest keywords
        let has_topics: i64 = c.query_row("SELECT COUNT(*) FROM entities WHERE kind='topic'", [], |r| r.get(0))?;
        let tkind = if has_topics > 0 { "topic" } else { "keyword" };
        let mut s = c.prepare("SELECT e.id, e.name, COUNT(*) n FROM entities e JOIN record_entities re ON re.entity_id=e.id JOIN records r ON r.id=re.record_id AND r.deleted=0 WHERE e.kind=?1 GROUP BY e.id HAVING n>=2 ORDER BY n DESC LIMIT 80")?;
        let topics: Vec<(i64, String, i64)> = s.query_map([tkind], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.flatten().collect();
        let topic_ids: std::collections::HashSet<i64> = topics.iter().map(|t| t.0).collect();
        let mut topic_edges = vec![];
        let mut s = c.prepare(&format!("SELECT re.record_id, re.entity_id FROM record_entities re JOIN entities e ON e.id=re.entity_id WHERE e.kind='{tkind}'"))?;
        for (rid, eid) in s.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?.flatten() {
            if ids.contains(&rid) && topic_ids.contains(&eid) {
                topic_edges.push(json!([rid, eid]));
            }
        }
        let mut links = vec![];
        let mut s = c.prepare("SELECT src, dst, weight FROM links")?;
        for (a, b, wt) in s.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, f64>(2)?)))?.flatten() {
            if ids.contains(&a) && ids.contains(&b) {
                links.push(json!([a, b, (wt * 100.0).round() / 100.0]));
            }
        }
        Ok(json!({
            "mode": mode,
            "fields": ["id", "title", "kind", "source", "date", "project", "words"],
            "records": nodes, "projects": projects,
            "topics": topics.iter().map(|t| json!([t.0, t.1, t.2])).collect::<Vec<_>>(),
            "topicEdges": topic_edges, "links": links,
        }))
    })?;
    Ok(Json(v))
}

// ---------------- timeline ----------------

#[derive(Deserialize, Default)]
#[serde(default)]
struct TimelineQ {
    bucket: Option<String>,
    from: Option<i64>,
    to: Option<i64>,
    q: Option<String>,
    project_id: Option<i64>,
}
async fn timeline(State(st): S, Query(q): Query<TimelineQ>) -> R {
    let fmt = match q.bucket.as_deref() {
        Some("day") => "%Y-%m-%d",
        Some("week") => "%Y-W%W",
        Some("year") => "%Y",
        _ => "%Y-%m",
    };
    let mut w = "r.deleted=0 AND COALESCE(r.created_at, r.updated_at) IS NOT NULL".to_string();
    let mut p: Vec<rusqlite::types::Value> = vec![];
    use rusqlite::types::Value as V;
    if let Some(f) = q.from {
        w.push_str(" AND COALESCE(r.created_at, r.updated_at) >= ?");
        p.push(V::Integer(f));
    }
    if let Some(t) = q.to {
        w.push_str(" AND COALESCE(r.created_at, r.updated_at) < ?");
        p.push(V::Integer(t));
    }
    if let Some(pid) = q.project_id {
        w.push_str(" AND r.project_id=?");
        p.push(V::Integer(pid));
    }
    if let Some(text) = q.q.filter(|s| !s.trim().is_empty()) {
        if let Some(fq) = search::fts_query(&text) {
            w.push_str(" AND r.id IN (SELECT c.record_id FROM chunks_fts JOIN chunks c ON c.id=chunks_fts.rowid WHERE chunks_fts MATCH ?)");
            p.push(V::Text(fq));
        }
    }
    let v = st.db.read(|c| {
        let mut s = c.prepare(&format!(
            "SELECT strftime('{fmt}', COALESCE(r.created_at, r.updated_at)/1000, 'unixepoch') b, r.id, r.title, r.kind, r.source_kind, COALESCE(r.created_at, r.updated_at), p.name, r.summary, r.project_id
             FROM records r LEFT JOIN projects p ON p.id=r.project_id WHERE {w} ORDER BY COALESCE(r.created_at, r.updated_at) DESC LIMIT 20000"
        ))?;
        let mut buckets: Vec<(String, Vec<Value>)> = vec![];
        for (b, id, title, kind, src, ts, proj, summary, pid) in s
            .query_map(params_from_iter(p.iter()), |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, i64>(5)?, r.get::<_, Option<String>>(6)?, r.get::<_, Option<String>>(7)?, r.get::<_, Option<i64>>(8)?)))?
            .flatten()
        {
            let item = json!({"id": id, "title": title, "kind": kind, "source_kind": src, "date": ts, "project": proj, "project_id": pid, "summary": summary.map(|s| truncate_chars(&s, 240))});
            match buckets.last_mut() {
                Some((k, v)) if *k == b => v.push(item),
                _ => buckets.push((b, vec![item])),
            }
        }
        // decisions & ideas in the same window
        let mut s = c.prepare(&format!(
            "SELECT strftime('{fmt}', m.ts/1000, 'unixepoch'), m.id, m.kind, m.text, m.origin, m.record_id, m.status FROM memories m JOIN records r ON r.id=m.record_id WHERE {w} AND m.ts IS NOT NULL AND m.kind IN ('decision','idea','goal','plan') ORDER BY m.ts DESC LIMIT 5000"
        ))?;
        let mut mems: std::collections::HashMap<String, Vec<Value>> = Default::default();
        for (b, id, k, t, o, rid, stt) in s.query_map(params_from_iter(p.iter()), |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, i64>(5)?, r.get::<_, String>(6)?)))?.flatten() {
            mems.entry(b).or_default().push(json!({"id": id, "kind": k, "text": t, "origin": o, "record_id": rid, "status": stt}));
        }
        let out: Vec<Value> = buckets
            .into_iter()
            .map(|(k, items)| {
                let mut projects: std::collections::BTreeMap<String, i64> = Default::default();
                for i in &items {
                    if let Some(p) = i["project"].as_str() {
                        *projects.entry(p.to_string()).or_default() += 1;
                    }
                }
                let mut pv: Vec<_> = projects.into_iter().collect();
                pv.sort_by(|a, b| b.1.cmp(&a.1));
                json!({"key": k, "count": items.len(), "projects": pv.into_iter().take(6).collect::<Vec<_>>(), "memories": mems.remove(&k).unwrap_or_default(), "items": items.into_iter().take(200).collect::<Vec<_>>()})
            })
            .collect();
        Ok(json!(out))
    })?;
    Ok(Json(v))
}

// ---------------- chat ----------------

#[derive(Deserialize)]
struct ChatBody {
    thread_id: Option<i64>,
    message: String,
    #[serde(default)]
    filters: Filters,
}

async fn chat_api(State(st): S, Json(b): Json<ChatBody>) -> Sse<impl futures_util::Stream<Item = Result<Event, Infallible>>> {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Event>();
    tokio::spawn(async move {
        let cfg: Config = st.config();
        match chat::prepare(&st, b.thread_id, &b.message, b.filters).await {
            Err(e) => {
                let _ = tx.send(Event::default().event("error").data(e.to_string()));
            }
            Ok(prep) => {
                let _ = tx.send(Event::default().event("meta").data(json!({"thread_id": prep.thread_id, "citations": prep.citations, "query": prep.search_query, "provider": cfg.chat_provider, "model": cfg.chat_model, "external": ai::is_external(&cfg.chat_provider, &cfg)}).to_string()));
                if !cfg.ai_ready() {
                    // No key yet: still answer with what search found, clearly labelled.
                    let mut text = String::from("No AI is connected, so this is what search found for your question. Add an API key in **Settings → AI** to get written answers.

");
                    let mut seen = std::collections::HashSet::new();
                    for c in prep.citations.iter().filter(|c| seen.insert(c.record_id)) {
                        let when = c.date.and_then(|d| chrono::DateTime::from_timestamp_millis(d)).map(|d| d.format("%b %-d, %Y").to_string()).unwrap_or_default();
                        let proj = c.project.as_deref().map(|p| format!(" · {p}")).unwrap_or_default();
                        text.push_str(&format!("- **{}** — {when}{proj} [{}]
", c.title.replace('*', ""), c.n));
                    }
                    if prep.citations.is_empty() {
                        text.push_str("Nothing in your archive matched.");
                    }
                    let _ = tx.send(Event::default().event("token").data(json!({"t": text}).to_string()));
                    let _ = chat::save_answer(&st, prep.thread_id, &text, &prep.citations);
                    let _ = tx.send(Event::default().event("done").data("{}"));
                    return;
                }
                if crate::agent::supports_tools(&cfg.chat_provider) {
                    let txc = tx.clone();
                    let mut steps = vec![];
                    let res = crate::agent::answer(&st, &cfg, &prep, &b.message, &mut steps, |ev, data| {
                        let _ = txc.send(Event::default().event(ev).data(data.to_string()));
                    })
                    .await;
                    match res {
                        Ok((text, cites)) => {
                            // Stream the final text in small pieces so the UI renders it the same way.
                            let chars: Vec<char> = text.chars().collect();
                            for part in chars.chunks(48) {
                                let _ = tx.send(Event::default().event("token").data(json!({"t": part.iter().collect::<String>()}).to_string()));
                            }
                            let _ = chat::save_answer(&st, prep.thread_id, &text, &cites);
                            let _ = chat::save_steps(&st, prep.thread_id, &json!(steps));
                            let _ = tx.send(Event::default().event("done").data("{}"));
                        }
                        Err(e) => {
                            let msg = format!("The model could not answer: {e}");
                            let _ = chat::save_answer(&st, prep.thread_id, &msg, &prep.citations);
                            let _ = chat::save_steps(&st, prep.thread_id, &json!(steps));
                            let _ = tx.send(Event::default().event("error").data(msg));
                        }
                    }
                    return;
                }
                let chars: usize = prep.messages.iter().map(|m| m.content.len()).sum();
                ai::log_request(&st.db, &cfg, &cfg.chat_provider, &cfg.chat_model, "ask your brain", chars, &prep.record_ids);
                let txc = tx.clone();
                let res = ai::chat_stream(&cfg, &cfg.chat_provider, &cfg.chat_model, chat::system_prompt(), &prep.messages, false, |t| {
                    let _ = txc.send(Event::default().event("token").data(json!({"t": t}).to_string()));
                })
                .await;
                match res {
                    Ok(full) => {
                        let _ = chat::save_answer(&st, prep.thread_id, &full, &prep.citations);
                        let _ = tx.send(Event::default().event("done").data("{}"));
                    }
                    Err(e) => {
                        let msg = format!("The model could not answer: {e}");
                        let _ = chat::save_answer(&st, prep.thread_id, &msg, &prep.citations);
                        let _ = tx.send(Event::default().event("error").data(msg));
                    }
                }
            }
        }
    });
    let stream = tokio_stream_from(rx);
    Sse::new(stream).keep_alive(axum::response::sse::KeepAlive::default())
}

fn tokio_stream_from(mut rx: tokio::sync::mpsc::UnboundedReceiver<Event>) -> impl futures_util::Stream<Item = Result<Event, Infallible>> {
    futures_util::stream::poll_fn(move |cx| rx.poll_recv(cx).map(|o| o.map(Ok)))
}

async fn threads(State(st): S) -> R {
    let v = st.db.read(|c| {
        let mut s = c.prepare("SELECT id, title, updated_at FROM chat_threads ORDER BY updated_at DESC LIMIT 200")?;
        let rows: Vec<Value> = s.query_map([], |r| Ok(json!({"id": r.get::<_, i64>(0)?, "title": r.get::<_, String>(1)?, "updated_at": r.get::<_, i64>(2)?})))?.flatten().collect();
        Ok(json!(rows))
    })?;
    Ok(Json(v))
}
async fn thread(State(st): S, Path(id): Path<i64>) -> R {
    let v = st.db.read(|c| {
        let mut s = c.prepare("SELECT role, text, citations, ts, steps FROM chat_messages WHERE thread_id=?1 ORDER BY id")?;
        let mut rows: Vec<Value> = s
            .query_map([id], |r| {
                Ok(json!({"role": r.get::<_, String>(0)?, "text": r.get::<_, String>(1)?, "citations": serde_json::from_str::<Value>(&r.get::<_, String>(2)?).unwrap_or(json!([])), "ts": r.get::<_, i64>(3)?,
                "steps": serde_json::from_str::<Value>(&r.get::<_, String>(4)?).unwrap_or(json!([]))}))
            })?
            .flatten()
            .collect();
        // A step counts as undone once all of its changes were undone.
        for row in rows.iter_mut() {
            for step in row["steps"].as_array_mut().into_iter().flatten() {
                let ids: Vec<i64> = step["audit"].as_array().into_iter().flatten().filter_map(Value::as_i64).collect();
                if !ids.is_empty() && ids.iter().all(|a| c.query_row("SELECT undone FROM audit WHERE id=?1", [a], |r| r.get::<_, i64>(0)).map(|u| u == 1).unwrap_or(false)) {
                    step["undone"] = json!(true);
                }
            }
        }
        Ok(json!(rows))
    })?;
    Ok(Json(v))
}
async fn delete_thread(State(st): S, Path(id): Path<i64>) -> R {
    st.db.write(|c| {
        c.execute("DELETE FROM chat_threads WHERE id=?1", [id])?;
        Ok(())
    })?;
    Ok(Json(json!({"ok": true})))
}

// ---------------- capture & inbox ----------------

#[derive(Deserialize)]
struct CaptureBody {
    #[serde(default)]
    title: String,
    #[serde(default)]
    text: String,
    url: Option<String>,
}
async fn capture(State(st): S, Json(b): Json<CaptureBody>) -> R {
    let mut text = b.text.clone();
    let mut title = b.title.clone();
    if let Some(u) = &b.url {
        // Fetch the page text for URL captures (the only network request made for capture).
        if text.trim().is_empty() && (u.starts_with("http://") || u.starts_with("https://")) {
            if let Ok(resp) = ai::client().get(u).header("user-agent", "Mozilla/5.0 Mindcorpus").timeout(std::time::Duration::from_secs(20)).send().await {
                if let Ok(html) = resp.text().await {
                    if title.is_empty() {
                        title = regex::Regex::new(r"(?is)<title[^>]*>(.*?)</title>").unwrap().captures(&html).map(|c| c[1].trim().to_string()).unwrap_or_default();
                    }
                    text = crate::importers::files::html_to_text(&html);
                    text.truncate(text.char_indices().nth(200_000).map(|x| x.0).unwrap_or(text.len()));
                }
            }
        }
        text = format!("{u}\n\n{text}");
    }
    if text.trim().is_empty() {
        return Err(anyhow::anyhow!("nothing to capture").into());
    }
    let p = indexer::parsed_capture(&title, &text, b.url.as_deref());
    let id = indexer::capture(&st, &p)?;
    Ok(Json(json!({"id": id})))
}

async fn capture_file(State(st): S, Json(b): Json<PathBody>) -> R {
    let path = std::path::PathBuf::from(&b.path);
    if crate::importers::files::is_sensitive(&path) {
        return Err(anyhow::anyhow!("refusing to import a credential/secret file").into());
    }
    // Export files dropped onto the app are imported as AI conversations.
    let lower = b.path.to_lowercase();
    if lower.ends_with(".json") || lower.ends_with(".zip") {
        if let Ok((kinds, _)) = crate::importers::ai_exports::parse_any(&path) {
            let st2 = st.clone();
            let p = b.path.clone();
            let (_, rep) = tokio::task::spawn_blocking(move || indexer::import_export(&st2, &p)).await??;
            return Ok(Json(json!({"imported": kinds, "report": rep})));
        }
    }
    let kind = crate::importers::files::file_kind(&path, true).ok_or_else(|| anyhow::anyhow!("unsupported file type"))?;
    let mut p = crate::importers::files::parse_file(&path, kind, 4 * 1024 * 1024)?;
    p.kind = if kind == "image" || kind == "voice_memo" { kind.into() } else { "capture".into() };
    let id = indexer::capture(&st, &p)?;
    Ok(Json(json!({"id": id})))
}

async fn inbox(State(st): S) -> R {
    let v = st.db.read(|c| {
        let mut s = c.prepare(&format!("SELECT {RECORD_COLS} FROM records r LEFT JOIN projects p ON p.id=r.project_id WHERE r.deleted=0 AND r.source_kind='capture' ORDER BY r.indexed_at DESC LIMIT 200"))?;
        let captures: Vec<Value> = s.query_map([], record_row)?.flatten().collect();
        let mut s = c.prepare(&format!("SELECT {RECORD_COLS} FROM records r LEFT JOIN projects p ON p.id=r.project_id WHERE r.deleted=0 ORDER BY r.indexed_at DESC LIMIT 60"))?;
        let recent: Vec<Value> = s.query_map([], record_row)?.flatten().collect();
        Ok(json!({"captures": captures, "recent": recent}))
    })?;
    Ok(Json(v))
}

async fn activity(State(st): S) -> R {
    let v = st.db.read(|c| {
        let mut s = c.prepare("SELECT ts, level, source, message FROM activity ORDER BY id DESC LIMIT 300")?;
        let rows: Vec<Value> = s.query_map([], |r| Ok(json!({"ts": r.get::<_, i64>(0)?, "level": r.get::<_, String>(1)?, "source": r.get::<_, Option<String>>(2)?, "message": r.get::<_, String>(3)?})))?.flatten().collect();
        Ok(json!(rows))
    })?;
    Ok(Json(v))
}

// ---------------- audit / proposals / agent ----------------

async fn audit(State(st): S) -> R {
    let v = st.db.read(|c| {
        let mut s = c.prepare("SELECT id, ts, actor, action, target, before, after, reason, undone FROM audit ORDER BY id DESC LIMIT 500")?;
        let rows: Vec<Value> = s
            .query_map([], |r| {
                Ok(json!({"id": r.get::<_, i64>(0)?, "ts": r.get::<_, i64>(1)?, "actor": r.get::<_, String>(2)?, "action": r.get::<_, String>(3)?, "target": r.get::<_, String>(4)?,
                "before": serde_json::from_str::<Value>(&r.get::<_, Option<String>>(5)?.unwrap_or("null".into())).unwrap_or(json!(null)),
                "after": serde_json::from_str::<Value>(&r.get::<_, Option<String>>(6)?.unwrap_or("null".into())).unwrap_or(json!(null)),
                "reason": r.get::<_, Option<String>>(7)?, "undone": r.get::<_, i64>(8)? == 1}))
            })?
            .flatten()
            .collect();
        Ok(json!(rows))
    })?;
    Ok(Json(v))
}
async fn undo(State(st): S, Path(id): Path<i64>) -> R {
    st.db.write(|c| memory::undo(c, id))?;
    Ok(Json(json!({"ok": true})))
}
async fn mcp_api(State(st): S, headers: axum::http::HeaderMap, Json(msg): Json<Value>) -> Response {
    let client = headers.get("x-mc-client").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    match crate::mcp::handle(&st, &client, msg).await {
        Some(v) => Json(v).into_response(),
        None => axum::http::StatusCode::ACCEPTED.into_response(),
    }
}
async fn local_ais(State(st): S) -> R {
    Ok(Json(json!({"apps": crate::connect::status(), "sharing": st.config().share_with_local_ais, "rule": crate::connect::RULE})))
}
async fn local_ai_action(State(st): S, Path((id, action)): Path<(String, String)>) -> R {
    let backups = st.data_dir.join("backups").join("connect");
    match action.as_str() {
        "connect" => {
            let exe = std::env::current_exe()?;
            crate::connect::connect(&id, &exe, &backups)?;
            let mut cfg = st.config();
            cfg.share_with_local_ais = true;
            cfg.save(&st.db)?;
            *st.cfg.write() = cfg.normalized();
        }
        "disconnect" => {
            crate::connect::disconnect(&id, &backups)?;
            if !crate::connect::status().iter().any(|a| a.connected) {
                let mut cfg = st.config();
                cfg.share_with_local_ais = false;
                cfg.save(&st.db)?;
            *st.cfg.write() = cfg.normalized();
            }
        }
        _ => return Err(anyhow::anyhow!("unknown action").into()),
    }
    st.db.write(|c| {
        memory::audit(c, "user", &format!("{action}_local_ai"), &format!("app:{id}"), json!(null), json!(null), "Settings → AI → Other AI apps")?;
        Ok(())
    })?;
    Ok(Json(json!({"apps": crate::connect::status(), "sharing": st.config().share_with_local_ais})))
}
/// Open a new chat in another AI app, seeded with this item (user clicked "Continue in …").
async fn continue_in_app(State(st): S, Path((id, app)): Path<(i64, String)>) -> R {
    let ctx = st.db.read(|c| {
        let (title, source, created, updated, project, summary, meta): (String, String, Option<i64>, Option<i64>, Option<String>, Option<String>, Option<String>) = c.query_row(
            "SELECT r.title, r.source_kind, r.created_at, r.updated_at, p.name, r.summary, r.meta FROM records r LEFT JOIN projects p ON p.id=r.project_id WHERE r.id=?1 AND r.deleted=0",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)),
        )?;
        let meta: Value = meta.and_then(|m| serde_json::from_str(&m).ok()).unwrap_or(json!({}));
        let folder = meta.get("cwd").or_else(|| meta.get("workspace")).and_then(|v| v.as_str()).map(|s| s.to_string());
        let mut s = c.prepare("SELECT role, text FROM messages WHERE record_id=?1 ORDER BY idx")?;
        let messages: Vec<(String, String)> = s.query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?.flatten().collect();
        let date = created.or(updated).and_then(chrono::DateTime::from_timestamp_millis).map(|d| d.with_timezone(&chrono::Local).format("%Y-%m-%d").to_string());
        let source = match source.as_str() {
            "claude_code" => "Claude Code".to_string(),
            "codex" => "Codex".to_string(),
            "antigravity" => "Antigravity".to_string(),
            "chatgpt" => "ChatGPT".to_string(),
            "claude" => "Claude".to_string(),
            "gemini" => "Gemini".to_string(),
            o => o.replace('_', " "),
        };
        Ok(crate::connect::ContinueCtx { id, title, source, date, project, summary, folder, messages })
    })?;
    let l = tokio::task::spawn_blocking(move || crate::connect::continue_in(&app.clone(), &ctx).map(|l| (l, app))).await??;
    let (l, app) = l;
    st.db.write(|c| {
        memory::audit(c, "user", "continue_in_app", &format!("record:{id}"), json!(null), json!({"app": app}), "Item panel → Continue in")?;
        Ok(())
    })?;
    Ok(Json(json!({"prompt": l.prompt, "paste": l.paste, "how": l.how})))
}
async fn show_window() -> R {
    Ok(Json(json!({"shown": crate::show_main_window()})))
}

/// The assistant's own notes about the user (written with the `remember` tool).
async fn notes(State(st): S) -> R {
    let v = st.db.read(|c| {
        let mut s = c.prepare("SELECT id, kind, text, origin, evidence, status, created_at, updated_at, thread_id FROM notes ORDER BY status='active' DESC, updated_at DESC LIMIT 500")?;
        let rows: Vec<Value> = s
            .query_map([], |r| {
                Ok(json!({"id": r.get::<_, i64>(0)?, "kind": r.get::<_, String>(1)?, "text": r.get::<_, String>(2)?, "origin": r.get::<_, String>(3)?,
                "evidence": r.get::<_, Option<String>>(4)?, "status": r.get::<_, String>(5)?, "created_at": r.get::<_, i64>(6)?, "updated_at": r.get::<_, i64>(7)?, "thread_id": r.get::<_, Option<i64>>(8)?}))
            })?
            .flatten()
            .collect();
        Ok(json!(rows))
    })?;
    Ok(Json(v))
}
#[derive(Deserialize)]
struct NoteStatus {
    status: String,
}
async fn set_note_status(State(st): S, Path(id): Path<i64>, Json(b): Json<NoteStatus>) -> R {
    if !["active", "outdated", "done", "abandoned"].contains(&b.status.as_str()) {
        return Err(anyhow::anyhow!("bad status").into());
    }
    st.db.write(|c| {
        let (t, s): (String, String) = c.query_row("SELECT text, status FROM notes WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        c.execute("UPDATE notes SET status=?1, updated_at=?2 WHERE id=?3", params![b.status, crate::util::now_ms(), id])?;
        memory::audit(c, "user", "update_note", &format!("note:{id}"), json!({"text": t, "status": s}), json!({"text": t, "status": b.status}), "manual")?;
        Ok(())
    })?;
    Ok(Json(json!({"ok": true})))
}
async fn proposals(State(st): S) -> R {
    let v = st.db.read(|c| {
        let mut s = c.prepare("SELECT id, ts, kind, payload, reason, status FROM proposals WHERE status='open' ORDER BY id DESC LIMIT 200")?;
        let mut rows = vec![];
        for (id, ts, kind, payload, reason, status) in s.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, Option<String>>(4)?, r.get::<_, String>(5)?)))?.flatten() {
            let mut p: Value = serde_json::from_str(&payload).unwrap_or(json!({}));
            for key in ["keep", "remove"] {
                if let Some(rid) = p[key].as_i64() {
                    p[format!("{key}_title")] = json!(c.query_row("SELECT title || ' · ' || source_kind FROM records WHERE id=?1", [rid], |r| r.get::<_, String>(0)).ok());
                }
            }
            rows.push(json!({"id": id, "ts": ts, "kind": kind, "payload": p, "reason": reason, "status": status}));
        }
        Ok(json!(rows))
    })?;
    Ok(Json(v))
}
#[derive(Deserialize)]
struct Decide {
    accept: bool,
}
async fn decide_proposal(State(st): S, Path(id): Path<i64>, Json(b): Json<Decide>) -> R {
    let (kind, payload): (String, String) = st.db.read(|c| Ok(c.query_row("SELECT kind, payload FROM proposals WHERE id=?1 AND status='open'", [id], |r| Ok((r.get(0)?, r.get(1)?)))?))?;
    let p: Value = serde_json::from_str(&payload)?;
    if b.accept {
        match kind.as_str() {
            "delete_duplicate" => {
                let rid = p["remove"].as_i64().unwrap_or(0);
                st.db.write(|c| {
                    ingest::delete_record(c, rid)?;
                    memory::audit(c, "user", "delete_record", &format!("record:{rid}"), json!(null), json!(null), "approved duplicate removal")?;
                    Ok(())
                })?;
                st.index.write().remove_record(rid);
            }
            "create_project" => {
                st.db.write(|c| {
                    let pid = ingest::get_or_create_project(c, p["name"].as_str().unwrap_or("Project"), "auto")?;
                    for rid in p["records"].as_array().into_iter().flatten().filter_map(Value::as_i64) {
                        memory::set_record_project(c, rid, Some(pid), "agent")?;
                    }
                    Ok(())
                })?;
            }
            _ => {}
        }
    }
    st.db.write(|c| {
        c.execute("UPDATE proposals SET status=?1 WHERE id=?2", params![if b.accept { "accepted" } else { "rejected" }, id])?;
        Ok(())
    })?;
    Ok(Json(json!({"ok": true})))
}
async fn agent_run(State(st): S) -> R {
    Ok(Json(memory::run_agent(&st).await?))
}
async fn reprocess(State(st): S) -> R {
    let n = st.db.write(|c| Ok(c.execute("UPDATE records SET ai_status='pending' WHERE ai_status='error'", [])?))?;
    st.wake_workers();
    Ok(Json(json!({"requeued": n})))
}

// ---------------- settings, keys, privacy ----------------

async fn get_settings(State(st): S) -> R {
    let mut v = serde_json::to_value(st.config())?;
    v["dataDir"] = json!(st.data_dir.to_string_lossy());
    v["apiPort"] = json!(st.db.get_setting("api_port"));
    Ok(Json(v))
}
async fn put_settings(State(st): S, Json(b): Json<Config>) -> R {
    b.save(&st.db)?;
    *st.cfg.write() = b.normalized();
    st.wake_workers();
    Ok(Json(json!({"ok": true})))
}
async fn ai_info(State(st): S) -> R {
    let cfg = st.config();
    let providers: Vec<Value> = ai::PROVIDERS.iter().map(|p| json!({"id": p, "label": ai::provider_label(p), "hasKey": ai::get_key(p).is_some()})).collect();
    Ok(Json(json!({
        "provider": cfg.chat_provider, "label": ai::provider_label(&cfg.chat_provider),
        "chatModel": cfg.chat_model, "processModel": cfg.process_model,
        "ready": cfg.ai_ready(), "hasKey": ai::get_key(&cfg.chat_provider).is_some(),
        "compatUrl": cfg.compat_url, "providers": providers,
    })))
}

#[derive(Deserialize)]
struct ConnectBody {
    key: String,
    provider: Option<String>,
    compat_url: Option<String>,
}
/// Paste a key: work out whose it is by asking the provider for its model list, then store it
/// in the OS credential store and make it the active AI.
async fn ai_connect(State(st): S, Json(b): Json<ConnectBody>) -> R {
    let key = b.key.trim().to_string();
    let mut cfg = st.config();
    if let Some(u) = b.compat_url.as_ref().filter(|u| !u.trim().is_empty()) {
        cfg.compat_url = u.trim().to_string();
    }
    let candidates: Vec<String> = match b.provider.as_deref().filter(|p| !p.is_empty() && *p != "auto") {
        Some(p) if ai::PROVIDERS.contains(&p) => vec![p.to_string()],
        Some(_) => return Err(anyhow::anyhow!("unknown provider").into()),
        None => ai::guess_providers(&key).into_iter().map(String::from).collect(),
    };
    if key.is_empty() && candidates.first().map(String::as_str) != Some("openai_compat") {
        return Err(anyhow::anyhow!("Paste an API key first").into());
    }
    let mut errors = vec![];
    for p in &candidates {
        match ai::list_models(p, &key, &cfg).await {
            Ok(models) if !models.is_empty() => {
                ai::set_key(p, &key)?;
                let (chat, process) = ai::pick_models(p, &models);
                cfg.chat_provider = p.clone();
                cfg.chat_model = chat;
                cfg.process_provider = p.clone();
                cfg.process_model = process;
                cfg.save(&st.db)?;
                *st.cfg.write() = cfg.clone().normalized();
                st.db.log("info", Some("settings"), &format!("Connected {} (key saved to the OS credential store)", ai::provider_label(p)));
                st.wake_workers();
                return Ok(Json(json!({"ok": true, "provider": p, "label": ai::provider_label(p), "models": models, "chatModel": cfg.chat_model, "processModel": cfg.process_model})));
            }
            Ok(_) => errors.push(format!("{}: no usable models", ai::provider_label(p))),
            Err(e) => errors.push(e.to_string()),
        }
    }
    Err(anyhow::anyhow!("That key was not accepted. {}", errors.join(" · ")).into())
}

async fn ai_models(State(st): S) -> R {
    let cfg = st.config();
    if cfg.chat_provider.is_empty() {
        return Ok(Json(json!({"models": []})));
    }
    let key = ai::get_key(&cfg.chat_provider).unwrap_or_default();
    match ai::list_models(&cfg.chat_provider, &key, &cfg).await {
        Ok(m) => Ok(Json(json!({"models": m}))),
        Err(e) => Ok(Json(json!({"models": [], "error": e.to_string()}))),
    }
}

async fn ai_disconnect(State(st): S) -> R {
    let mut cfg = st.config();
    if !cfg.chat_provider.is_empty() {
        ai::set_key(&cfg.chat_provider, "")?;
        st.db.log("info", Some("settings"), &format!("Removed the {} key", ai::provider_label(&cfg.chat_provider)));
    }
    cfg.chat_provider.clear();
    cfg.chat_model.clear();
    cfg.allow_cloud_processing = false;
    cfg.save(&st.db)?;
    *st.cfg.write() = cfg.normalized();
    Ok(Json(json!({"ok": true})))
}

/// A tiny round trip so the user can see the key and model really answer.
async fn ai_test(State(st): S) -> R {
    let cfg = st.config();
    let t0 = std::time::Instant::now();
    ai::log_request(&st.db, &cfg, &cfg.chat_provider, &cfg.chat_model, "connection test", 30, &[]);
    match ai::complete(&cfg, &cfg.chat_provider, &cfg.chat_model, "Reply with exactly: OK", "Say OK.", false).await {
        Ok(t) => Ok(Json(json!({"ok": true, "reply": crate::util::truncate_chars(t.trim(), 80), "ms": t0.elapsed().as_millis() as u64}))),
        Err(e) => Ok(Json(json!({"ok": false, "error": e.to_string()}))),
    }
}

async fn privacy(State(st): S) -> R {
    let cfg = st.config();
    let v = st.db.read(|c| {
        let mut s = c.prepare("SELECT ts, provider, model, purpose, chars_sent, record_ids, external FROM provider_log ORDER BY id DESC LIMIT 300")?;
        let log: Vec<Value> = s
            .query_map([], |r| Ok(json!({"ts": r.get::<_, i64>(0)?, "provider": r.get::<_, String>(1)?, "model": r.get::<_, String>(2)?, "purpose": r.get::<_, String>(3)?, "chars": r.get::<_, i64>(4)?, "records": serde_json::from_str::<Value>(&r.get::<_, String>(5)?).unwrap_or(json!([])), "external": r.get::<_, i64>(6)? == 1})))?
            .flatten()
            .collect();
        let ext: i64 = c.query_row("SELECT COUNT(*) FROM provider_log WHERE external=1", [], |r| r.get(0))?;
        let ext_chars: i64 = c.query_row("SELECT COALESCE(SUM(chars_sent),0) FROM provider_log WHERE external=1", [], |r| r.get(0))?;
        Ok(json!({"log": log, "externalRequests": ext, "externalChars": ext_chars}))
    })?;
    Ok(Json(json!({
        "dataDir": st.data_dir.to_string_lossy(), "db": st.db.path.to_string_lossy(),
        "sources": indexer::list_sources(&st)?, "excludes": cfg.excludes,
        "chatExternal": ai::is_external(&cfg.chat_provider, &cfg), "processExternal": ai::is_external(&cfg.process_provider, &cfg),
        "allowCloudProcessing": cfg.allow_cloud_processing, "telemetry": false,
        "alwaysBlocked": ["~/.ssh", "~/.gnupg", "~/.aws", "browser Login Data / Cookies / Web Data", ".env files", "*.pem *.key *.p12 *.pfx *.kdbx", "password manager folders", "Windows credential folders"],
        "providerLog": v["log"], "externalRequests": v["externalRequests"], "externalChars": v["externalChars"],
    })))
}

// ---------------- backup / restore / export ----------------

#[derive(Deserialize)]
struct DirBody {
    dir: String,
}
async fn backup(State(st): S, Json(b): Json<DirBody>) -> R {
    let name = format!("mindcorpus-backup-{}.db", chrono::Local::now().format("%Y%m%d-%H%M%S"));
    let out = std::path::Path::new(&b.dir).join(&name);
    let outs = out.to_string_lossy().to_string();
    st.db.write(|c| {
        c.execute("VACUUM INTO ?1", [&outs])?;
        Ok(())
    })?;
    st.db.log("info", Some("backup"), &format!("backup written to {outs}"));
    Ok(Json(json!({"path": outs, "bytes": std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0)})))
}
async fn restore(State(st): S, Json(b): Json<PathBody>) -> R {
    let c = rusqlite::Connection::open_with_flags(&b.path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let n: i64 = c.query_row("SELECT COUNT(*) FROM records", [], |r| r.get(0))?;
    drop(c);
    std::fs::copy(&b.path, st.data_dir.join("restore-pending.db"))?;
    st.db.log("info", Some("backup"), &format!("restore staged from {} ({n} records); restart Mindcorpus to finish", b.path));
    Ok(Json(json!({"records": n, "restartRequired": true})))
}
async fn export(State(st): S, Json(b): Json<DirBody>) -> R {
    let st2 = st.clone();
    let res = tokio::task::spawn_blocking(move || -> anyhow::Result<Value> {
        use std::io::Write;
        let dir = std::path::Path::new(&b.dir).join(format!("mindcorpus-export-{}", chrono::Local::now().format("%Y%m%d-%H%M%S")));
        std::fs::create_dir_all(&dir)?;
        let mut f = std::io::BufWriter::new(std::fs::File::create(dir.join("records.jsonl"))?);
        let n = st2.db.read(|c| {
            let mut s = c.prepare("SELECT r.id, r.uid, r.source_kind, r.kind, r.title, r.path, r.url, r.created_at, r.updated_at, p.name, r.summary, r.meta, rc.body FROM records r LEFT JOIN projects p ON p.id=r.project_id LEFT JOIN record_content rc ON rc.record_id=r.id WHERE r.deleted=0")?;
            let mut mem = c.prepare("SELECT kind, text, evidence, origin, confidence, status FROM memories WHERE record_id=?1")?;
            let mut n = 0;
            let mut rows = s.query([])?;
            while let Some(r) = rows.next()? {
                let id: i64 = r.get(0)?;
                let mems: Vec<Value> = mem.query_map([id], |m| Ok(json!({"kind": m.get::<_, String>(0)?, "text": m.get::<_, String>(1)?, "evidence": m.get::<_, Option<String>>(2)?, "origin": m.get::<_, String>(3)?, "confidence": m.get::<_, f64>(4)?, "status": m.get::<_, String>(5)?})))?.flatten().collect();
                let line = json!({"uid": r.get::<_, String>(1)?, "source": r.get::<_, String>(2)?, "kind": r.get::<_, String>(3)?, "title": r.get::<_, String>(4)?, "path": r.get::<_, Option<String>>(5)?, "url": r.get::<_, Option<String>>(6)?,
                    "created_at": r.get::<_, Option<i64>>(7)?, "updated_at": r.get::<_, Option<i64>>(8)?, "project": r.get::<_, Option<String>>(9)?, "summary": r.get::<_, Option<String>>(10)?,
                    "meta": serde_json::from_str::<Value>(&r.get::<_, String>(11)?).unwrap_or(json!({})), "original": r.get::<_, Option<String>>(12)?, "memories": mems});
                writeln!(f, "{line}")?;
                n += 1;
            }
            Ok(n)
        })?;
        f.flush()?;
        let projects = st2.db.read(|c| {
            let mut s = c.prepare("SELECT name, status, summary, aliases FROM projects")?;
            let v: Vec<Value> = s.query_map([], |r| Ok(json!({"name": r.get::<_, String>(0)?, "status": r.get::<_, String>(1)?, "summary": r.get::<_, Option<String>>(2)?, "aliases": r.get::<_, String>(3)?})))?.flatten().collect();
            Ok(v)
        })?;
        std::fs::write(dir.join("projects.json"), serde_json::to_string_pretty(&projects)?)?;
        std::fs::write(dir.join("README.txt"), "Mindcorpus export.\nrecords.jsonl: one JSON object per record, with the original content in \"original\" and AI-derived memories in \"memories\" (origin: user_stated | ai_inferred).\nprojects.json: projects.\n")?;
        Ok(json!({"dir": dir.to_string_lossy(), "records": n}))
    })
    .await??;
    Ok(Json(res))
}

async fn reveal(Json(b): Json<PathBody>) -> R {
    let p = std::path::Path::new(&b.path);
    if !p.exists() {
        return Err(anyhow::anyhow!("file no longer exists: {}", b.path).into());
    }
    #[cfg(target_os = "windows")]
    std::process::Command::new("explorer").arg(format!("/select,{}", b.path)).spawn()?;
    #[cfg(target_os = "macos")]
    std::process::Command::new("open").args(["-R", &b.path]).spawn()?;
    #[cfg(all(unix, not(target_os = "macos")))]
    std::process::Command::new("xdg-open").arg(p.parent().unwrap_or(p)).spawn()?;
    Ok(Json(json!({"ok": true})))
}

#[allow(dead_code)]
fn _unused(_: HeaderMap) {}
