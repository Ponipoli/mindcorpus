//! Documents on disk: text/markdown, PDF, DOCX, HTML, source code (optional), images (metadata only).
use super::Parsed;
use anyhow::{bail, Result};
use std::io::Read;
use std::path::Path;

pub const TEXT_EXT: &[&str] = &["md", "markdown", "txt", "rst", "org", "tex", "csv", "log", "adoc", "textile"];
pub const CODE_EXT: &[&str] = &["rs", "ts", "tsx", "js", "jsx", "py", "go", "java", "kt", "swift", "c", "cpp", "h", "hpp", "cs", "rb", "php", "lua", "sql", "sh", "ps1", "toml", "yaml", "yml", "vue", "svelte", "dart", "gd"];
pub const IMAGE_EXT: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "heic", "bmp"];
/// Voice memos: kept as entries with their details until a transcription service fills in the words.
pub const AUDIO_EXT: &[&str] = &["m4a", "mp3", "wav"];

/// Directory names never descended into.
pub const SKIP_DIRS: &[&str] = &[
    "node_modules", ".git", "target", "dist", "build", ".next", ".venv", "venv", "__pycache__", ".cache", ".idea", ".vscode",
    ".gradle", "vendor", "bower_components", ".svn", ".hg", "$recycle.bin", "system volume information", ".tox", ".mypy_cache",
    "site-packages", ".cargo", ".rustup", ".npm", ".nuget", "obj", "bin", "coverage", ".turbo", ".parcel-cache",
];

/// Sensitive locations and files that are never read, whatever the user selects.
pub fn is_sensitive(path: &Path) -> bool {
    let p = path.to_string_lossy().to_lowercase().replace('\\', "/");
    const DIRS: &[&str] = &["/.ssh/", "/.gnupg/", "/.aws/", "/.azure/", "/.kube/", "/.docker/", "/appdata/local/google/chrome/user data/default/login data",
        "/microsoft/credentials/", "/microsoft/protect/", "/.password-store/", "/keepass", "/1password", "/bitwarden", "/.config/gcloud/"];
    if DIRS.iter().any(|d| p.contains(d)) {
        return true;
    }
    // Derive the file name from the normalized string, not the OS `Path` helpers: on Linux a
    // Windows-style path (e.g. from a conversation's cwd) has no separators for `Path`.
    let name = p.trim_end_matches('/').rsplit('/').next().unwrap_or("").to_string();
    const NAMES: &[&str] = &["id_rsa", "id_ed25519", "id_ecdsa", ".env", ".env.local", ".env.production", ".npmrc", ".pypirc", ".netrc", "credentials", "credentials.json", "login data", "cookies", "web data", "key4.db", "logins.json", "secrets.json", "secrets.yaml", ".git-credentials"];
    if NAMES.contains(&name.as_str()) || name.starts_with(".env.") {
        return true;
    }
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_string()).unwrap_or_default();
    matches!(ext.as_str(), "pem" | "key" | "p12" | "pfx" | "kdbx" | "keychain" | "gpg" | "asc" | "ovpn")
}

pub fn file_kind(path: &Path, index_code: bool) -> Option<&'static str> {
    let ext = path.extension()?.to_string_lossy().to_lowercase();
    let e = ext.as_str();
    if TEXT_EXT.contains(&e) || matches!(e, "pdf" | "docx" | "html" | "htm") {
        Some("document")
    } else if IMAGE_EXT.contains(&e) {
        Some("image")
    } else if AUDIO_EXT.contains(&e) {
        Some("voice_memo")
    } else if index_code && CODE_EXT.contains(&e) {
        Some("code")
    } else {
        None
    }
}

fn ms(t: std::io::Result<std::time::SystemTime>) -> Option<i64> {
    t.ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64)
}

