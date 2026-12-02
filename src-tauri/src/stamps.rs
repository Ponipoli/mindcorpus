//! OpenTimestamps date proofs (Module 8). Off until the user enables it in Settings.
//! Only SHA-256 hashes leave the computer: the Merkle root of the day's entries goes to the public
//! OpenTimestamps calendars. Each entry gets its own standard `.ots` proof file in `timestamps/`,
//! which any OpenTimestamps client can verify independently.
use crate::state::AppState;
use crate::util::now_ms;
use anyhow::{anyhow, bail, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub const CALENDARS: &[&str] = &["https://alice.btc.calendar.opentimestamps.org", "https://bob.btc.calendar.opentimestamps.org"];
const MAGIC: &[u8] = b"\x00OpenTimestamps\x00\x00Proof\x00\xbf\x89\xe2\xe8\x84\xe8\x92\x94";
const PENDING: [u8; 8] = [0x83, 0xdf, 0xe3, 0x0d, 0x2e, 0xf9, 0x0c, 0x8e];
const BITCOIN: [u8; 8] = [0x05, 0x88, 0x96, 0x0d, 0x73, 0xd7, 0x19, 0x01];

pub const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS entry_stamps (
  id INTEGER PRIMARY KEY, record_id INTEGER NOT NULL, version_id INTEGER, digest TEXT NOT NULL, run_id TEXT NOT NULL,
  created_at INTEGER NOT NULL, ots_path TEXT NOT NULL, status TEXT NOT NULL DEFAULT 'pending',
  bitcoin_height INTEGER, block_time INTEGER, checked_at INTEGER);
CREATE INDEX IF NOT EXISTS entry_stamps_rec ON entry_stamps(record_id);";

fn sha256(b: &[u8]) -> Vec<u8> {
    Sha256::digest(b).to_vec()
}

// ---------------- the .ots timestamp tree ----------------

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    /// 8-byte attestation tag + payload.
    Att([u8; 8], Vec<u8>),
    /// Operation tag, argument (append/prepend only) and the timestamp of the result.
    Op(u8, Vec<u8>, Ts),
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ts(pub Vec<Item>);

fn put_varuint(out: &mut Vec<u8>, mut n: u64) {
    loop {
        let b = (n & 0x7f) as u8;
        n >>= 7;
        if n == 0 {
            out.push(b);
            break;
        }
        out.push(b | 0x80);
    }
}
fn put_varbytes(out: &mut Vec<u8>, b: &[u8]) {
    put_varuint(out, b.len() as u64);
    out.extend_from_slice(b);
}
struct Rd<'a>(&'a [u8], usize);
impl Rd<'_> {
    fn byte(&mut self) -> Result<u8> {
        let b = *self.0.get(self.1).ok_or_else(|| anyhow!("proof ends early"))?;
        self.1 += 1;
        Ok(b)
    }
    fn bytes(&mut self, n: usize) -> Result<Vec<u8>> {
        if self.1 + n > self.0.len() {
            bail!("proof ends early");
        }
        let v = self.0[self.1..self.1 + n].to_vec();
        self.1 += n;
        Ok(v)
    }
    fn varuint(&mut self) -> Result<u64> {
        let (mut n, mut shift) = (0u64, 0);
        loop {
            let b = self.byte()?;
            n |= ((b & 0x7f) as u64) << shift;
            if b & 0x80 == 0 {
                return Ok(n);
            }
            shift += 7;
            if shift > 63 {
                bail!("bad number in proof");
            }
        }
    }
    fn varbytes(&mut self) -> Result<Vec<u8>> {
        let n = self.varuint()? as usize;
        if n > 1 << 20 {
            bail!("proof field too large");
        }
        self.bytes(n)
    }
}

