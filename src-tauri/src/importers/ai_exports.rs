//! Official export files:
//!  - ChatGPT: Settings → Data controls → Export → conversations.json (tree of `mapping` nodes)
//!  - Claude.ai: Settings → Privacy → Export data → conversations.json (`chat_messages`)
//!  - Gemini: Google Takeout → "My Activity / Gemini Apps" → MyActivity.json
//! The format is detected from content, so the user can drop any of these files (or the .zip).
use super::{Msg, Parsed};
use anyhow::{bail, Result};
use serde_json::Value;
use std::io::Read;
use std::path::Path;

pub fn load_json(path: &Path) -> Result<Vec<(String, Value)>> {
    let lower = path.to_string_lossy().to_lowercase();
    if lower.ends_with(".zip") {
        let mut z = zip::ZipArchive::new(std::fs::File::open(path)?)?;
        let mut out = Vec::new();
        for i in 0..z.len() {
            let mut f = z.by_index(i)?;
            let name = f.name().map(|n| n.to_string()).unwrap_or_default();
            let n = name.to_lowercase();
            if n.ends_with("conversations.json") || (n.contains("gemini") && n.ends_with("myactivity.json")) {
                let mut s = String::new();
                f.read_to_string(&mut s)?;
                out.push((name, serde_json::from_str(&s)?));
            }
        }
        if out.is_empty() {
            bail!("no conversations.json or Gemini MyActivity.json inside the zip");
        }
        return Ok(out);
    }
    let s = std::fs::read_to_string(path)?;
    Ok(vec![(path.to_string_lossy().to_string(), serde_json::from_str(&s)?)])
}

pub fn detect(v: &Value) -> &'static str {
    let first = v.as_array().and_then(|a| a.first());
    match first {
        Some(o) if o.get("mapping").is_some() => "chatgpt",
        Some(o) if o.get("chat_messages").is_some() => "claude",
        Some(o) if o.get("header").and_then(Value::as_str).is_some_and(|h| h.contains("Gemini") || h.contains("Bard")) => "gemini",
        Some(o) if o.get("products").is_some() => "gemini",
        _ => "unknown",
    }
}

pub fn parse_any(path: &Path) -> Result<(String, Vec<Parsed>)> {
    let mut all = Vec::new();
    let mut kinds = Vec::new();
    for (name, v) in load_json(path)? {
        let k = detect(&v);
        let recs = match k {
            "chatgpt" => parse_chatgpt(&v),
            "claude" => parse_claude(&v),
            "gemini" => parse_gemini(&v),
            _ => bail!("{name}: not a recognised ChatGPT, Claude or Gemini export"),
        };
        kinds.push(k);
        for mut r in recs {
            r.path = Some(path.to_string_lossy().to_string());
            all.push(r);
        }
    }
    kinds.dedup();
    Ok((kinds.join("+"), all))
}

fn text_of_chatgpt_content(c: &Value) -> String {
    let mut s = String::new();
    if let Some(parts) = c.get("parts").and_then(Value::as_array) {
        for p in parts {
            if let Some(t) = p.as_str() {
                s.push_str(t);
            } else if let Some(t) = p.get("text").and_then(Value::as_str) {
                s.push_str(t);
            }
        }
    } else if let Some(t) = c.get("text").and_then(Value::as_str) {
        s.push_str(t);
    }
    s
}

