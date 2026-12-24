//! Claude Code sessions: ~/.claude/projects/<encoded-cwd>/<session-id>.jsonl
//! One JSON object per line. We keep user prompts and assistant text; tool calls
//! and tool output are summarized as a short marker, never treated as user speech.
use super::{clean_agent_text, project_from_cwd, Msg, Parsed};
use anyhow::Result;
use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

pub fn default_root() -> Option<PathBuf> {
    dirs::home_dir().map(|h| h.join(".claude").join("projects")).filter(|p| p.exists())
}

pub fn list_files(root: &Path) -> Vec<PathBuf> {
    // Follow a symlinked root (e.g. ~/.claude/projects kept in a central folder).
    let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    walkdir::WalkDir::new(&root)
        .max_depth(2)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file() && e.path().extension().is_some_and(|x| x == "jsonl"))
        .map(|e| e.into_path())
        .collect()
}

pub fn parse_file(path: &Path) -> Result<Option<Parsed>> {
    let f = std::fs::File::open(path)?;
    let reader = BufReader::with_capacity(1 << 20, f);
    let mut msgs: Vec<Msg> = Vec::new();
    let mut session_id = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let mut cwd: Option<String> = None;
    let mut custom_title: Option<String> = None;
    let mut ai_title: Option<String> = None;
    let mut summary: Option<String> = None;
    let mut git_branch: Option<String> = None;
    let mut first_ts: Option<i64> = None;
    let mut last_ts: Option<i64> = None;
    let mut tool_uses = 0usize;
    let mut bad_lines = 0usize;

    for line in reader.lines() {
        let Ok(line) = line else { bad_lines += 1; continue };
        if line.trim().is_empty() {
            continue;
        }
        let Ok(o) = serde_json::from_str::<Value>(&line) else { bad_lines += 1; continue };
        let typ = o.get("type").and_then(Value::as_str).unwrap_or("");
        match typ {
            "custom-title" => custom_title = o.get("customTitle").and_then(Value::as_str).map(String::from),
            "ai-title" => ai_title = o.get("aiTitle").or(o.get("title")).and_then(Value::as_str).map(String::from),
            "summary" => summary = o.get("summary").and_then(Value::as_str).map(String::from),
            "user" | "assistant" => {
                if o.get("isSidechain").and_then(Value::as_bool) == Some(true) || o.get("isMeta").and_then(Value::as_bool) == Some(true) {
                    continue;
                }
                if let Some(s) = o.get("sessionId").and_then(Value::as_str) {
                    session_id = s.to_string();
                }
                if cwd.is_none() {
                    cwd = o.get("cwd").and_then(Value::as_str).map(String::from);
                }
                if git_branch.is_none() {
                    git_branch = o.get("gitBranch").and_then(Value::as_str).map(String::from);
                }
                let ts = o.get("timestamp").and_then(Value::as_str).and_then(crate::util::parse_ts);
                if let Some(t) = ts {
                    first_ts = Some(first_ts.map_or(t, |f: i64| f.min(t)));
                    last_ts = Some(last_ts.map_or(t, |l: i64| l.max(t)));
                }
                let content = o.pointer("/message/content");
                let mut text = String::new();
                match content {
                    Some(Value::String(s)) => text.push_str(s),
                    Some(Value::Array(parts)) => {
                        for p in parts {
                            match p.get("type").and_then(Value::as_str) {
                                Some("text") => {
                                    if let Some(t) = p.get("text").and_then(Value::as_str) {
                                        if !text.is_empty() {
                                            text.push('\n');
                                        }
                                        text.push_str(t);
                                    }
                                }
                                Some("tool_use") => tool_uses += 1,
                                _ => {} // tool_result, thinking, images: not user speech
                            }
                        }
                    }
                    _ => {}
                }
                let text = clean_agent_text(&text);
                if text.is_empty() || text.starts_with("[Request interrupted") || text.starts_with("Caveat:") {
                    continue;
                }
                let role = if typ == "user" { "user" } else { "assistant" };
                // merge consecutive assistant fragments
                if let Some(last) = msgs.last_mut() {
                    if last.role == role && role == "assistant" {
                        last.text.push_str("\n\n");
                        last.text.push_str(&text);
                        continue;
                    }
                }
                msgs.push(Msg { role: role.into(), ts, text });
            }
            _ => {}
        }
    }
    if !msgs.iter().any(|m| m.role == "user") {
        return Ok(None);
    }
    let first_user = msgs.iter().find(|m| m.role == "user").map(|m| m.text.clone()).unwrap_or_default();
    let title = custom_title
        .or(ai_title)
        .or(summary.clone())
        .unwrap_or_else(|| super::title_from(&first_user, "Claude Code session"));
    let project_hint = cwd.as_deref().and_then(project_from_cwd);
    Ok(Some(Parsed {
        uid: format!("claude_code:{session_id}"),
        kind: "conversation".into(),
        title,
        path: Some(path.to_string_lossy().to_string()),
        url: None,
        created_at: first_ts,
        updated_at: last_ts,
        messages: msgs,
        body: String::new(),
        meta: serde_json::json!({"app": "Claude Code", "cwd": cwd, "gitBranch": git_branch, "toolCalls": tool_uses, "summary": summary, "skippedLines": bad_lines}),
        project_hint,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_session() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("abc.jsonl");
        std::fs::write(&p, r#"{"type":"user","sessionId":"abc","cwd":"C:\\Users\\X\\Desktop\\MeetBot","timestamp":"2026-01-02T10:00:00Z","message":{"role":"user","content":"Build an AI meeting assistant<system-reminder>noise</system-reminder>"}}
{"type":"assistant","timestamp":"2026-01-02T10:00:05Z","message":{"role":"assistant","content":[{"type":"text","text":"Sure."},{"type":"tool_use","name":"Bash","input":{}}]}}
{"type":"user","timestamp":"2026-01-02T10:00:06Z","message":{"role":"user","content":[{"type":"tool_result","content":"secret tool output"}]}}
not json
{"type":"custom-title","customTitle":"Meeting bot"}
"#).unwrap();
        let r = parse_file(&p).unwrap().unwrap();
        assert_eq!(r.title, "Meeting bot");
        assert_eq!(r.project_hint.as_deref(), Some("MeetBot"));
        assert_eq!(r.messages.len(), 2);
        assert_eq!(r.messages[0].text, "Build an AI meeting assistant");
        assert!(!r.full_text().contains("secret tool output"));
        assert_eq!(r.meta["skippedLines"], 1);
        assert!(r.created_at.is_some());
    }
}