pub fn extract_text(path: &Path) -> Result<String> {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "pdf" => {
            let bytes = std::fs::read(path)?;
            // pdf-extract can panic on malformed files; contain it.
            let r = std::panic::catch_unwind(|| pdf_extract::extract_text_from_mem(&bytes));
            match r {
                Ok(Ok(t)) => Ok(t),
                Ok(Err(e)) => bail!("pdf: {e}"),
                Err(_) => bail!("pdf parser crashed on this file"),
            }
        }
        "docx" => docx_text(path),
        "html" | "htm" => {
            let s = String::from_utf8_lossy(&std::fs::read(path)?).to_string();
            Ok(html_to_text(&s))
        }
        _ => {
            let bytes = std::fs::read(path)?;
            if bytes.iter().take(8000).filter(|b| **b == 0).count() > 0 {
                bail!("binary file");
            }
            Ok(String::from_utf8_lossy(&bytes).to_string())
        }
    }
}

pub fn html_to_text(s: &str) -> String {
    let re_script = regex::Regex::new(r"(?is)<(script|style|noscript)[^>]*>.*?</(script|style|noscript)>").unwrap();
    let re_tag = regex::Regex::new(r"(?s)<[^>]+>").unwrap();
    let s = re_script.replace_all(s, " ");
    let s = s.replace("</p>", "\n\n").replace("<br>", "\n").replace("</div>", "\n").replace("</h1>", "\n\n").replace("</h2>", "\n\n").replace("</li>", "\n");
    let s = re_tag.replace_all(&s, " ");
    let s = s.replace("&nbsp;", " ").replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'");
    let ws = regex::Regex::new(r"[ \t]+").unwrap();
    let nl = regex::Regex::new(r"\n\s*\n\s*\n+").unwrap();
    nl.replace_all(&ws.replace_all(&s, " "), "\n\n").trim().to_string()
}

fn docx_text(path: &Path) -> Result<String> {
    let mut z = zip::ZipArchive::new(std::fs::File::open(path)?)?;
    let mut xml = String::new();
    z.by_name("word/document.xml")?.read_to_string(&mut xml)?;
    let mut reader = quick_xml::Reader::from_str(&xml);
    let mut out = String::new();
    let mut in_text = false;
    loop {
        match reader.read_event() {
            Ok(quick_xml::events::Event::Start(e)) if e.name().as_ref() == "w:t" => in_text = true,
            Ok(quick_xml::events::Event::End(e)) => match e.name().as_ref() {
                "w:t" => in_text = false,
                "w:p" => out.push_str("\n\n"),
                _ => {}
            },
            Ok(quick_xml::events::Event::Text(t)) if in_text => out.push_str(t.as_ref()),
            Ok(quick_xml::events::Event::Eof) => break,
            Err(e) => bail!("docx xml: {e}"),
            _ => {}
        }
    }
    Ok(out)
}

/// Build a record from a file. `max_bytes` caps how much text is kept.
pub fn parse_file(path: &Path, kind: &str, max_bytes: usize) -> Result<Parsed> {
    let md = std::fs::metadata(path)?;
    let created = ms(md.created());
    let modified = ms(md.modified());
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let duration = if kind == "voice_memo" { audio_seconds(path, &ext) } else { None };
    let mut body = if kind == "image" {
        format!("Image file {name}") // OCR is not available yet; recorded as metadata only
    } else if kind == "voice_memo" {
        // Only the file's details: the words come later from a transcription service (never invented here).
        let len = duration.map(|s| format!("{}:{:02}", s as u64 / 60, s as u64 % 60)).unwrap_or_else(|| "length unknown".into());
        let size = if md.len() < 1_048_576 { format!("{} KB", md.len().div_ceil(1024)) } else { format!("{:.1} MB", md.len() as f64 / 1_048_576.0) };
        format!("Voice memo {name} ({}, {len}, {size}). Not transcribed yet.", ext.to_uppercase())
    } else {
        extract_text(path)?
    };
    if body.len() > max_bytes {
        let mut cut = max_bytes;
        while !body.is_char_boundary(cut) { cut -= 1; }
        body.truncate(cut);
    }
    let title = if kind == "document" && (name.ends_with(".md") || name.ends_with(".markdown")) {
        body.lines().find(|l| l.starts_with("# ")).map(|l| l[2..].trim().to_string()).unwrap_or(name.clone())
    } else {
        name.clone()
    };
    let norm = path.to_string_lossy().to_lowercase().replace('/', "\\");
    Ok(Parsed {
        uid: format!("file:{norm}"),
        kind: kind.into(),
        title,
        path: Some(path.to_string_lossy().to_string()),
        created_at: created.or(modified),
        updated_at: modified,
        body,
        meta: if kind == "voice_memo" {
            serde_json::json!({"size": md.len(), "ext": ext, "type": "voice_memo", "transcription_pending": true, "duration_s": duration})
        } else {
            serde_json::json!({"size": md.len(), "ext": path.extension().map(|e| e.to_string_lossy().to_string())})
        },
        ..Default::default()
    })
}

