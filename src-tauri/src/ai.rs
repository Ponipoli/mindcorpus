//! Model providers. The AI is whatever API key the user provides (Anthropic, OpenAI, Gemini,
//! OpenRouter, Groq, xAI, DeepSeek, Mistral or any OpenAI-compatible URL). Keys live in the OS
//! credential store; every request that leaves the app is logged.
use crate::db::Db;
use anyhow::{anyhow, bail, Result};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const KEYRING_SERVICE: &str = "mindcorpus";
pub const PROVIDERS: &[&str] = &["anthropic", "openai", "gemini", "openrouter", "groq", "xai", "deepseek", "mistral", "openai_compat"];

pub fn provider_label(p: &str) -> &'static str {
    match p {
        "anthropic" => "Anthropic",
        "openai" => "OpenAI",
        "gemini" => "Google Gemini",
        "openrouter" => "OpenRouter",
        "groq" => "Groq",
        "xai" => "xAI",
        "deepseek" => "DeepSeek",
        "mistral" => "Mistral",
        "openai_compat" => "Custom (OpenAI-compatible)",
        _ => "None",
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// "" until the user adds an API key.
    pub chat_provider: String,
    pub chat_model: String,
    /// Background extraction always uses the chat provider; this is only its (usually cheaper) model.
    pub process_provider: String,
    pub process_model: String,
    pub embed_model: String,
    pub compat_url: String,
    pub ai_processing: bool,
    /// Background extraction sends every item to the provider, so it stays off until the user turns it on.
    pub allow_cloud_processing: bool,
    pub index_code: bool,
    pub max_file_mb: u64,
    pub excludes: Vec<String>,
    pub agent_enabled: bool,
    pub agent_interval_min: u64,
    pub agent_auto_apply: bool,
    pub capture_shortcut: String,
    /// "low" | "balanced": how hard background work may push the machine.
    pub power_mode: String,
    /// Other AI apps on this computer (Claude Code, Codex, Cursor, Antigravity) may read the brain through MCP.
    /// Off until the user connects one in Settings.
    pub share_with_local_ais: bool,
    /// AI apps may trigger a manual backup (run_backup). Off until enabled in Settings.
    pub ai_backups_enabled: bool,
    /// Daily OpenTimestamps date proofs (sends only hashes). Off until enabled in Settings.
    pub timestamps_enabled: bool,
    /// Browser extension may send captured chats to /api/ingest. Off until enabled in Settings.
    pub capture_enabled: bool,
    /// dark | light | warm | cool | sepia | contrast
    pub theme: String,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            chat_provider: String::new(),
            chat_model: String::new(),
            process_provider: String::new(),
            process_model: String::new(),
            embed_model: crate::embed::MODEL.into(),
            compat_url: String::new(),
            ai_processing: true,
            allow_cloud_processing: false,
            index_code: false,
            max_file_mb: 20,
            excludes: vec![],
            agent_enabled: true,
            agent_interval_min: 30,
            agent_auto_apply: true,
            capture_shortcut: "CommandOrControl+Shift+Space".into(),
            power_mode: "low".into(),
            share_with_local_ais: false,
            ai_backups_enabled: false,
            timestamps_enabled: false,
            capture_enabled: false,
            theme: "dark".into(),
        }
    }
}

impl Config {
    pub fn load(db: &Db) -> Config {
        let c: Config = db.get_setting("config").and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        c.normalized()
    }
    pub fn save(&self, db: &Db) -> Result<()> {
        db.set_setting("config", &serde_json::to_string(&self.clone().normalized())?)
    }
    /// Old configs pointed at Ollama; that is gone. Processing follows the chat provider.
    pub fn normalized(mut self) -> Config {
        if !PROVIDERS.contains(&self.chat_provider.as_str()) {
            self.chat_provider.clear();
            self.chat_model.clear();
        }
        if self.process_provider != self.chat_provider {
            self.process_provider = self.chat_provider.clone();
            self.process_model.clear();
        }
        if self.process_model.is_empty() {
            self.process_model = self.chat_model.clone();
        }
        self.embed_model = crate::embed::MODEL.into();
        if self.power_mode != "balanced" {
            self.power_mode = "low".into();
        }
        crate::embed::set_power_mode(&self.power_mode);
        self
    }
    pub fn ai_ready(&self) -> bool {
        !self.chat_provider.is_empty() && !self.chat_model.is_empty()
    }
}

pub fn is_external(provider: &str, cfg: &Config) -> bool {
    match provider {
        "openai_compat" => !(cfg.compat_url.contains("127.0.0.1") || cfg.compat_url.contains("localhost")),
        "" => false,
        _ => true,
    }
}

