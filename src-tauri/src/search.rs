//! Retrieval: in-memory vector index over chunk embeddings, FTS5/BM25, and hybrid fusion (RRF).
use crate::db::Db;
use crate::util::{blob_to_vec, dot, STOPWORDS};
use anyhow::Result;
use parking_lot::RwLock;
use rusqlite::params_from_iter;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub struct VectorIndex {
    pub dim: usize,
    pub ids: Vec<(i64, i64)>, // (chunk_id, record_id)
    pub data: Vec<f32>,
}

impl VectorIndex {
    pub fn load(db: &Db) -> Result<VectorIndex> {
        db.read(|c| {
            let mut idx = VectorIndex::default();
            let mut st = c.prepare("SELECT c.id, c.record_id, c.embedding FROM chunks c JOIN records r ON r.id=c.record_id WHERE c.embedding IS NOT NULL AND r.deleted=0")?;
            let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, Vec<u8>>(2)?)))?;
            for row in rows.flatten() {
                let v = blob_to_vec(&row.2);
                if idx.dim == 0 {
                    idx.dim = v.len();
                }
                if v.len() != idx.dim {
                    continue;
                }
                idx.ids.push((row.0, row.1));
                idx.data.extend_from_slice(&v);
            }
            Ok(idx)
        })
    }
    pub fn add(&mut self, chunk_id: i64, record_id: i64, v: &[f32]) {
        if self.dim == 0 {
            self.dim = v.len();
        }
        if v.len() != self.dim {
            return;
        }
        self.ids.push((chunk_id, record_id));
        self.data.extend_from_slice(v);
    }
    pub fn remove_record(&mut self, record_id: i64) {
        if !self.ids.iter().any(|x| x.1 == record_id) {
            return;
        }
        let dim = self.dim;
        let mut ids = Vec::with_capacity(self.ids.len());
        let mut data = Vec::with_capacity(self.data.len());
        for (i, id) in self.ids.iter().enumerate() {
            if id.1 != record_id {
                ids.push(*id);
                data.extend_from_slice(&self.data[i * dim..(i + 1) * dim]);
            }
        }
        self.ids = ids;
        self.data = data;
    }
    pub fn len(&self) -> usize {
        self.ids.len()
    }
    /// Brute-force cosine (vectors are normalized). ~30 ms per 100k × 768 on one core.
    pub fn search(&self, q: &[f32], k: usize, allow: Option<&HashSet<i64>>) -> Vec<(i64, i64, f32)> {
        if self.dim == 0 || q.len() != self.dim {
            return vec![];
        }
        let mut scored: Vec<(usize, f32)> = Vec::with_capacity(self.ids.len());
        for (i, (_, rid)) in self.ids.iter().enumerate() {
            if let Some(a) = allow {
                if !a.contains(rid) {
                    continue;
                }
            }
            scored.push((i, dot(q, &self.data[i * self.dim..(i + 1) * self.dim])));
        }
        let k = k.min(scored.len());
        if k == 0 {
            return vec![];
        }
        scored.select_nth_unstable_by(k - 1, |a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        scored.truncate(k);
        scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        scored.into_iter().map(|(i, s)| (self.ids[i].0, self.ids[i].1, s)).collect()
    }
}

pub type SharedIndex = std::sync::Arc<RwLock<VectorIndex>>;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Filters {
    pub kinds: Vec<String>,
    pub sources: Vec<String>,
    pub project_id: Option<i64>,
    pub from: Option<i64>,
    pub to: Option<i64>,
    pub entity_id: Option<i64>,
}