/// Length of a recording, read from the file header only (WAV: RIFF chunks; M4A: the mvhd box). MP3 is
/// left unknown (it needs frame scanning); a transcription service can fill it in later.
pub fn audio_seconds(path: &Path, ext: &str) -> Option<f64> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut head = vec![0u8; 1 << 20];
    let n = f.read(&mut head).ok()?;
    let b = &head[..n];
    let u32le = |i: usize| b.get(i..i + 4).map(|x| u32::from_le_bytes(x.try_into().unwrap()));
    let u32be = |i: usize| b.get(i..i + 4).map(|x| u32::from_be_bytes(x.try_into().unwrap()));
    match ext {
        "wav" => {
            if b.get(0..4)? != b"RIFF" || b.get(8..12)? != b"WAVE" {
                return None;
            }
            let (mut i, mut byte_rate) = (12usize, 0u32);
            while i + 8 <= b.len() {
                let id = &b[i..i + 4];
                let size = u32le(i + 4)? as usize;
                if id == b"fmt " {
                    byte_rate = u32le(i + 16)?;
                } else if id == b"data" {
                    let total = std::fs::metadata(path).ok()?.len() as usize;
                    let data = size.min(total.saturating_sub(i + 8));
                    return (byte_rate > 0).then(|| data as f64 / byte_rate as f64);
                }
                i += 8 + size + (size & 1);
            }
            None
        }
        "m4a" => {
            // walk top-level boxes to moov, then find mvhd inside it
            let total = std::fs::metadata(path).ok()?.len();
            let mut pos = 0u64;
            use std::io::{Seek, SeekFrom};
            let mut hdr = [0u8; 8];
            while pos + 8 <= total {
                f.seek(SeekFrom::Start(pos)).ok()?;
                f.read_exact(&mut hdr).ok()?;
                let size = u32::from_be_bytes(hdr[0..4].try_into().unwrap()) as u64;
                if &hdr[4..8] == b"moov" {
                    let len = (size.min(8 << 20)) as usize;
                    let mut moov = vec![0u8; len];
                    f.seek(SeekFrom::Start(pos)).ok()?;
                    f.read_exact(&mut moov).ok()?;
                    let at = moov.windows(4).position(|w| w == b"mvhd")?;
                    let v = moov.get(at + 4)?;
                    let get = |i: usize, w: usize| moov.get(i..i + w).map(|x| x.iter().fold(0u64, |a, c| (a << 8) | *c as u64));
                    let (scale, dur) = if *v == 1 { (get(at + 24, 4)?, get(at + 28, 8)?) } else { (get(at + 16, 4)?, get(at + 20, 4)?) };
                    return (scale > 0).then(|| dur as f64 / scale as f64);
                }
                if size < 8 {
                    return None;
                }
                pos += size;
            }
            None
        }
        "mp3" => {
            // skip an ID3v2 tag, then read the first MPEG audio frame header
            let mut i = if b.get(0..3)? == b"ID3" { 10 + b[6..10].iter().fold(0usize, |a, c| (a << 7) | (*c as usize & 0x7f)) } else { 0 };
            while i + 4 <= b.len() && !(b[i] == 0xFF && b[i + 1] & 0xE0 == 0xE0) {
                i += 1;
            }
            let h = u32be(i)?;
            let ver = (h >> 19) & 3; // 3 = MPEG-1, 2 = MPEG-2, 0 = MPEG-2.5
            if (h >> 17) & 3 != 1 || ver == 1 {
                return None; // not Layer III
            }
            const V1: [u32; 15] = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320];
            const V2: [u32; 15] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
            let kbps = *(if ver == 3 { &V1[..] } else { &V2[..] }).get(((h >> 12) & 15) as usize)?;
            let sr = [44100u32, 48000, 32000].get(((h >> 10) & 3) as usize)? >> if ver == 3 { 0 } else if ver == 2 { 1 } else { 2 };
            let spf = if ver == 3 { 1152.0 } else { 576.0 };
            // a Xing/Info header (variable bit rate) gives the frame count
            let tag = b.get(i..(i + 200).min(b.len()))?.windows(4).position(|w| w == b"Xing" || w == b"Info");
            if let Some(t) = tag {
                let at = i + t;
                if u32be(at + 4)? & 1 == 1 {
                    return Some(u32be(at + 8)? as f64 * spf / sr as f64);
                }
            }
            let total = std::fs::metadata(path).ok()?.len() as f64;
            (kbps > 0).then(|| (total - i as f64) * 8.0 / (kbps as f64 * 1000.0))
        }
        _ => None,
    }
}

