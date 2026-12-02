//! "Ask your brain": retrieval-augmented chat with citations and follow-up context.
use crate::ai::{self, ChatMsg};
use crate::search::{self, Filters, Hit};
use crate::state::AppState;
use crate::util::{now_ms, truncate_chars};
use anyhow::Result;
use once_cell::sync::Lazy;
use regex::Regex;
use rusqlite::params;
use serde::Serialize;
use serde_json::json;

#[derive(Debug, Clone, Serialize)]
pub struct Citation {
    pub n: usize,
    pub record_id: i64,
    pub title: String,
    pub date: Option<i64>,
    pub source_kind: String,
    pub project: Option<String>,
    pub snippet: String,
    pub path: Option<String>,
    pub url: Option<String>,
}

const DAY: i64 = 86_400_000;

/// Recognise relative time phrases ("six months ago", "last week", "in 2025") and turn them into a date window.
pub fn time_window(q: &str, now: i64) -> Option<(i64, i64)> {
    static AGO: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\b(\d+|a|an|one|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve|few|couple of)\s+(day|week|month|year)s?\s+ago").unwrap());
    static LAST: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\b(last|past|this)\s+(week|month|year)").unwrap());
    static YEAR: Lazy<Regex> = Lazy::new(|| Regex::new(r"\b(?:in|during)\s+(20\d\d)\b").unwrap());
    let unit = |u: &str| match u.to_lowercase().as_str() {
        "day" => DAY,
        "week" => 7 * DAY,
        "month" => 30 * DAY,
        _ => 365 * DAY,
    };
    if let Some(c) = AGO.captures(q) {
        let n: i64 = match c[1].to_lowercase().as_str() {
            "a" | "an" | "one" => 1, "two" | "couple of" => 2, "three" | "few" => 3, "four" => 4, "five" => 5, "six" => 6, "seven" => 7,
            "eight" => 8, "nine" => 9, "ten" => 10, "eleven" => 11, "twelve" => 12, x => x.parse().unwrap_or(1),
        };
        let u = unit(&c[2]);
        let center = now - n * u;
        let half = (u / 2).max(DAY) + if c[1].eq_ignore_ascii_case("few") { u } else { 0 };
        return Some((center - half, center + half));
    }
    if let Some(c) = LAST.captures(q) {
        let u = unit(&c[2]);
        return Some(if c[1].eq_ignore_ascii_case("this") { (now - u, now + DAY) } else { (now - 2 * u, now + DAY) });
    }
    if let Some(c) = YEAR.captures(q) {
        let y: i32 = c[1].parse().ok()?;
        let s = chrono::NaiveDate::from_ymd_opt(y, 1, 1)?.and_hms_opt(0, 0, 0)?.and_utc().timestamp_millis();
        let e = chrono::NaiveDate::from_ymd_opt(y + 1, 1, 1)?.and_hms_opt(0, 0, 0)?.and_utc().timestamp_millis();
        return Some((s, e));
    }
    None
}

pub async fn retrieve(st: &AppState, query: &str, filters: &Filters, k: usize) -> Result<Vec<Hit>> {
    let fts = search::fts_search(&st.db, query, filters, 60)?;
    let mut vec = vec![];
    if st.index.read().len() > 0 {
        if let Ok(qv) = crate::embed::query(query).await {
            {
                let allow = search::allowed_records(&st.db, filters)?;
                vec = st.index.read().search(&qv, 60, allow.as_ref());
            }
        }
    }
    let fused = search::fuse(&fts, &vec, 2);
    let mut seen = std::collections::HashMap::<i64, usize>::new();
    let picked: Vec<_> = fused
        .into_iter()
        .filter(|h| {
            let c = seen.entry(h.0).or_default();
            *c += 1;
            *c <= 2
        })
        .take(k)
        .collect();
    search::hydrate(&st.db, &picked, query)
}

const SYSTEM: &str = "You are the user's second brain: an assistant that answers questions about the user's own archived conversations, documents and notes.
Rules:
- Answer ONLY from the numbered sources and memory notes provided. Cite sources inline like [1] or [2][5] after each claim.
- If the sources do not contain the answer, say so plainly and say what is missing. Never invent projects, dates, decisions or quotes.
- Distinguish what the user said from what an AI assistant suggested in those conversations. Memory notes marked 'AI-inferred' are interpretations, not things the user said.
- When sources disagree or a decision changed over time, point it out with dates, and say which is more recent.
- Be concise and concrete. Use short paragraphs or bullet lists. Address the user as 'you'.";

pub struct Prepared {
    pub thread_id: i64,
    pub citations: Vec<Citation>,
    pub messages: Vec<ChatMsg>,
    pub record_ids: Vec<i64>,
    pub search_query: String,
}