impl Filters {
    pub fn is_empty(&self) -> bool {
        self.kinds.is_empty() && self.sources.is_empty() && self.project_id.is_none() && self.from.is_none() && self.to.is_none() && self.entity_id.is_none()
    }
    /// SQL WHERE fragment over alias `r` plus parameters.
    pub fn sql(&self) -> (String, Vec<rusqlite::types::Value>) {
        use rusqlite::types::Value as V;
        let mut w = vec!["r.deleted=0".to_string()];
        let mut p: Vec<V> = vec![];
        if !self.kinds.is_empty() {
            w.push(format!("r.kind IN ({})", vec!["?"; self.kinds.len()].join(",")));
            p.extend(self.kinds.iter().map(|k| V::Text(k.clone())));
        }
        if !self.sources.is_empty() {
            w.push(format!("r.source_kind IN ({})", vec!["?"; self.sources.len()].join(",")));
            p.extend(self.sources.iter().map(|k| V::Text(k.clone())));
        }
        if let Some(pid) = self.project_id {
            w.push("r.project_id=?".into());
            p.push(V::Integer(pid));
        }
        if let Some(f) = self.from {
            w.push("COALESCE(r.created_at, r.updated_at) >= ?".into());
            p.push(V::Integer(f));
        }
        if let Some(t) = self.to {
            w.push("COALESCE(r.created_at, r.updated_at) < ?".into());
            p.push(V::Integer(t));
        }
        if let Some(e) = self.entity_id {
            w.push("r.id IN (SELECT record_id FROM record_entities WHERE entity_id=?)".into());
            p.push(V::Integer(e));
        }
        (w.join(" AND "), p)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Hit {
    pub record_id: i64,
    pub chunk_id: i64,
    pub title: String,
    pub kind: String,
    pub source_kind: String,
    pub path: Option<String>,
    pub url: Option<String>,
    pub date: Option<i64>,
    pub project: Option<String>,
    pub project_id: Option<i64>,
    pub snippet: String,
    pub role: Option<String>,
    pub score: f32,
    pub matched: Vec<String>,
}

/// Turn free text into a safe FTS5 query: quoted terms OR'ed, stopwords dropped.
pub fn fts_query(q: &str) -> Option<String> {
    let terms: Vec<String> = q
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .map(|t| t.trim_matches('\'').to_lowercase())
        .filter(|t| t.len() > 1 && !STOPWORDS.contains(t.as_str()))
        .map(|t| format!("\"{}\"", t.replace('"', "")))
        .collect();
    if terms.is_empty() {
        None
    } else {
        Some(terms.join(" OR "))
    }
}

pub fn fts_search(db: &Db, q: &str, f: &Filters, limit: usize) -> Result<Vec<(i64, i64, f32)>> {
    let Some(fq) = fts_query(q) else { return Ok(vec![]) };
    let (w, mut p) = f.sql();
    db.read(|c| {
        let sql = format!(
            "SELECT c.id, c.record_id, bm25(chunks_fts, 1.0, 3.0) AS s FROM chunks_fts JOIN chunks c ON c.id=chunks_fts.rowid JOIN records r ON r.id=c.record_id
             WHERE chunks_fts MATCH ? AND {w} ORDER BY s LIMIT {limit}"
        );
        p.insert(0, rusqlite::types::Value::Text(fq));
        let mut st = c.prepare(&sql)?;
        let rows = st.query_map(params_from_iter(p.iter()), |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, -(r.get::<_, f64>(2)? as f32))))?;
        Ok(rows.flatten().collect())
    })
}

pub fn allowed_records(db: &Db, f: &Filters) -> Result<Option<HashSet<i64>>> {
    if f.is_empty() {
        return Ok(None);
    }
    let (w, p) = f.sql();
    db.read(|c| {
        let mut st = c.prepare(&format!("SELECT r.id FROM records r WHERE {w}"))?;
        let rows = st.query_map(params_from_iter(p.iter()), |r| r.get::<_, i64>(0))?;
        Ok(Some(rows.flatten().collect()))
    })
}

/// Hybrid retrieval with reciprocal rank fusion, grouped to one hit per record.
pub fn fuse(fts: &[(i64, i64, f32)], vec: &[(i64, i64, f32)], per_record: usize) -> Vec<(i64, i64, f32, Vec<String>)> {
    const K: f32 = 60.0;
    let mut chunk_score: HashMap<i64, (i64, f32, Vec<String>)> = HashMap::new();
    for (rank, (cid, rid, _)) in fts.iter().enumerate() {
        let e = chunk_score.entry(*cid).or_insert((*rid, 0.0, vec![]));
        e.1 += 1.0 / (K + rank as f32);
        e.2.push("keyword".into());
    }
    for (rank, (cid, rid, s)) in vec.iter().enumerate() {
        let e = chunk_score.entry(*cid).or_insert((*rid, 0.0, vec![]));
        // weight semantic matches by their similarity so weak neighbours do not dominate
        e.1 += (1.0 / (K + rank as f32)) * (0.5 + s.max(0.0));
        e.2.push("semantic".into());
    }
    let mut by_record: HashMap<i64, Vec<(i64, f32, Vec<String>)>> = HashMap::new();
    for (cid, (rid, s, m)) in chunk_score {
        by_record.entry(rid).or_default().push((cid, s, m));
    }
    let mut out = Vec::new();
    for (rid, mut chunks) in by_record {
        chunks.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
        // record score: best chunk plus a small bonus for additional matching chunks
        let bonus: f32 = chunks.iter().skip(1).take(4).map(|c| c.1 * 0.15).sum();
        let mut matched: Vec<String> = chunks.iter().flat_map(|c| c.2.clone()).collect();
        matched.sort();
        matched.dedup();
        for c in chunks.into_iter().take(per_record) {
            out.push((rid, c.0, c.1 + bonus, matched.clone()));
        }
    }
    out.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap());
    out
}