/// Project folder heuristic: the first directory under the source root that looks like a project.
pub fn project_for(path: &Path, root: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let first = rel.components().next()?;
    let dir = root.join(first.as_os_str());
    if !dir.is_dir() {
        return root.file_name().map(|n| n.to_string_lossy().to_string()).filter(|_| looks_like_project(root));
    }
    if looks_like_project(&dir) {
        return Some(first.as_os_str().to_string_lossy().to_string());
    }
    None
}

pub fn looks_like_project(dir: &Path) -> bool {
    ["package.json", "Cargo.toml", "pyproject.toml", "requirements.txt", "go.mod", ".git", "README.md", "readme.md", "pom.xml", "build.gradle", "CLAUDE.md", "AGENTS.md", "index.html"]
        .iter()
        .any(|m| dir.join(m).exists())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sensitive_paths_blocked() {
        assert!(is_sensitive(Path::new(r"C:\Users\x\.ssh\config")));
        assert!(is_sensitive(Path::new(r"C:\proj\.env")));
        assert!(is_sensitive(Path::new(r"C:\proj\server.pem")));
        assert!(!is_sensitive(Path::new(r"C:\proj\README.md")));
    }
    #[test]
    fn reads_markdown_and_html() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("plan.md");
        std::fs::write(&p, "# Launch plan\n\nShip in March.").unwrap();
        let r = parse_file(&p, "document", 1 << 20).unwrap();
        assert_eq!(r.title, "Launch plan");
        assert!(html_to_text("<p>a<script>x</script></p><p>b &amp; c</p>").contains("b & c"));
    }
    #[test]
    fn voice_memo_stub() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("idea.wav");
        // 2 s of 8 kHz mono 16-bit silence
        let data = vec![0u8; 32000];
        let mut w = b"RIFF".to_vec();
        w.extend((36 + data.len() as u32).to_le_bytes());
        w.extend(b"WAVEfmt ");
        w.extend(16u32.to_le_bytes());
        w.extend(1u16.to_le_bytes());
        w.extend(1u16.to_le_bytes());
        w.extend(8000u32.to_le_bytes());
        w.extend(16000u32.to_le_bytes());
        w.extend(2u16.to_le_bytes());
        w.extend(16u16.to_le_bytes());
        w.extend(b"data");
        w.extend((data.len() as u32).to_le_bytes());
        w.extend(&data);
        std::fs::write(&p, &w).unwrap();
        assert_eq!(file_kind(&p, false), Some("voice_memo"));
        let r = parse_file(&p, "voice_memo", 1 << 20).unwrap();
        assert_eq!(r.kind, "voice_memo");
        assert_eq!(r.meta["transcription_pending"], true);
        assert_eq!(r.meta["duration_s"], 2.0);
        assert!(r.body.contains("0:02") && r.body.contains("Not transcribed yet"));
    }
    #[test]
    fn project_detection() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("MeetBot/src")).unwrap();
        std::fs::write(d.path().join("MeetBot/package.json"), "{}").unwrap();
        std::fs::write(d.path().join("MeetBot/src/notes.md"), "x").unwrap();
        assert_eq!(project_for(&d.path().join("MeetBot/src/notes.md"), d.path()).as_deref(), Some("MeetBot"));
    }
}
