//! Source adapters. Each adapter turns an external format into `Parsed` records.
//! Adapters never invent data: missing timestamps stay `None`.
pub mod ai_exports;
pub mod antigravity;
pub mod bookmarks;
pub mod claude_code;
pub mod codex;
pub mod files;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Msg {
    pub role: String, // user | assistant | system
    pub ts: Option<i64>,
    pub text: String,
}

#[derive(Debug, Clone, Default)]
pub struct Parsed {
    pub uid: String,
    pub kind: String,
    pub title: String,
    pub path: Option<String>,
    pub url: Option<String>,
    pub created_at: Option<i64>,
    pub updated_at: Option<i64>,
    pub messages: Vec<Msg>,
    /// Original body for non-conversation records.
    pub body: String,
    pub meta: serde_json::Value,
    /// Strong project signal (e.g. working directory of a coding session).
    pub project_hint: Option<String>,
}

impl Parsed {
    /// Text used for indexing and for the stored original.
    pub fn full_text(&self) -> String {
        if self.messages.is_empty() {
            return self.body.clone();
        }
        let mut s = String::new();
        for m in &self.messages {
            s.push_str(&format!("[{}] {}\n\n", m.role, m.text.trim()));
        }
        s
    }
}

/// Derive a project name from a working directory, ignoring temp/scratch/home dirs.
pub fn project_from_cwd(cwd: &str) -> Option<String> {
    let lower = cwd.to_lowercase().replace('/', "\\");
    if lower.contains("\\appdata\\") || lower.contains("\\temp\\") || lower.contains("scratch") || lower.contains("\\.claude") {
        return None;
    }
    let parts: Vec<&str> = cwd.split(['\\', '/']).filter(|p| !p.is_empty()).collect();
    let last = *parts.last()?;
    let generic = ["desktop", "documents", "downloads", "users", "home", "src", "projects", "repos", "code", "dev", "c:", "d:", "onedrive"];
    if generic.contains(&last.to_lowercase().as_str()) {
        return None;
    }
    // a bare user home dir (C:\Users\Name)
    if parts.len() == 3 && parts[1].eq_ignore_ascii_case("users") {
        return None;
    }
    Some(last.to_string())
}

/// Remove harness noise that coding agents inject into user turns.
pub fn clean_agent_text(s: &str) -> String {
    use once_cell::sync::Lazy;
    use regex::Regex;
    static TAGS: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r"(?s)<(system-reminder|environment_context|command-message|command-name|command-args|local-command-stdout|local-command-stderr|user_instructions|skills_instructions|permissions instructions|ide_opened_file|ide_selection)>.*?</[a-z_ -]+>").unwrap()
    });
    static ENV: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?s)^\s*(<(shell|cwd|current_date|timezone|approval_policy|sandbox_mode|network_access|filesystem|writable_roots)>.*?</[a-z_]+>\s*)+").unwrap());
    // wrapper tags around text the user really sent: drop the tag, keep the content
    static WRAP: Lazy<Regex> = Lazy::new(|| Regex::new(r"</?(pasted_content|scheduled-task|attachment|user_query)\b[^>]*>").unwrap());
    let out = TAGS.replace_all(s, "");
    let out = WRAP.replace_all(&out, "");
    ENV.replace_all(out.trim(), "").trim().to_string()
}

/// A title from the first meaningful line of text (skips markup-only lines).
pub fn title_from(text: &str, fallback: &str) -> String {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('<')).unwrap_or(fallback);
    crate::util::truncate_chars(line, 80)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn strips_wrapper_tags_keeps_content() {
        let t = clean_agent_text("<pasted_content id=\"12\">
build me a brain app
</pasted_content>");
        assert_eq!(t, "build me a brain app");
    }
    #[test]
    fn cwd_projects() {
        assert_eq!(project_from_cwd(r"C:\Users\HP\Desktop\Aether02").as_deref(), Some("Aether02"));
        assert_eq!(project_from_cwd(r"C:\Users\HP\Desktop"), None);
        assert_eq!(project_from_cwd(r"C:\Users\HP"), None);
        assert_eq!(project_from_cwd(r"C:\Users\HP\AppData\Local\Temp\x"), None);
    }
    #[test]
    fn strips_tags() {
        assert_eq!(clean_agent_text("<system-reminder>x\ny</system-reminder>hello"), "hello");
    }
}