impl Ts {
    fn ser(&self, out: &mut Vec<u8>) {
        for (i, it) in self.0.iter().enumerate() {
            if i + 1 < self.0.len() {
                out.push(0xff);
            }
            match it {
                Item::Att(tag, payload) => {
                    out.push(0x00);
                    out.extend_from_slice(tag);
                    put_varbytes(out, payload);
                }
                Item::Op(op, arg, next) => {
                    out.push(*op);
                    if matches!(op, 0xf0 | 0xf1) {
                        put_varbytes(out, arg);
                    }
                    next.ser(out);
                }
            }
        }
    }
    fn parse(r: &mut Rd, depth: usize) -> Result<Ts> {
        if depth > 256 {
            bail!("proof too deep");
        }
        let mut items = vec![];
        loop {
            let mut tag = r.byte()?;
            let more = tag == 0xff;
            if more {
                tag = r.byte()?;
            }
            items.push(match tag {
                0x00 => {
                    let t: [u8; 8] = r.bytes(8)?.try_into().unwrap();
                    Item::Att(t, r.varbytes()?)
                }
                0xf0 | 0xf1 => {
                    let arg = r.varbytes()?;
                    Item::Op(tag, arg, Ts::parse(r, depth + 1)?)
                }
                0x08 | 0xf2 => Item::Op(tag, vec![], Ts::parse(r, depth + 1)?),
                other => bail!("unsupported operation 0x{other:02x} in proof"),
            });
            if !more {
                return Ok(Ts(items));
            }
        }
    }
    /// Every attestation with the message it commits to.
    pub fn attestations(&self, msg: &[u8], out: &mut Vec<([u8; 8], Vec<u8>, Vec<u8>)>) {
        for it in &self.0 {
            match it {
                Item::Att(t, p) => out.push((*t, p.clone(), msg.to_vec())),
                Item::Op(op, arg, next) => {
                    let m = match op {
                        0xf0 => [msg, arg.as_slice()].concat(),
                        0xf1 => [arg.as_slice(), msg].concat(),
                        0x08 => sha256(msg),
                        0xf2 => msg.iter().rev().copied().collect(),
                        _ => continue,
                    };
                    next.attestations(&m, out);
                }
            }
        }
    }
    /// Replace the pending attestation that commits to `commit` with an upgraded timestamp.
    fn splice(&mut self, msg: &[u8], commit: &[u8], up: &Ts) -> bool {
        let mut done = false;
        let mut items = vec![];
        for it in std::mem::take(&mut self.0) {
            match it {
                Item::Att(t, _) if t == PENDING && msg == commit && !done => {
                    items.extend(up.0.clone());
                    done = true;
                }
                Item::Op(op, arg, mut next) => {
                    let m = match op {
                        0xf0 => [msg, arg.as_slice()].concat(),
                        0xf1 => [arg.as_slice(), msg].concat(),
                        0x08 => sha256(msg),
                        _ => msg.iter().rev().copied().collect(),
                    };
                    done |= next.splice(&m, commit, up);
                    items.push(Item::Op(op, arg, next));
                }
                other => items.push(other),
            }
        }
        self.0 = items;
        done
    }
}

pub fn file_bytes(digest: &[u8], ts: &Ts) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    out.push(0x01); // major version
    out.push(0x08); // file hashed with SHA-256
    out.extend_from_slice(digest);
    ts.ser(&mut out);
    out
}

pub fn parse_file(b: &[u8]) -> Result<(Vec<u8>, Ts)> {
    if !b.starts_with(MAGIC) {
        bail!("not an OpenTimestamps proof");
    }
    let mut r = Rd(b, MAGIC.len());
    if r.varuint()? != 1 {
        bail!("unknown proof version");
    }
    if r.byte()? != 0x08 {
        bail!("only SHA-256 proofs are supported");
    }
    let digest = r.bytes(32)?;
    let ts = Ts::parse(&mut r, 0)?;
    Ok((digest, ts))
}

/// Merkle path operations from leaf `i` to the root (append/prepend sibling, then SHA-256).
pub fn merkle(leaves: &[Vec<u8>]) -> (Vec<u8>, Vec<Vec<(u8, Vec<u8>)>>) {
    let mut paths: Vec<Vec<(u8, Vec<u8>)>> = vec![vec![]; leaves.len()];
    let mut pos: Vec<usize> = (0..leaves.len()).collect();
    let mut level = leaves.to_vec();
    while level.len() > 1 {
        let mut next = vec![];
        for pair in level.chunks(2) {
            next.push(if pair.len() == 2 { sha256(&[pair[0].as_slice(), pair[1].as_slice()].concat()) } else { pair[0].clone() });
        }
        for (leaf, p) in pos.iter_mut().enumerate() {
            let i = *p;
            if i % 2 == 0 && i + 1 < level.len() {
                paths[leaf].push((0xf0, level[i + 1].clone()));
            } else if i % 2 == 1 {
                paths[leaf].push((0xf1, level[i - 1].clone()));
            }
            *p = i / 2;
        }
        level = next;
    }
    (level.pop().unwrap_or_default(), paths)
}

