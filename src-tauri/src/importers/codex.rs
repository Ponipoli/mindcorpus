//! OpenAI Codex CLI sessions: ~/.codex/sessions/YYYY/MM/DD/rollout-*.jsonl
//! Lines: {timestamp, type: session_meta|response_item|event_msg|turn_context, payload}
use super::{clean_agent_text, project_from_cwd, Msg, Parsed};
use anyhow::Result;
use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

pub fn default_root() -> Option<PathBuf> {
    let home = std::env::var("CODEX_HOME").map(PathBuf::from).ok().or_else(|| dirs::home_dir().map(|h| h.join(".codex")))?;
    Some(home.join("sessions")).filter(|p| p.exists())
}

pub fn list_files(root: &Path) -> Vec<PathBuf> {
    // Follow a symlinked root (e.g. ~/.codex/sessions kept in a central folder).
    let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    walkdir::WalkDir::new(&root)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file() && e.path().extension().is_some_and(|x| x == "jsonl"))
        .map(|e| e.into_path())
        .collect()
}

pub fn parse_file(path: &Path) -> Result<Option<Parsed>> {
    let reader = BufReader::new(std::fs::File::open(path)?);
    let mut msgs = Vec::new();
    let mut id = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let mut cwd: Option<String> = None;
    let mut created: Option<i64> = None;
    let mut last: Option<i64> = None;
    let mut model: Option<String> = None;
    for line in reader.lines() {
        let Ok(line) = line else { continue };
        let Ok(o) = serde_json::from_str::<Value>(&line) else { continue };
        let ts = o.get("timestamp").and_then(Value::as_str).and_then(crate::util::parse_ts);
        let p = o.get("payload").cloned().unwrap_or(Value::Null);
        match o.get("type").and_then(Value::as_str) {
            Some("session_meta") => {
                if let Some(s) = p.get("id").and_then(Value::as_str) {
                    id = s.to_string();
                }
                cwd = p.get("cwd").and_then(Value::as_str).map(String::from);
                created = p.get("timestamp").and_then(Value::as_str).and_then(crate::util::parse_ts).or(ts);
            }
            Some("turn_context") => {
                if model.is_none() {
                    model = p.get("model").and_then(Value::as_str).map(String::from);
                }
            }
            Some("response_item") if p.get("type").and_then(Value::as_str) == Some("message") => {
                let role = p.get("role").and_then(Value::as_str).unwrap_or("");
                if role != "user" && role != "assistant" {
                    continue; // developer/system prompts are harness text
                }
                let mut text = String::new();
                if let Some(Value::Array(parts)) = p.get("content") {
                    for part in parts {
                        if let Some(t) = part.get("text").and_then(Value::as_str) {
                            if !text.is_empty() {
                                text.push('\n');
                            }
                            text.push_str(t);
                        }
                    }
                }
                let text = clean_agent_text(&text);
                if text.is_empty() || text.starts_with("<environment_context>") || text.starts_with("# AGENTS.md") || (text.contains("<cwd>") && text.contains("<shell>")) {
                    continue;
                }
                if ts.is_some() {
                    last = ts;
                }
                msgs.push(Msg { role: role.into(), ts, text });
            }
            _ => {}
        }
    }
    if !msgs.iter().any(|m| m.role == "user") {
        return Ok(None);
    }
    let first = msgs.iter().find(|m| m.role == "user").unwrap().text.clone();
    Ok(Some(Parsed {
        uid: format!("codex:{id}"),
        kind: "conversation".into(),
        title: super::title_from(&first, "Codex session"),
        path: Some(path.to_string_lossy().to_string()),
        created_at: created.or(msgs.first().and_then(|m| m.ts)),
        updated_at: last,
        project_hint: cwd.as_deref().and_then(project_from_cwd),
        meta: serde_json::json!({"app": "Codex", "cwd": cwd, "model": model}),
        messages: msgs,
        ..Default::default()
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_rollout() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("rollout-x.jsonl");
        std::fs::write(&p, r#"{"timestamp":"2026-11-15T15:29:05Z","type":"session_meta","payload":{"id":"s1","cwd":"C:\\dev\\Browserly","timestamp":"2026-11-15T15:29:05Z"}}
{"timestamp":"2026-11-15T15:29:06Z","type":"response_item","payload":{"type":"message","role":"developer","content":[{"type":"input_text","text":"system stuff"}]}}
{"timestamp":"2026-11-15T15:29:07Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"Add tab groups to my AI browser"}]}}
{"timestamp":"2026-11-15T15:29:09Z","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Done."}]}}
"#).unwrap();
        let r = parse_file(&p).unwrap().unwrap();
        assert_eq!(r.uid, "codex:s1");
        assert_eq!(r.messages.len(), 2);
        assert_eq!(r.project_hint.as_deref(), Some("Browserly"));
        assert!(!r.full_text().contains("system stuff"));
    }
}