pub async fn prepare(st: &AppState, thread_id: Option<i64>, question: &str, filters: Filters) -> Result<Prepared> {
    let cfg = st.config();
    let now = now_ms();
    let thread_id = match thread_id {
        Some(t) => t,
        None => st.db.write(|c| {
            c.execute("INSERT INTO chat_threads(title,created_at,updated_at) VALUES(?1,?2,?2)", params![truncate_chars(question, 60), now])?;
            Ok(c.last_insert_rowid())
        })?,
    };
    let history: Vec<ChatMsg> = st.db.read(|c| {
        let mut s = c.prepare("SELECT role, text FROM chat_messages WHERE thread_id=?1 ORDER BY id DESC LIMIT 6")?;
        let mut v: Vec<ChatMsg> = s.query_map([thread_id], |r| Ok(ChatMsg { role: r.get(0)?, content: r.get(1)? }))?.flatten().collect();
        v.reverse();
        Ok(v)
    })?;

    // Follow-ups ("what feature did I want next?") are rewritten into standalone search queries.
    let mut search_query = question.to_string();
    if !history.is_empty() && cfg.ai_ready() {
        let convo: String = history.iter().map(|m| format!("{}: {}", m.role, truncate_chars(&m.content, 400))).collect::<Vec<_>>().join("\n");
        let p = format!("Conversation so far:\n{convo}\n\nFollow-up question: {question}\n\nRewrite the follow-up as one standalone search query that names the specific project/topic it refers to. Reply with the query only.");
        ai::log_request(&st.db, &cfg, &cfg.chat_provider, &cfg.chat_model, "query rewrite", p.len(), &[]);
        if let Ok(q) = ai::complete(&cfg, &cfg.chat_provider, &cfg.chat_model, "You rewrite follow-up questions into standalone search queries.", &p, false).await {
            let q = q.trim().trim_matches('"').lines().next().unwrap_or("").to_string();
            if q.len() > 3 && q.len() < 300 {
                search_query = format!("{q} {question}");
            }
        }
    }
    let mut f = filters;
    if f.from.is_none() && f.to.is_none() {
        if let Some((a, b)) = time_window(question, now) {
            f.from = Some(a);
            f.to = Some(b);
        }
    }
    let mut hits = retrieve(st, &search_query, &f, 12).await?;
    if hits.is_empty() && (f.from.is_some()) {
        // the time window was a guess; fall back to the whole archive
        let mut g = f.clone();
        g.from = None;
        g.to = None;
        hits = retrieve(st, &search_query, &g, 12).await?;
    }

    let mut record_ids: Vec<i64> = hits.iter().map(|h| h.record_id).collect();
    record_ids.dedup();
    let mut citations = Vec::new();
    let mut ctx = String::new();
    let full_chunks: Vec<(i64, String)> = st.db.read(|c| {
        let mut s = c.prepare("SELECT id, text FROM chunks WHERE id=?1")?;
        Ok(hits.iter().filter_map(|h| s.query_row([h.chunk_id], |r| Ok((r.get(0)?, r.get(1)?))).ok()).collect())
    })?;
    for (i, h) in hits.iter().enumerate() {
        let n = i + 1;
        let date = h.date.and_then(chrono::DateTime::from_timestamp_millis).map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_else(|| "date unknown".into());
        let text = full_chunks.iter().find(|c| c.0 == h.chunk_id).map(|c| c.1.clone()).unwrap_or_else(|| h.snippet.clone());
        let speaker = match h.role.as_deref() { Some("user") => "the user said", Some("assistant") => "an AI assistant replied", _ => "document text" };
        ctx.push_str(&format!(
            "[{n}] \"{}\" (item {}) — {} · {} · project: {} · {speaker}:\n{}\n\n",
            h.title, h.record_id, source_label(&h.source_kind), date, h.project.clone().unwrap_or_else(|| "none".into()), truncate_chars(&text, 1400)
        ));
        citations.push(Citation { n, record_id: h.record_id, title: h.title.clone(), date: h.date, source_kind: h.source_kind.clone(), project: h.project.clone(), snippet: h.snippet.clone(), path: h.path.clone(), url: h.url.clone() });
    }

    // Structured memories attached to the retrieved records.
    let notes: String = st.db.read(|c| {
        let mut out = String::new();
        let mut s = c.prepare("SELECT kind, text, origin, status, ts FROM memories WHERE record_id=?1 ORDER BY confidence DESC LIMIT 5")?;
        for (i, rid) in hits.iter().map(|h| h.record_id).enumerate() {
            if hits[..i].iter().any(|h| h.record_id == rid) {
                continue;
            }
            let n = i + 1;
            for (k, t, o, stt, ts) in s.query_map([rid], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, Option<i64>>(4)?)))?.flatten() {
                let d = ts.and_then(chrono::DateTime::from_timestamp_millis).map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default();
                let o = if o == "user_stated" { "user-stated" } else { "AI-inferred" };
                out.push_str(&format!("- ({k}, {o}, {stt}, {d}, from [{n}]) {t}\n"));
            }
        }
        Ok(out)
    })?;
    // A compact list of known projects helps with "what have I been building" questions.
    let projects: String = st.db.read(|c| {
        let mut s = c.prepare("SELECT p.name, p.status, COUNT(r.id), MIN(COALESCE(r.created_at,r.updated_at)), MAX(COALESCE(r.updated_at,r.created_at)) FROM projects p JOIN records r ON r.project_id=p.id AND r.deleted=0 GROUP BY p.id ORDER BY 5 DESC LIMIT 40")?;
        let fmt = |t: Option<i64>| t.and_then(chrono::DateTime::from_timestamp_millis).map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or("?".into());
        let rows: Vec<String> = s
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, Option<i64>>(3)?, r.get::<_, Option<i64>>(4)?)))?
            .flatten()
            .map(|(n, stt, cnt, a, b)| format!("- {n} ({stt}; {cnt} items; {} → {})", fmt(a), fmt(b)))
            .collect();
        Ok(rows.join("\n"))
    })?;

    // What the assistant has learned about the user in earlier chats.
    let learned: String = st.db.read(|c| {
        let mut s = c.prepare("SELECT id, kind, text, origin, created_at FROM notes WHERE status='active' ORDER BY updated_at DESC LIMIT 60")?;
        let rows: Vec<String> = s
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, i64>(4)?)))?
            .flatten()
            .map(|(id, k, t, o, ts)| {
                let d = chrono::DateTime::from_timestamp_millis(ts).map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default();
                format!("- (note {id}, {k}, {}, {d}) {t}", if o == "user_stated" { "user said" } else { "your inference" })
            })
            .collect();
        Ok(rows.join("\n"))
    })?;
    let today = chrono::Utc::now().format("%Y-%m-%d");
    let user_turn = format!(
        "Today is {today}.\n\nWHAT YOU HAVE LEARNED ABOUT THE USER (your own memory from earlier chats):\n{}\n\nKNOWN PROJECTS (from the archive index):\n{projects}\n\nSOURCES:\n{}\nMEMORY NOTES:\n{}\nQUESTION: {question}",
        if learned.is_empty() { "(nothing yet)".to_string() } else { learned },
        if ctx.is_empty() { "(no matching sources found)\n".to_string() } else { ctx },
        if notes.is_empty() { "(none)".to_string() } else { notes }
    );
    let mut messages = history;
    messages.push(ChatMsg { role: "user".into(), content: user_turn });
    st.db.write(|c| {
        c.execute("INSERT INTO chat_messages(thread_id,role,text,citations,ts) VALUES(?1,'user',?2,'[]',?3)", params![thread_id, question, now])?;
        Ok(())
    })?;
    Ok(Prepared { thread_id, citations, messages, record_ids, search_query })
}

