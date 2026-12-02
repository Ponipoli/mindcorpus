//! Small shared helpers: time, hashing, name normalization, chunking, vectors.
use once_cell::sync::Lazy;
use regex::Regex;

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub fn hash_str(s: &str) -> String {
    blake3::hash(s.as_bytes()).to_hex()[..32].to_string()
}

pub fn hash_bytes(b: &[u8]) -> String {
    blake3::hash(b).to_hex()[..32].to_string()
}

/// Parse an RFC3339 / ISO timestamp into ms. Returns None rather than guessing.
pub fn parse_ts(s: &str) -> Option<i64> {
    if let Ok(d) = chrono::DateTime::parse_from_rfc3339(s) {
        return Some(d.timestamp_millis());
    }
    if let Ok(d) = chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%.f") {
        return Some(d.and_utc().timestamp_millis());
    }
    if let Ok(d) = chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S%.f") {
        return Some(d.and_utc().timestamp_millis());
    }
    None
}

/// Seconds (float, as in ChatGPT exports) to ms.
pub fn secs_to_ms(v: f64) -> Option<i64> {
    if v.is_finite() && v > 0.0 { Some((v * 1000.0) as i64) } else { None }
}

static NON_ALNUM: Lazy<Regex> = Lazy::new(|| Regex::new(r"[^a-z0-9]+").unwrap());
static VERSION_SUFFIX: Lazy<Regex> = Lazy::new(|| Regex::new(r"(v?\d+)$").unwrap());

/// Normalize a name for entity resolution: "Aether V2", "aether-02", "Aether02" -> "aether".
pub fn norm_name(s: &str) -> String {
    let lower = s.to_lowercase();
    let mut n = NON_ALNUM.replace_all(&lower, "").to_string();
    // strip a trailing version marker but never strip a name down to nothing
    let stripped = VERSION_SUFFIX.replace(&n, "").to_string();
    if stripped.len() >= 4 {
        n = stripped;
    }
    for suffix in ["app", "project"] {
        if n.len() > suffix.len() + 3 && n.ends_with(suffix) {
            n.truncate(n.len() - suffix.len());
        }
    }
    n
}

/// Plain normalization (no version stripping) for topics/entities.
pub fn norm_plain(s: &str) -> String {
    NON_ALNUM.replace_all(&s.to_lowercase(), " ").trim().to_string()
}

pub fn word_count(s: &str) -> usize {
    s.split_whitespace().count()
}

pub fn truncate_chars(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_string();
    }
    let mut out: String = s.chars().take(n).collect();
    out.push('…');
    out
}

/// Split text into chunks of roughly `target` chars on paragraph / sentence boundaries.
pub fn chunk_text(text: &str, target: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for para in text.split("\n\n") {
        let para = para.trim();
        if para.is_empty() {
            continue;
        }
        if cur.len() + para.len() + 2 > target && !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
        if para.len() > target {
            // hard-split long paragraphs on sentence-ish boundaries
            let mut piece = String::new();
            for sent in para.split_inclusive(['.', '!', '?', '\n']) {
                if piece.len() + sent.len() > target && !piece.is_empty() {
                    out.push(std::mem::take(&mut piece));
                }
                if sent.len() > target {
                    let chars: Vec<char> = sent.chars().collect();
                    for c in chars.chunks(target) {
                        out.push(c.iter().collect());
                    }
                } else {
                    piece.push_str(sent);
                }
            }
            if !piece.is_empty() {
                cur = piece;
            }
        } else {
            if !cur.is_empty() {
                cur.push_str("\n\n");
            }
            cur.push_str(para);
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur);
    }
    out
}

pub fn vec_to_blob(v: &[f32]) -> Vec<u8> {
    let mut b = Vec::with_capacity(v.len() * 4);
    for x in v {
        b.extend_from_slice(&x.to_le_bytes());
    }
    b
}

pub fn blob_to_vec(b: &[u8]) -> Vec<f32> {
    b.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

pub fn normalize(v: &mut [f32]) {
    let n: f32 = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if n > 0.0 {
        for x in v.iter_mut() {
            *x /= n;
        }
    }
}

pub fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// Stopwords for heuristic keyword extraction.
pub static STOPWORDS: Lazy<std::collections::HashSet<&'static str>> = Lazy::new(|| {
    "a about above after again against all also am an and any are as at be because been before being below between both but by can could did do does doing done down during each else even every few for from further get got had has have having he her here hers him his how i if in into is it its itself just let like make me might more most must my myself need no nor not now of off on once one only or other our ours out over own please really same see she should so some such sure than that the their them then there these they thing things this those through to too try under until up us use used using very want was way we well were what when where which while who whom why will with would yes yet you your yours ok okay going gonna want wanna lets also file files code run make sure new add added check still work works working need needs think know right look good just thing time first next actually something anything everything would could should".split_whitespace().collect()
});

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn norm_merges_versions() {
        assert_eq!(norm_name("Aether02"), "aether");
        assert_eq!(norm_name("Aether V2"), "aether");
        assert_eq!(norm_name("aether"), "aether");
        assert_eq!(norm_name("BTC"), "btc");
        assert_eq!(norm_name("AI Meeting Assistant"), "aimeetingassistant");
        assert_eq!(norm_name("Web3"), "web3"); // too short to strip
    }
    #[test]
    fn chunks_cover_text() {
        let t = "para one.\n\npara two is here.\n\n".repeat(200);
        let c = chunk_text(&t, 500);
        assert!(c.len() > 5);
        assert!(c.iter().all(|x| x.len() <= 520));
    }
    #[test]
    fn ts_parsing_never_guesses() {
        assert!(parse_ts("2026-09-03T23:34:56.494Z").is_some());
        assert!(parse_ts("not a date").is_none());
    }
}