pub fn base_url(provider: &str, cfg: &Config) -> Option<String> {
    let u = match provider {
        "openai" => "https://api.openai.com/v1",
        "openrouter" => "https://openrouter.ai/api/v1",
        "groq" => "https://api.groq.com/openai/v1",
        "xai" => "https://api.x.ai/v1",
        "deepseek" => "https://api.deepseek.com/v1",
        "mistral" => "https://api.mistral.ai/v1",
        "openai_compat" => return Some(cfg.compat_url.trim_end_matches('/').to_string()).filter(|s| !s.is_empty()),
        _ => return None,
    };
    Some(u.to_string())
}

/// Which providers a key could belong to, most likely first (from each vendor's key prefix).
pub fn guess_providers(key: &str) -> Vec<&'static str> {
    let k = key.trim();
    if k.starts_with("sk-ant-") {
        vec!["anthropic"]
    } else if k.starts_with("sk-or-") {
        vec!["openrouter"]
    } else if k.starts_with("gsk_") {
        vec!["groq"]
    } else if k.starts_with("xai-") {
        vec!["xai"]
    } else if k.starts_with("AIza") {
        vec!["gemini"]
    } else if k.starts_with("sk-") {
        vec!["openai", "deepseek"]
    } else {
        vec!["mistral", "openai", "deepseek", "gemini"]
    }
}

/// Model ids a provider offers to this key, newest first. Fails if the key is rejected.
pub async fn list_models(provider: &str, key: &str, cfg: &Config) -> Result<Vec<String>> {
    let http = client();
    let resp = match provider {
        "anthropic" => http.get("https://api.anthropic.com/v1/models?limit=100").header("x-api-key", key).header("anthropic-version", "2023-06-01").send().await?,
        "gemini" => http.get("https://generativelanguage.googleapis.com/v1beta/models?pageSize=200").header("x-goog-api-key", key).send().await?,
        p => {
            let base = base_url(p, cfg).ok_or_else(|| anyhow!("set the server URL first"))?;
            let mut r = http.get(format!("{base}/models"));
            if !key.is_empty() {
                r = r.bearer_auth(key);
            }
            r.send().await?
        }
    };
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        bail!("{} rejected the key ({status}): {}", provider_label(provider), crate::util::truncate_chars(&body, 200));
    }
    let v: Value = resp.json().await?;
    let mut out: Vec<(String, i64)> = match provider {
        "gemini" => v
            .get("models")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|m| m.get("supportedGenerationMethods").and_then(Value::as_array).map(|a| a.iter().any(|x| x == "generateContent")).unwrap_or(false))
            .filter_map(|m| m.get("name").and_then(Value::as_str).map(|n| (n.trim_start_matches("models/").to_string(), 0)))
            .collect(),
        _ => v
            .get("data")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|m| {
                let id = m.get("id").and_then(Value::as_str)?.to_string();
                let created = m.get("created").and_then(Value::as_i64).unwrap_or(0);
                Some((id, created))
            })
            .collect(),
    };
    if provider == "gemini" {
        out.sort_by(|a, b| b.0.cmp(&a.0));
    } else if out.iter().any(|m| m.1 > 0) {
        out.sort_by(|a, b| b.1.cmp(&a.1));
    }
    let skip = ["embed", "whisper", "tts", "audio", "realtime", "image", "dall-e", "moderation", "transcribe", "search", "vision", "guard", "babbage", "davinci", "computer-use", "aqa", "imagen", "veo", "learnlm", "ocr"];
    Ok(out.into_iter().map(|m| m.0).filter(|id| !skip.iter().any(|s| id.to_lowercase().contains(s))).collect())
}

/// Defaults from what the key can use: the provider's cheapest current model, for both chat and
/// extraction (for Anthropic: the newest Haiku). The user can pick a bigger model in Settings.
pub fn pick_models(provider: &str, models: &[String]) -> (String, String) {
    // `models` is newest first, so the first match is the newest model of the cheapest tier.
    let find = |pats: &[&str], avoid: &[&str]| -> Option<String> {
        for p in pats {
            if let Some(m) = models.iter().find(|m| m.contains(p) && !avoid.iter().any(|a| m.contains(a))) {
                return Some(m.clone());
            }
        }
        None
    };
    let cheapest = match provider {
        "anthropic" => find(&["haiku"], &[]),
        "openai" => find(&["gpt-5-nano", "gpt-5-mini", "gpt-4.1-nano", "gpt-4.1-mini", "gpt-4o-mini", "nano", "mini"], &["realtime", "audio", "search"]),
        "gemini" => find(&["flash-lite"], &["preview", "exp"]).or_else(|| find(&["flash-lite", "flash"], &[])),
        "openrouter" => find(&["anthropic/claude-haiku", "openai/gpt-5-nano", "google/gemini-2.5-flash-lite", "mini", "flash"], &[":free"]),
        "groq" => find(&["8b-instant", "8b", "20b"], &[]),
        "xai" => find(&["mini", "fast"], &[]),
        "deepseek" => find(&["deepseek-chat"], &[]),
        "mistral" => find(&["ministral-3b", "ministral-8b", "mistral-small-latest", "small"], &[]),
        _ => None,
    };
    let m = cheapest.or_else(|| models.first().cloned()).unwrap_or_default();
    (m.clone(), m)
}