pub fn system_prompt() -> &'static str {
    SYSTEM
}

/// Attach the tool steps to the newest answer in a thread.
pub fn save_steps(st: &AppState, thread_id: i64, steps: &serde_json::Value) -> Result<()> {
    st.db.write(|c| {
        c.execute("UPDATE chat_messages SET steps=?1 WHERE id=(SELECT MAX(id) FROM chat_messages WHERE thread_id=?2 AND role='assistant')", params![steps.to_string(), thread_id])?;
        Ok(())
    })
}

pub fn save_answer(st: &AppState, thread_id: i64, text: &str, citations: &[Citation]) -> Result<()> {
    st.db.write(|c| {
        c.execute("INSERT INTO chat_messages(thread_id,role,text,citations,ts) VALUES(?1,'assistant',?2,?3,?4)", params![thread_id, text, json!(citations).to_string(), now_ms()])?;
        c.execute("UPDATE chat_threads SET updated_at=?1 WHERE id=?2", params![now_ms(), thread_id])?;
        Ok(())
    })
}

pub fn source_label(kind: &str) -> &'static str {
    match kind {
        "claude_code" => "Claude Code",
        "codex" => "Codex",
        "antigravity" => "Gemini (Antigravity)",
        "chatgpt_export" => "ChatGPT",
        "claude_export" => "Claude",
        "gemini_takeout" => "Gemini",
        "chrome_bookmarks" => "Bookmarks",
        "folder" => "Files",
        "capture" => "Capture",
        _ => "Archive",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn relative_time() {
        let now = 1_800_000_000_000;
        let (a, b) = time_window("what was I working on six months ago?", now).unwrap();
        assert!(a < now - 170 * DAY && b > now - 190 * DAY && b < now);
        assert!(time_window("tell me about the meeting assistant", now).is_none());
        let (a, _) = time_window("ideas from last month", now).unwrap();
        assert!(a <= now - 59 * DAY);
        assert!(time_window("what did I build in 2025", now).is_some());
    }
}