pub fn hydrate(db: &Db, hits: &[(i64, i64, f32, Vec<String>)], q: &str) -> Result<Vec<Hit>> {
    let terms: Vec<String> = q.split_whitespace().map(|t| t.to_lowercase()).filter(|t| t.len() > 2 && !STOPWORDS.contains(t.as_str())).collect();
    db.read(|c| {
        let mut out = Vec::new();
        let mut st = c.prepare(
            "SELECT r.title, r.kind, r.source_kind, r.path, r.url, COALESCE(r.created_at, r.updated_at), p.name, r.project_id, ch.text, ch.role
             FROM chunks ch JOIN records r ON r.id=ch.record_id LEFT JOIN projects p ON p.id=r.project_id WHERE ch.id=?1",
        )?;
        for (rid, cid, score, matched) in hits {
            let row = st.query_row([cid], |r| {
                Ok(Hit {
                    record_id: *rid,
                    chunk_id: *cid,
                    title: r.get(0)?,
                    kind: r.get(1)?,
                    source_kind: r.get(2)?,
                    path: r.get(3)?,
                    url: r.get(4)?,
                    date: r.get(5)?,
                    project: r.get(6)?,
                    project_id: r.get(7)?,
                    snippet: r.get(8)?,
                    role: r.get(9)?,
                    score: *score,
                    matched: matched.clone(),
                })
            });
            if let Ok(mut h) = row {
                h.snippet = snippet(&h.snippet, &terms, 320);
                out.push(h);
            }
        }
        Ok(out)
    })
}

/// Pick a window of the chunk around the first query term.
pub fn snippet(text: &str, terms: &[String], len: usize) -> String {
    let lower = text.to_lowercase();
    let pos = terms.iter().filter_map(|t| lower.find(t.as_str())).min().unwrap_or(0);
    let mut start = pos.saturating_sub(len / 3);
    while start > 0 && !text.is_char_boundary(start) {
        start -= 1;
    }
    let s: String = text[start..].chars().take(len).collect();
    let s = s.replace('\n', " ");
    format!("{}{}{}", if start > 0 { "…" } else { "" }, s.trim(), if text.len() > start + s.len() { "…" } else { "" })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fts_query_is_safe() {
        assert_eq!(fts_query("what was the \"AI\" meeting-assistant?").unwrap(), "\"ai\" OR \"meeting\" OR \"assistant\"");
        assert!(fts_query("the and of").is_none());
    }
    #[test]
    fn vector_topk() {
        let mut v = VectorIndex::default();
        v.add(1, 10, &[1.0, 0.0]);
        v.add(2, 20, &[0.0, 1.0]);
        v.add(3, 30, &[0.7071, 0.7071]);
        let r = v.search(&[1.0, 0.0], 2, None);
        assert_eq!(r.iter().map(|x| x.0).collect::<Vec<_>>(), vec![1, 3]);
        let allow: HashSet<i64> = [20].into();
        assert_eq!(v.search(&[1.0, 0.0], 2, Some(&allow))[0].0, 2);
        v.remove_record(10);
        assert_eq!(v.len(), 2);
    }
    #[test]
    fn fusion_rewards_both() {
        let f = vec![(1, 10, 5.0), (2, 20, 4.0)];
        let s = vec![(2, 20, 0.9), (3, 30, 0.8)];
        let r = fuse(&f, &s, 1);
        assert_eq!(r[0].0, 20);
        assert!(r[0].3.contains(&"keyword".to_string()) && r[0].3.contains(&"semantic".to_string()));
    }
}