// ---------- keys ----------
pub fn set_key(provider: &str, key: &str) -> Result<()> {
    let e = keyring::Entry::new(KEYRING_SERVICE, provider)?;
    if key.is_empty() {
        let _ = e.delete_credential();
    } else {
        e.set_password(key)?;
    }
    Ok(())
}
pub fn get_key(provider: &str) -> Option<String> {
    keyring::Entry::new(KEYRING_SERVICE, provider).ok()?.get_password().ok().filter(|s| !s.is_empty())
}

pub fn client() -> reqwest::Client {
    reqwest::Client::builder().connect_timeout(std::time::Duration::from_secs(10)).timeout(std::time::Duration::from_secs(600)).build().unwrap()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMsg {
    pub role: String,
    pub content: String,
}

pub fn log_request(db: &Db, cfg: &Config, provider: &str, model: &str, purpose: &str, chars: usize, record_ids: &[i64]) {
    let ext = is_external(provider, cfg);
    let _ = db.write(|c| {
        c.execute(
            "INSERT INTO provider_log(ts,provider,model,purpose,chars_sent,record_ids,external) VALUES(?1,?2,?3,?4,?5,?6,?7)",
            rusqlite::params![crate::util::now_ms(), provider, model, purpose, chars as i64, serde_json::to_string(record_ids)?, ext as i64],
        )?;
        Ok(())
    });
}

/// Stream a chat completion. `on_token` receives text deltas. Returns the full text.
pub async fn chat_stream(
    cfg: &Config,
    provider: &str,
    model: &str,
    system: &str,
    msgs: &[ChatMsg],
    json_mode: bool,
    mut on_token: impl FnMut(&str),
) -> Result<String> {
    let http = client();
    let mut full = String::new();
    match provider {
        "" => bail!("No AI connected yet. Add your API key in Settings → AI."),
        "openai" | "openrouter" | "groq" | "xai" | "deepseek" | "mistral" | "openai_compat" => {
            let url = base_url(provider, cfg).ok_or_else(|| anyhow!("No server URL set for the custom provider (Settings → AI)"))?;
            let key = get_key(provider).unwrap_or_default();
            if key.is_empty() && provider != "openai_compat" {
                bail!("No {} API key saved (Settings → AI)", provider_label(provider));
            }
            let mut all = vec![json!({"role":"system","content":system})];
            all.extend(msgs.iter().map(|m| json!({"role": m.role, "content": m.content})));
            let mut body = json!({"model": model, "messages": all, "stream": true});
            if json_mode {
                body["response_format"] = json!({"type":"json_object"});
            }
            let mut req = http.post(format!("{url}/chat/completions")).json(&body);
            if !key.is_empty() {
                req = req.bearer_auth(key);
            }
            let resp = req.send().await?;
            if !resp.status().is_success() {
                bail!("{provider} {}: {}", resp.status(), resp.text().await.unwrap_or_default());
            }
            sse(resp, |v| v.pointer("/choices/0/delta/content").and_then(Value::as_str).map(String::from), &mut full, &mut on_token).await?;
        }
        "anthropic" => {
            let key = get_key("anthropic").ok_or_else(|| anyhow!("No Anthropic API key set (Settings → AI)"))?;
            let body = json!({"model": model, "max_tokens": 4096, "system": system, "stream": true,
                "messages": msgs.iter().map(|m| json!({"role": m.role, "content": m.content})).collect::<Vec<_>>()});
            let resp = http
                .post("https://api.anthropic.com/v1/messages")
                .header("x-api-key", key)
                .header("anthropic-version", "2023-06-01")
                .json(&body)
                .send()
                .await?;
            if !resp.status().is_success() {
                bail!("Anthropic {}: {}", resp.status(), resp.text().await.unwrap_or_default());
            }
            sse(resp, |v| {
                if v.get("type").and_then(Value::as_str) == Some("content_block_delta") {
                    v.pointer("/delta/text").and_then(Value::as_str).map(String::from)
                } else {
                    None
                }
            }, &mut full, &mut on_token)
            .await?;
        }
        "gemini" => {
            let key = get_key("gemini").ok_or_else(|| anyhow!("No Gemini API key set (Settings → AI)"))?;
            let contents: Vec<Value> = msgs
                .iter()
                .map(|m| json!({"role": if m.role == "assistant" {"model"} else {"user"}, "parts": [{"text": m.content}]}))
                .collect();
            let mut body = json!({"systemInstruction": {"parts": [{"text": system}]}, "contents": contents});
            if json_mode {
                body["generationConfig"] = json!({"responseMimeType": "application/json"});
            }
            let resp = http
                .post(format!("https://generativelanguage.googleapis.com/v1beta/models/{model}:streamGenerateContent?alt=sse"))
                .header("x-goog-api-key", key)
                .json(&body)
                .send()
                .await?;
            if !resp.status().is_success() {
                bail!("Gemini {}: {}", resp.status(), resp.text().await.unwrap_or_default());
            }
            sse(resp, |v| v.pointer("/candidates/0/content/parts/0/text").and_then(Value::as_str).map(String::from), &mut full, &mut on_token).await?;
        }
        other => bail!("unknown provider {other}"),
    }
    Ok(full)
}

async fn sse(
    resp: reqwest::Response,
    extract: impl Fn(&Value) -> Option<String>,
    full: &mut String,
    on_token: &mut impl FnMut(&str),
) -> Result<()> {
    let mut stream = resp.bytes_stream();
    let mut buf = Vec::new();
    while let Some(chunk) = stream.next().await {
        buf.extend_from_slice(&chunk?);
        while let Some(pos) = buf.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = buf.drain(..=pos).collect();
            let line = String::from_utf8_lossy(&line);
            let line = line.trim();
            if let Some(data) = line.strip_prefix("data:") {
                let data = data.trim();
                if data == "[DONE]" {
                    return Ok(());
                }
                if let Ok(v) = serde_json::from_str::<Value>(data) {
                    if let Some(err) = v.get("error") {
                        bail!("provider error: {err}");
                    }
                    if let Some(t) = extract(&v) {
                        full.push_str(&t);
                        on_token(&t);
                    }
                }
            }
        }
    }
    Ok(())
}