fn chain(ops: &[(u8, Vec<u8>)], tail: Ts) -> Ts {
    let mut t = tail;
    for (op, arg) in ops.iter().rev() {
        t = Ts(vec![Item::Op(0x08, vec![], t)]);
        t = Ts(vec![Item::Op(*op, arg.clone(), t)]);
    }
    t
}

fn http() -> reqwest::Client {
    reqwest::Client::builder().timeout(std::time::Duration::from_secs(30)).user_agent("mindcorpus-ots/0.1").build().unwrap_or_default()
}

pub fn migrate(c: &Connection) -> Result<()> {
    c.execute_batch(SCHEMA)?;
    Ok(())
}

/// Stamp entries now: `ids` or, if None, everything created since the last digest.
pub async fn stamp_now(st: &AppState, ids: Option<Vec<i64>>) -> Result<Value> {
    if !st.config().timestamps_enabled {
        bail!("Date proofs are turned off (Settings → Capture & proofs).");
    }
    let since: i64 = st.db.get_setting("stamps_last_digest").and_then(|s| s.parse().ok()).unwrap_or(0);
    let rows: Vec<(i64, i64, String)> = st.db.read(|c| {
        let mut out = vec![];
        let list: Vec<i64> = match &ids {
            Some(v) => v.clone(),
            None => {
                let mut s = c.prepare("SELECT id FROM records WHERE deleted=0 AND indexed_at > ?1 ORDER BY id LIMIT 20000")?;
                let v = s.query_map([since], |r| r.get(0))?.flatten().collect();
                v
            }
        };
        for rid in list {
            if let Some((vid, body)) = c.query_row("SELECT id, body FROM entry_versions WHERE record_id=?1 ORDER BY id DESC LIMIT 1", [rid], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))).optional()? {
                out.push((rid, vid, body));
            }
        }
        Ok(out)
    })?;
    if rows.is_empty() {
        return Ok(json!({"ok": true, "stamped": 0, "note": "nothing new to stamp"}));
    }
    let leaves: Vec<Vec<u8>> = rows.iter().map(|r| sha256(r.2.as_bytes())).collect();
    let (root, paths) = merkle(&leaves);
    // A random nonce so the submitted hash can't be matched against a guessed entry.
    let nonce: [u8; 16] = rand::random();
    let submitted = sha256(&[root.as_slice(), &nonce].concat());
    let client = http();
    let mut branches = vec![];
    let mut errors = vec![];
    for cal in CALENDARS {
        match client.post(format!("{cal}/digest")).header("Accept", "application/vnd.opentimestamps.v1").body(submitted.clone()).send().await {
            Ok(r) if r.status().is_success() => {
                let b = r.bytes().await?.to_vec();
                match Ts::parse(&mut Rd(&b, 0), 0) {
                    Ok(t) => branches.extend(t.0),
                    Err(e) => errors.push(format!("{cal}: {e}")),
                }
            }
            Ok(r) => errors.push(format!("{cal}: HTTP {}", r.status())),
            Err(e) => errors.push(format!("{cal}: {e}")),
        }
    }
    if branches.is_empty() {
        bail!("no calendar answered: {}", errors.join("; "));
    }
    let tail = Ts(vec![Item::Op(0xf0, nonce.to_vec(), Ts(vec![Item::Op(0x08, vec![], Ts(branches))]))]);
    let dir = st.data_dir.join("timestamps");
    std::fs::create_dir_all(&dir)?;
    let run = format!("ots-{}", chrono::Local::now().format("%Y%m%d-%H%M%S"));
    let now = now_ms();
    st.db.write(|c| {
        for ((rid, vid, _), (leaf, path)) in rows.iter().zip(leaves.iter().zip(paths.iter())) {
            let ts = chain(path, tail.clone());
            let file = dir.join(format!("entry-{rid}-v{vid}.ots"));
            std::fs::write(&file, file_bytes(leaf, &ts))?;
            c.execute(
                "INSERT INTO entry_stamps(record_id, version_id, digest, run_id, created_at, ots_path) VALUES(?1,?2,?3,?4,?5,?6)",
                params![rid, vid, hex::encode(leaf), run, now, file.to_string_lossy()],
            )?;
        }
        if ids.is_none() {
            c.execute("INSERT INTO settings(key,value) VALUES('stamps_last_digest', ?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value", [now.to_string()])?;
        }
        Ok(())
    })?;
    crate::ai::log_request(&st.db, &st.config(), "OpenTimestamps calendars", "timestamp", &format!("one 32-byte hash for {} entries", rows.len()), 32, &rows.iter().map(|r| r.0).collect::<Vec<_>>());
    Ok(json!({"ok": true, "stamped": rows.len(), "run": run, "calendars_failed": errors}))
}

