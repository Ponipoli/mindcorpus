//! Chromium bookmarks (Chrome, Edge, Brave). Reads only the `Bookmarks` JSON file —
//! never Login Data, Cookies or other credential stores.
use super::Parsed;
use anyhow::Result;
use serde_json::Value;
use std::path::{Path, PathBuf};

pub fn candidates() -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    #[cfg(windows)]
    let table: &[(&str, &str)] = &[
        ("Chrome", "Google/Chrome/User Data/Default/Bookmarks"),
        ("Edge", "Microsoft/Edge/User Data/Default/Bookmarks"),
        ("Brave", "BraveSoftware/Brave-Browser/User Data/Default/Bookmarks"),
    ];
    #[cfg(target_os = "macos")]
    let table: &[(&str, &str)] = &[
        ("Chrome", "Google/Chrome/Default/Bookmarks"),
        ("Edge", "Microsoft Edge/Default/Bookmarks"),
        ("Brave", "BraveSoftware/Brave-Browser/Default/Bookmarks"),
    ];
    #[cfg(all(unix, not(target_os = "macos")))]
    let table: &[(&str, &str)] = &[
        ("Chrome", "google-chrome/Default/Bookmarks"),
        ("Chromium", "chromium/Default/Bookmarks"),
        ("Edge", "microsoft-edge/Default/Bookmarks"),
        ("Brave", "BraveSoftware/Brave-Browser/Default/Bookmarks"),
    ];
    #[cfg(any(windows, target_os = "macos"))]
    let base = dirs::data_local_dir();
    #[cfg(all(unix, not(target_os = "macos")))]
    let base = dirs::config_dir();
    if let Some(base) = base {
        for (name, rel) in table {
            let p = base.join(rel);
            if p.exists() {
                out.push((name.to_string(), p));
            }
        }
    }
    out
}

/// Chromium stores times as microseconds since 1601-01-01.
fn webkit_ms(s: &str) -> Option<i64> {
    let v: i64 = s.parse().ok()?;
    if v <= 0 { return None; }
    Some(v / 1000 - 11_644_473_600_000)
}

pub fn parse(path: &Path, browser: &str) -> Result<Vec<Parsed>> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path)?)?;
    let mut out = Vec::new();
    fn walk(n: &Value, folder: &str, browser: &str, out: &mut Vec<Parsed>) {
        match n.get("type").and_then(Value::as_str) {
            Some("url") => {
                let url = n.get("url").and_then(Value::as_str).unwrap_or("");
                let name = n.get("name").and_then(Value::as_str).unwrap_or(url);
                out.push(Parsed {
                    uid: format!("bookmark:{}", crate::util::hash_str(url)),
                    kind: "bookmark".into(),
                    title: name.to_string(),
                    url: Some(url.to_string()),
                    created_at: n.get("date_added").and_then(Value::as_str).and_then(webkit_ms),
                    body: format!("{name}\n{url}\nFolder: {folder}"),
                    meta: serde_json::json!({"browser": browser, "folder": folder}),
                    ..Default::default()
                });
            }
            _ => {
                let name = n.get("name").and_then(Value::as_str).unwrap_or("");
                let path = if folder.is_empty() { name.to_string() } else { format!("{folder}/{name}") };
                for c in n.get("children").and_then(Value::as_array).into_iter().flatten() {
                    walk(c, &path, browser, out);
                }
            }
        }
    }
    if let Some(roots) = v.get("roots").and_then(Value::as_object) {
        for (_, r) in roots {
            walk(r, "", browser, &mut out);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn webkit_time() {
        // 2020-01-01T00:00:00Z
        assert_eq!(super::webkit_ms("13222310400000000"), Some(1577836800000));
    }
}