pub async fn complete(cfg: &Config, provider: &str, model: &str, system: &str, user: &str, json_mode: bool) -> Result<String> {
    chat_stream(cfg, provider, model, system, &[ChatMsg { role: "user".into(), content: user.into() }], json_mode, |_| {}).await
}

/// Pull the first JSON object out of a model reply (tolerates prose or code fences around it).
pub fn extract_json(s: &str) -> Option<Value> {
    if let Ok(v) = serde_json::from_str::<Value>(s.trim()) {
        return Some(v);
    }
    let start = s.find('{')?;
    let end = s.rfind('}')?;
    serde_json::from_str(&s[start..=end]).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detects_provider_from_key_prefix() {
        assert_eq!(guess_providers("sk-ant-api03-xyz"), vec!["anthropic"]);
        assert_eq!(guess_providers("sk-or-v1-abc"), vec!["openrouter"]);
        assert_eq!(guess_providers("gsk_abc"), vec!["groq"]);
        assert_eq!(guess_providers("xai-abc"), vec!["xai"]);
        assert_eq!(guess_providers("AIzaSyabc"), vec!["gemini"]);
        assert_eq!(guess_providers("sk-proj-abc"), vec!["openai", "deepseek"]);
        assert_eq!(guess_providers("  sk-ant-x  "), vec!["anthropic"]);
    }
    #[test]
    fn picks_the_cheapest_model() {
        let m: Vec<String> = ["claude-opus-5-5", "claude-sonnet-5-5", "claude-haiku-5-5", "claude-haiku-4-5"].iter().map(|s| s.to_string()).collect();
        assert_eq!(pick_models("anthropic", &m), ("claude-haiku-5-5".into(), "claude-haiku-5-5".into()));
        let o: Vec<String> = ["gpt-5", "gpt-5-mini", "gpt-5-nano", "gpt-4o"].iter().map(|s| s.to_string()).collect();
        assert_eq!(pick_models("openai", &o).0, "gpt-5-nano");
        let g: Vec<String> = ["gemini-2.5-pro", "gemini-2.5-flash-lite", "gemini-2.5-flash"].iter().map(|s| s.to_string()).collect();
        assert_eq!(pick_models("gemini", &g).0, "gemini-2.5-flash-lite");
        let x: Vec<String> = vec!["some-model".into()];
        assert_eq!(pick_models("openai_compat", &x), ("some-model".into(), "some-model".into()));
    }
    #[test]
    fn old_ollama_config_is_cleared() {
        let c = Config { chat_provider: "ollama".into(), chat_model: "llama3.1:8b".into(), process_provider: "ollama".into(), ..Default::default() }.normalized();
        assert_eq!(c.chat_provider, "");
        assert!(!c.ai_ready());
        assert_eq!(c.process_provider, "");
    }
}