/// Ask the calendars whether pending proofs are in a Bitcoin block yet; rewrite upgraded files.
pub async fn upgrade_pending(st: &AppState) -> Result<usize> {
    let pending: Vec<(i64, String)> = st.db.read(|c| {
        let mut s = c.prepare("SELECT id, ots_path FROM entry_stamps WHERE status='pending' AND created_at < ?1 LIMIT 2000")?;
        let v = s.query_map([now_ms() - 3_600_000], |r| Ok((r.get(0)?, r.get(1)?)))?.flatten().collect();
        Ok(v)
    })?;
    let client = http();
    let mut cache: std::collections::HashMap<String, Option<Ts>> = Default::default();
    let mut upgraded = 0;
    for (sid, path) in pending {
        let Ok(bytes) = std::fs::read(&path) else { continue };
        let Ok((digest, mut ts)) = parse_file(&bytes) else { continue };
        let mut atts = vec![];
        ts.attestations(&digest, &mut atts);
        let mut changed = false;
        for (tag, payload, msg) in atts.iter().filter(|a| a.0 == PENDING) {
            let _ = tag;
            let uri = String::from_utf8_lossy(&Rd(payload, 0).varbytes().unwrap_or_default()).to_string();
            if !CALENDARS.iter().any(|c| uri.trim_end_matches('/') == *c) {
                continue; // only ask the calendars we submitted to
            }
            let key = format!("{uri}/timestamp/{}", hex::encode(msg));
            if !cache.contains_key(&key) {
                let up = match client.get(&key).header("Accept", "application/vnd.opentimestamps.v1").send().await {
                    Ok(r) if r.status().is_success() => r.bytes().await.ok().and_then(|b| Ts::parse(&mut Rd(&b, 0), 0).ok()),
                    _ => None,
                };
                cache.insert(key.clone(), up);
            }
            if let Some(Some(up)) = cache.get(&key) {
                changed |= ts.splice(&digest, msg, up);
            }
        }
        if changed {
            std::fs::write(&path, file_bytes(&digest, &ts))?;
            let mut atts = vec![];
            ts.attestations(&digest, &mut atts);
            let height = atts.iter().find(|a| a.0 == BITCOIN).and_then(|a| Rd(&a.1, 0).varuint().ok());
            st.db.write(|c| {
                c.execute("UPDATE entry_stamps SET status=?1, bitcoin_height=?2, checked_at=?3 WHERE id=?4", params![if height.is_some() { "confirmed" } else { "pending" }, height.map(|h| h as i64), now_ms(), sid])?;
                Ok(())
            })?;
            upgraded += height.is_some() as usize;
        }
    }
    Ok(upgraded)
}