pub fn parse_chatgpt(v: &Value) -> Vec<Parsed> {
    let mut out = Vec::new();
    for conv in v.as_array().into_iter().flatten() {
        let id = conv.get("conversation_id").or(conv.get("id")).and_then(Value::as_str).unwrap_or_default().to_string();
        let mapping = match conv.get("mapping").and_then(Value::as_object) { Some(m) => m, None => continue };
        // Follow the active branch: from current_node up through parents, then reverse.
        let mut chain = Vec::new();
        let mut node = conv.get("current_node").and_then(Value::as_str).map(String::from);
        let mut guard = 0;
        while let Some(n) = node {
            guard += 1;
            if guard > 100_000 { break; }
            let Some(entry) = mapping.get(&n) else { break };
            chain.push(entry.clone());
            node = entry.get("parent").and_then(Value::as_str).map(String::from);
        }
        if chain.is_empty() {
            chain = mapping.values().cloned().collect();
        } else {
            chain.reverse();
        }
        let mut msgs = Vec::new();
        for e in chain {
            let Some(m) = e.get("message") else { continue };
            let role = m.pointer("/author/role").and_then(Value::as_str).unwrap_or("");
            if role != "user" && role != "assistant" { continue; }
            if m.pointer("/metadata/is_visually_hidden_from_conversation").and_then(Value::as_bool) == Some(true) { continue; }
            let text = m.get("content").map(text_of_chatgpt_content).unwrap_or_default();
            if text.trim().is_empty() { continue; }
            let ts = m.get("create_time").and_then(Value::as_f64).and_then(crate::util::secs_to_ms);
            msgs.push(Msg { role: role.into(), ts, text });
        }
        if msgs.is_empty() { continue; }
        out.push(Parsed {
            uid: format!("chatgpt:{id}"),
            kind: "conversation".into(),
            title: conv.get("title").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or("Untitled ChatGPT conversation").into(),
            url: if id.is_empty() { None } else { Some(format!("https://chatgpt.com/c/{id}")) },
            created_at: conv.get("create_time").and_then(Value::as_f64).and_then(crate::util::secs_to_ms),
            updated_at: conv.get("update_time").and_then(Value::as_f64).and_then(crate::util::secs_to_ms),
            meta: serde_json::json!({"app": "ChatGPT", "model": conv.get("default_model_slug")}),
            messages: msgs,
            ..Default::default()
        });
    }
    out
}

pub fn parse_claude(v: &Value) -> Vec<Parsed> {
    let mut out = Vec::new();
    for conv in v.as_array().into_iter().flatten() {
        let id = conv.get("uuid").and_then(Value::as_str).unwrap_or_default().to_string();
        let mut msgs = Vec::new();
        for m in conv.get("chat_messages").and_then(Value::as_array).into_iter().flatten() {
            let role = match m.get("sender").and_then(Value::as_str) { Some("human") => "user", Some("assistant") => "assistant", _ => continue };
            let mut text = m.get("text").and_then(Value::as_str).unwrap_or("").to_string();
            if text.trim().is_empty() {
                for c in m.get("content").and_then(Value::as_array).into_iter().flatten() {
                    if let Some(t) = c.get("text").and_then(Value::as_str) { text.push_str(t); text.push('\n'); }
                }
            }
            if text.trim().is_empty() { continue; }
            let ts = m.get("created_at").and_then(Value::as_str).and_then(crate::util::parse_ts);
            msgs.push(Msg { role: role.into(), ts, text });
        }
        if msgs.is_empty() { continue; }
        out.push(Parsed {
            uid: format!("claude_ai:{id}"),
            kind: "conversation".into(),
            title: conv.get("name").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or("Untitled Claude conversation").into(),
            url: if id.is_empty() { None } else { Some(format!("https://claude.ai/chat/{id}")) },
            created_at: conv.get("created_at").and_then(Value::as_str).and_then(crate::util::parse_ts),
            updated_at: conv.get("updated_at").and_then(Value::as_str).and_then(crate::util::parse_ts),
            meta: serde_json::json!({"app": "Claude"}),
            messages: msgs,
            ..Default::default()
        });
    }
    out
}