/// Verify one entry's proof: the hash must match the stamped text, and a Bitcoin attestation must
/// match that block's Merkle root. The block header is read from a public block explorer
/// (blockstream.info); only the block height is sent.
pub async fn verify(st: &AppState, rid: i64) -> Result<Value> {
    let (sid, vid, path): (i64, Option<i64>, String) = st
        .db
        .read(|c| Ok(c.query_row("SELECT id, version_id, ots_path FROM entry_stamps WHERE record_id=?1 ORDER BY id DESC LIMIT 1", [rid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?))?
        .ok_or_else(|| anyhow!("this entry has no date proof yet"))?;
    let (digest, ts) = parse_file(&std::fs::read(&path)?)?;
    let body: Option<String> = st.db.read(|c| Ok(c.query_row("SELECT body FROM entry_versions WHERE id=?1", [vid], |r| r.get(0)).optional()?))?;
    let hash_ok = body.map(|b| sha256(b.as_bytes()) == digest).unwrap_or(false);
    let mut atts = vec![];
    ts.attestations(&digest, &mut atts);
    let mut result = json!({"entry": rid, "proof_file": path, "hash_matches_text": hash_ok, "status": "pending", "pending_calendars": atts.iter().filter(|a| a.0 == PENDING).count()});
    if let Some((_, payload, msg)) = atts.iter().find(|a| a.0 == BITCOIN) {
        let height = Rd(payload, 0).varuint()?;
        let client = http();
        let hash = client.get(format!("https://blockstream.info/api/block-height/{height}")).send().await?.text().await?;
        let block: Value = client.get(format!("https://blockstream.info/api/block/{}", hash.trim())).send().await?.json().await?;
        let root_display = block["merkle_root"].as_str().unwrap_or("");
        let ours: Vec<u8> = msg.iter().rev().copied().collect();
        let ok = hex::encode(ours) == root_display;
        let time = block["timestamp"].as_i64();
        result["status"] = json!(if ok && hash_ok { "verified" } else { "FAILED" });
        result["bitcoin_height"] = json!(height);
        result["block_time"] = json!(time.map(|t| t * 1000));
        st.db.write(|c| {
            c.execute("UPDATE entry_stamps SET status=?1, bitcoin_height=?2, block_time=?3, checked_at=?4 WHERE id=?5", params![if ok { "confirmed" } else { "failed" }, height as i64, time.map(|t| t * 1000), now_ms(), sid])?;
            Ok(())
        })?;
    } else if !hash_ok {
        result["status"] = json!("FAILED");
    }
    Ok(result)
}

pub fn stamp_info(c: &Connection, rid: i64) -> Result<Option<Value>> {
    Ok(c.query_row("SELECT status, created_at, bitcoin_height, block_time, ots_path FROM entry_stamps WHERE record_id=?1 ORDER BY id DESC LIMIT 1", [rid], |r| {
        Ok(json!({"status": r.get::<_, String>(0)?, "stamped_at": r.get::<_, i64>(1)?, "bitcoin_height": r.get::<_, Option<i64>>(2)?, "block_time": r.get::<_, Option<i64>>(3)?, "proof": r.get::<_, String>(4)?}))
    })
    .optional()?)
}

/// Daily digest at about 2 AM local time, and proof upgrades every few hours. Does nothing while off.
pub async fn worker(st: std::sync::Arc<AppState>) {
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(15 * 60)).await;
        if !st.config().timestamps_enabled {
            continue;
        }
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();
        let hour = chrono::Local::now().format("%H").to_string();
        if hour == "02" && st.db.get_setting("stamps_last_day").as_deref() != Some(today.as_str()) {
            match stamp_now(&st, None).await {
                Ok(v) => st.db.log("info", Some("timestamps"), &format!("daily digest: {v}")),
                Err(e) => st.db.log("warn", Some("timestamps"), &format!("daily digest failed: {e}")),
            }
            let _ = st.db.set_setting("stamps_last_day", &today);
        }
        if hour.parse::<u32>().unwrap_or(0) % 4 == 0 {
            if let Ok(n) = upgrade_pending(&st).await {
                if n > 0 {
                    st.db.log("info", Some("timestamps"), &format!("{n} date proofs confirmed in Bitcoin"));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proofs_round_trip_and_commit_to_the_root() {
        let leaves: Vec<Vec<u8>> = ["a", "b", "c"].iter().map(|s| sha256(s.as_bytes())).collect();
        let (root, paths) = merkle(&leaves);
        let tail = Ts(vec![Item::Att(PENDING, { let mut p = vec![]; put_varbytes(&mut p, b"https://alice.btc.calendar.opentimestamps.org"); p })]);
        for (leaf, path) in leaves.iter().zip(&paths) {
            let ts = chain(path, tail.clone());
            let bytes = file_bytes(leaf, &ts);
            let (d, back) = parse_file(&bytes).unwrap();
            assert_eq!(&d, leaf);
            assert_eq!(back, ts);
            let mut atts = vec![];
            back.attestations(&d, &mut atts);
            assert_eq!(atts[0].2, root, "every leaf's path ends at the same root");
        }
    }
}