/// Gemini Takeout is an activity log: each entry is one prompt (title "Prompted …")
/// with the response as HTML in safeHtmlItem. Entries are grouped per day into one
/// conversation record, because Takeout carries no conversation ids.
pub fn parse_gemini(v: &Value) -> Vec<Parsed> {
    use std::collections::BTreeMap;
    let tag = regex::Regex::new(r"<[^>]+>").unwrap();
    let mut days: BTreeMap<String, Vec<(i64, String, String)>> = BTreeMap::new();
    for e in v.as_array().into_iter().flatten() {
        let Some(ts) = e.get("time").and_then(Value::as_str).and_then(crate::util::parse_ts) else { continue };
        let title = e.get("title").and_then(Value::as_str).unwrap_or("");
        let prompt = title.strip_prefix("Prompted ").unwrap_or(title).to_string();
        let mut resp = String::new();
        for h in e.get("safeHtmlItem").and_then(Value::as_array).into_iter().flatten() {
            if let Some(html) = h.get("html").and_then(Value::as_str) {
                resp.push_str(&tag.replace_all(&html.replace("<br>", "\n").replace("</p>", "\n\n"), ""));
            }
        }
        let day = chrono::DateTime::from_timestamp_millis(ts).map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default();
        days.entry(day).or_default().push((ts, prompt, resp));
    }
    let mut out = Vec::new();
    for (day, mut items) in days {
        items.sort_by_key(|x| x.0);
        let mut msgs = Vec::new();
        for (ts, p, r) in &items {
            if !p.trim().is_empty() { msgs.push(Msg { role: "user".into(), ts: Some(*ts), text: p.clone() }); }
            if !r.trim().is_empty() { msgs.push(Msg { role: "assistant".into(), ts: Some(*ts), text: r.trim().to_string() }); }
        }
        if msgs.is_empty() { continue; }
        out.push(Parsed {
            uid: format!("gemini:{day}"),
            kind: "conversation".into(),
            title: format!("Gemini · {} ({} prompts)", crate::util::truncate_chars(&items[0].1, 60), items.len()),
            created_at: Some(items[0].0),
            updated_at: Some(items.last().unwrap().0),
            meta: serde_json::json!({"app": "Gemini", "groupedBy": "day"}),
            messages: msgs,
            ..Default::default()
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chatgpt_active_branch() {
        let v: Value = serde_json::from_str(r#"[{"id":"c1","title":"Meeting assistant","create_time":1700000000.5,"update_time":1700000100.0,"current_node":"n3",
          "mapping":{"n0":{"id":"n0","message":null,"parent":null},
          "n1":{"id":"n1","parent":"n0","message":{"author":{"role":"user"},"create_time":1700000001.0,"content":{"content_type":"text","parts":["An AI that joins my meetings"]}}},
          "n2":{"id":"n2","parent":"n1","message":{"author":{"role":"assistant"},"create_time":1700000002.0,"content":{"content_type":"text","parts":["Old branch"]}}},
          "n3":{"id":"n3","parent":"n1","message":{"author":{"role":"assistant"},"create_time":1700000003.0,"content":{"content_type":"text","parts":["Edited branch"]}}}}}]"#).unwrap();
        assert_eq!(detect(&v), "chatgpt");
        let r = parse_chatgpt(&v);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].messages.len(), 2);
        assert_eq!(r[0].messages[1].text, "Edited branch");
        assert_eq!(r[0].created_at, Some(1700000000500));
    }
    #[test]
    fn claude_export() {
        let v: Value = serde_json::from_str(r#"[{"uuid":"u1","name":"Pricing","created_at":"2025-03-01T10:00:00Z","updated_at":"2025-03-01T11:00:00Z","chat_messages":[{"sender":"human","text":"Price at $20/mo?","created_at":"2025-03-01T10:00:00Z"},{"sender":"assistant","text":"","content":[{"type":"text","text":"Reasonable."}]}]}]"#).unwrap();
        assert_eq!(detect(&v), "claude");
        let r = parse_claude(&v);
        assert_eq!(r[0].messages.len(), 2);
        assert_eq!(r[0].messages[1].ts, None); // missing timestamps stay missing
    }
    #[test]
    fn gemini_takeout() {
        let v: Value = serde_json::from_str(r#"[{"header":"Gemini Apps","title":"Prompted What is RAG?","time":"2025-02-01T10:00:00.000Z","safeHtmlItem":[{"html":"<p>Retrieval augmented generation.</p>"}],"products":["Gemini Apps"]},
        {"header":"Gemini Apps","title":"Prompted And vectors?","time":"2025-02-01T10:05:00.000Z","products":["Gemini Apps"]}]"#).unwrap();
        assert_eq!(detect(&v), "gemini");
        let r = parse_gemini(&v);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].messages.len(), 3);
        assert!(r[0].messages[1].text.contains("Retrieval augmented"));
    }
}
