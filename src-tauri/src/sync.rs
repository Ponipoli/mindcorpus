//! Encrypted sync between machines through a folder the user picks (OneDrive, Dropbox, iCloud, Proton Drive, a USB stick…).
//!
//! Keys
//! - One random 256-bit *vault key* encrypts everything (AES-256-GCM). It is shown once as 24 BIP39 words
//!   (the recovery kit is the key itself, written as words).
//! - The user's passphrase goes through Argon2id; the result encrypts a copy of the vault key in the folder
//!   (`key-passphrase.json`), so the passphrase can also restore. The passphrase itself is never stored or written.
//! - On this computer the vault key sits in the OS credential store (Windows Credential Manager, macOS Keychain,
//!   or GNOME Keyring / Secret Service / keyutils on Linux) like the AI keys, so sync runs unattended.
//! - Pairing: machine 1 shows 6 random BIP39 words (66 bits); Argon2id(words) encrypts the vault key into a
//!   `pair-*.json` that expires after 15 minutes. Machine 2 types the words and reads it.
//!
//! Data
//! - Every 30 s (and at start-up) changed entries and notes are written as `patch-<time>-<machine>-<k>of<n>.bin`:
//!   JSON → zlib → split into pieces under 8 MiB → each piece sealed with AES-256-GCM.
//! - Patches from other machines are applied last-write-wins per entry. Nothing is ever deleted by sync:
//!   deletions and "not mine" travel as flags, versions are only ever added.
use crate::state::AppState;
use crate::util::now_ms;
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use anyhow::{anyhow, bail, Context, Result};
use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use rand::RngCore;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS sync_state(key TEXT PRIMARY KEY, fingerprint TEXT NOT NULL, changed_at INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS sync_applied(file TEXT PRIMARY KEY, applied_at INTEGER NOT NULL, items INTEGER NOT NULL);";

const SUBDIR: &str = "Mindcorpus Sync";
const KEY_ENTRY: &str = "sync-vault-key";
const PIECE: usize = 8 * 1024 * 1024;
const PAIR_MINUTES: i64 = 15;
const MAGIC: &[u8; 8] = b"MCSYNC1\0";
/// The background loop and "Sync now" must not write or apply at the same time.
static RUN: std::sync::Mutex<()> = std::sync::Mutex::new(());

// ---------------------------------------------------------------- crypto

fn random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    rand::rng().fill_bytes(&mut b);
    b
}

/// Argon2id, 64 MiB, 3 passes.
fn kdf(secret: &str, salt: &[u8]) -> Result<[u8; 32]> {
    let params = argon2::Params::new(65536, 3, 1, Some(32)).map_err(|e| anyhow!("argon2: {e}"))?;
    let a = argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
    let mut out = [0u8; 32];
    a.hash_password_into(secret.as_bytes(), salt, &mut out).map_err(|e| anyhow!("argon2: {e}"))?;
    Ok(out)
}

fn seal(key: &[u8; 32], plain: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
    let c = Aes256Gcm::new_from_slice(key)?;
    let nonce = random::<12>();
    let mut out = nonce.to_vec();
    out.extend(c.encrypt(Nonce::from_slice(&nonce), Payload { msg: plain, aad }).map_err(|_| anyhow!("encryption failed"))?);
    Ok(out)
}

fn open(key: &[u8; 32], sealed: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
    if sealed.len() < 28 {
        bail!("too short");
    }
    let c = Aes256Gcm::new_from_slice(key)?;
    c.decrypt(Nonce::from_slice(&sealed[..12]), Payload { msg: &sealed[12..], aad }).map_err(|_| anyhow!("wrong key or damaged file"))
}

fn key_check(key: &[u8; 32]) -> String {
    let mut h = Sha256::new();
    h.update(b"mindcorpus-sync-key-check");
    h.update(key);
    hex::encode(&h.finalize()[..12])
}

fn words_for(key: &[u8; 32]) -> Result<String> {
    Ok(bip39::Mnemonic::from_entropy(key)?.words().collect::<Vec<_>>().join(" "))
}

fn normalize_words(s: &str) -> String {
    s.split(|c: char| c.is_whitespace() || c == ',').filter(|w| !w.is_empty()).map(|w| w.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.').to_lowercase()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

fn key_from_words(s: &str) -> Result<[u8; 32]> {
    let m = bip39::Mnemonic::parse_in_normalized(bip39::Language::English, &normalize_words(s)).map_err(|e| anyhow!("those are not 24 valid recovery words ({e})"))?;
    let e = m.to_entropy();
    e.try_into().map_err(|_| anyhow!("the recovery kit has 24 words"))
}

// ---------------------------------------------------------------- local settings

fn setting(st: &AppState, k: &str) -> Option<String> {
    st.db.get_setting(k).filter(|s| !s.is_empty())
}
fn set(st: &AppState, k: &str, v: &str) -> Result<()> {
    st.db.set_setting(k, v)
}
/// One credential per data folder, so test copies never share the real key.
fn key_entry(st: &AppState) -> String {
    format!("{KEY_ENTRY}-{}", &crate::util::hash_str(&st.data_dir.to_string_lossy().to_lowercase())[..10])
}
fn local_key(st: &AppState) -> Option<[u8; 32]> {
    let h = crate::ai::get_key(&key_entry(st))?;
    hex::decode(h).ok()?.try_into().ok()
}
fn machine_id(st: &AppState) -> Result<String> {
    if let Some(m) = setting(st, "sync_machine") {
        return Ok(m);
    }
    let m = hex::encode(random::<6>());
    set(st, "sync_machine", &m)?;
    Ok(m)
}
fn sync_dir(st: &AppState) -> Option<PathBuf> {
    setting(st, "sync_folder").map(|f| Path::new(&f).join(SUBDIR))
}
fn enabled(st: &AppState) -> bool {
    setting(st, "sync_enabled").as_deref() == Some("1")
}

fn read_vault(dir: &Path) -> Result<Value> {
    let s = std::fs::read_to_string(dir.join("vault.json")).with_context(|| format!("no Mindcorpus sync vault in {}", dir.display()))?;
    Ok(serde_json::from_str(&s)?)
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Takes the folder the user picked; returns its "Mindcorpus Sync" sub-folder.
fn dir_for(folder: &str) -> Result<PathBuf> {
    let f = Path::new(folder.trim());
    if folder.trim().is_empty() || !f.is_dir() {
        bail!("pick an existing folder");
    }
    Ok(if f.file_name().and_then(|n| n.to_str()) == Some(SUBDIR) { f.to_path_buf() } else { f.join(SUBDIR) })
}

fn adopt(st: &AppState, dir: &Path, key: &[u8; 32]) -> Result<()> {
    crate::ai::set_key(&key_entry(st), &hex::encode(key))?;
    let folder = dir.parent().unwrap_or(dir).to_string_lossy().to_string();
    set(st, "sync_folder", &folder)?;
    set(st, "sync_enabled", "1")?;
    machine_id(st)?;
    st.db.log("info", Some("sync"), &format!("Sync turned on with {}", dir.display()));
    Ok(())
}

// ---------------------------------------------------------------- setup, pairing, restore

/// First machine: create the vault. Returns the 24 recovery words (shown once).
pub fn setup(st: &AppState, folder: &str, passphrase: &str) -> Result<String> {
    if passphrase.chars().count() < 12 {
        bail!("use a passphrase of at least 12 characters");
    }
    let dir = dir_for(folder)?;
    if dir.join("vault.json").exists() {
        bail!("this folder already holds a Mindcorpus sync vault: pair with the other computer, or restore from the recovery kit");
    }
    std::fs::create_dir_all(&dir)?;
    let key = random::<32>();
    let vault_id = hex::encode(random::<8>());
    write_atomic(&dir.join("vault.json"), serde_json::to_string_pretty(&json!({"format": 1, "vault_id": vault_id, "key_check": key_check(&key), "created_at": now_ms(), "cipher": "AES-256-GCM", "about": "Mindcorpus encrypted sync. Files here are unreadable without the vault key."}))?.as_bytes())?;
    let salt = random::<16>();
    let wrapped = seal(&kdf(passphrase, &salt)?, &key, b"mindcorpus passphrase key")?;
    write_atomic(&dir.join("key-passphrase.json"), serde_json::to_string_pretty(&json!({"kdf": "argon2id", "m_kib": 65536, "t": 3, "p": 1, "salt": B64.encode(salt), "sealed_key": B64.encode(wrapped)}))?.as_bytes())?;
    adopt(st, &dir, &key)?;
    words_for(&key)
}

/// Machine that already syncs: make a 6-word phrase valid for 15 minutes.
pub fn pair_start(st: &AppState) -> Result<Value> {
    let key = local_key(st).ok_or_else(|| anyhow!("sync is not set up on this computer"))?;
    let dir = sync_dir(st).ok_or_else(|| anyhow!("no sync folder"))?;
    let list = bip39::Language::English.word_list();
    let words: Vec<&str> = (0..6).map(|_| list[(rand::rng().next_u32() % 2048) as usize]).collect();
    let phrase = words.join(" ");
    let salt = random::<16>();
    let expires = now_ms() + PAIR_MINUTES * 60_000;
    let sealed = seal(&kdf(&phrase, &salt)?, &key, b"mindcorpus pairing")?;
    // old phrases from this machine are void once a new one is made
    let me = machine_id(st)?;
    for e in std::fs::read_dir(&dir)?.flatten() {
        let n = e.file_name().to_string_lossy().to_string();
        if n.starts_with(&format!("pair-{me}-")) {
            let _ = std::fs::remove_file(e.path());
        }
    }
    write_atomic(&dir.join(format!("pair-{me}-{}.json", hex::encode(random::<3>()))), json!({"salt": B64.encode(salt), "sealed_key": B64.encode(sealed), "expires_at": expires}).to_string().as_bytes())?;
    Ok(json!({"phrase": phrase, "expires_at": expires}))
}

/// Second machine: type the 6 words shown on the first one.
pub fn pair_join(st: &AppState, folder: &str, phrase: &str) -> Result<()> {
    let dir = dir_for(folder)?;
    let vault = read_vault(&dir)?;
    let phrase = normalize_words(phrase);
    let list = bip39::Language::English.word_list();
    let n = phrase.split(' ').count();
    if n != 6 || phrase.split(' ').any(|w| !list.contains(&w)) {
        bail!("type the 6 words exactly as shown on the other computer");
    }
    let mut seen = 0;
    for e in std::fs::read_dir(&dir)?.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if !(name.starts_with("pair-") && name.ends_with(".json")) {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(&std::fs::read_to_string(e.path()).unwrap_or_default()) else { continue };
        if v["expires_at"].as_i64().unwrap_or(0) < now_ms() {
            continue;
        }
        seen += 1;
        let salt = B64.decode(v["salt"].as_str().unwrap_or(""))?;
        let sealed = B64.decode(v["sealed_key"].as_str().unwrap_or(""))?;
        if let Ok(k) = open(&kdf(&phrase, &salt)?, &sealed, b"mindcorpus pairing") {
            let key: [u8; 32] = k.try_into().map_err(|_| anyhow!("bad key length"))?;
            if Some(key_check(&key).as_str()) != vault["key_check"].as_str() {
                bail!("the pairing file does not match this vault");
            }
            let _ = std::fs::remove_file(e.path()); // used once
            return adopt(st, &dir, &key);
        }
    }
    if seen == 0 {
        bail!("no active pairing phrase found in that folder. Make a new phrase on the other computer and wait until the folder has synced");
    }
    bail!("those words do not match. Check them, or make a new phrase on the other computer")
}

/// New or wiped machine: 24 recovery words (or the passphrase) + the sync folder → everything comes back.
pub fn restore(st: &AppState, folder: &str, secret: &str) -> Result<()> {
    let dir = dir_for(folder)?;
    let vault = read_vault(&dir)?;
    let key = if normalize_words(secret).split(' ').count() == 24 {
        key_from_words(secret)?
    } else {
        let v: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("key-passphrase.json")).context("no passphrase file in the vault")?)?;
        let salt = B64.decode(v["salt"].as_str().unwrap_or(""))?;
        let sealed = B64.decode(v["sealed_key"].as_str().unwrap_or(""))?;
        let k = open(&kdf(secret, &salt)?, &sealed, b"mindcorpus passphrase key").map_err(|_| anyhow!("wrong passphrase (or type the 24 recovery words instead)"))?;
        k.try_into().map_err(|_| anyhow!("bad key length"))?
    };
    if Some(key_check(&key).as_str()) != vault["key_check"].as_str() {
        bail!("these recovery words belong to a different vault");
    }
    adopt(st, &dir, &key)?;
    Ok(())
}

pub fn show_words(st: &AppState) -> Result<String> {
    words_for(&local_key(st).ok_or_else(|| anyhow!("sync is not set up on this computer"))?)
}

// ---------------------------------------------------------------- export

fn record_fingerprints(c: &Connection) -> Result<Vec<(String, String)>> {
    let mut s = c.prepare(
        "SELECT r.uid, r.content_hash||'|'||r.deleted||'|'||IFNULL(r.project_id,'')||'|'||r.title||'|'||
           IFNULL((SELECT MAX(id) FROM entry_versions v WHERE v.record_id=r.id),'')||'|'||
           IFNULL((SELECT group_concat(tag_name||':'||schema_name||':'||status, ',') FROM entry_tags t WHERE t.record_id=r.id),'')
         FROM records r",
    )?;
    let v = s.query_map([], |r| Ok((format!("rec:{}", r.get::<_, String>(0)?), r.get::<_, String>(1)?)))?.collect::<Result<Vec<_>, _>>()?;
    Ok(v)
}

fn note_fingerprints(c: &Connection) -> Result<Vec<(String, String)>> {
    let mut s = c.prepare("SELECT n.title, IFNULL(MAX(v.id),0)||'|'||COUNT(v.id) FROM md_notes n LEFT JOIN md_note_versions v ON v.note_id=n.id GROUP BY n.id")?;
    let v = s.query_map([], |r| Ok((format!("note:{}", r.get::<_, String>(0)?.to_lowercase()), r.get::<_, String>(1)?)))?.collect::<Result<Vec<_>, _>>()?;
    Ok(v)
}

fn record_payload(c: &Connection, uid: &str, changed_at: i64) -> Result<Option<Value>> {
    let row = c
        .query_row(
            "SELECT r.id, r.source_id, r.source_kind, r.kind, r.title, r.path, r.url, r.created_at, r.updated_at, r.meta, r.deleted, p.name, r.project_origin, rc.body, r.excluded_reason
             FROM records r LEFT JOIN projects p ON p.id=r.project_id LEFT JOIN record_content rc ON rc.record_id=r.id WHERE r.uid=?1",
            [uid],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    json!({"t": "record", "uid": uid, "source_id": r.get::<_, String>(1)?, "source_kind": r.get::<_, String>(2)?, "kind": r.get::<_, String>(3)?,
                        "title": r.get::<_, String>(4)?, "path": r.get::<_, Option<String>>(5)?, "url": r.get::<_, Option<String>>(6)?,
                        "created_at": r.get::<_, Option<i64>>(7)?, "updated_at": r.get::<_, Option<i64>>(8)?, "meta": r.get::<_, String>(9)?,
                        "deleted": r.get::<_, i64>(10)?, "project": r.get::<_, Option<String>>(11)?, "project_origin": r.get::<_, Option<String>>(12)?,
                        "body": r.get::<_, Option<String>>(13)?.unwrap_or_default(), "excluded_reason": r.get::<_, Option<String>>(14)?, "changed_at": changed_at}),
                ))
            },
        )
        .optional()?;
    let Some((id, mut v)) = row else { return Ok(None) };
    let mut s = c.prepare("SELECT role, ts, text FROM messages WHERE record_id=?1 ORDER BY idx")?;
    let msgs: Vec<Value> = s.query_map([id], |r| Ok(json!({"role": r.get::<_, String>(0)?, "ts": r.get::<_, Option<i64>>(1)?, "text": r.get::<_, String>(2)?})))?.collect::<Result<_, _>>()?;
    if !msgs.is_empty() {
        v["body"] = Value::Null; // rebuilt from the messages on the other side
    }
    v["messages"] = json!(msgs);
    let mut s = c.prepare("SELECT created_at, author, title, body, summary_of_change FROM entry_versions WHERE record_id=?1 ORDER BY id")?;
    v["versions"] = json!(s
        .query_map([id], |r| Ok(json!({"created_at": r.get::<_, i64>(0)?, "author": r.get::<_, String>(1)?, "title": r.get::<_, Option<String>>(2)?, "body": r.get::<_, String>(3)?, "summary_of_change": r.get::<_, Option<String>>(4)?})))?
        .collect::<Result<Vec<_>, _>>()?);
    let mut s = c.prepare("SELECT tag_name, schema_name, author, status, created_at, decided_at FROM entry_tags WHERE record_id=?1")?;
    v["tags"] = json!(s
        .query_map([id], |r| Ok(json!({"tag": r.get::<_, String>(0)?, "schema": r.get::<_, String>(1)?, "author": r.get::<_, String>(2)?, "status": r.get::<_, String>(3)?, "created_at": r.get::<_, i64>(4)?, "decided_at": r.get::<_, Option<i64>>(5)?})))?
        .collect::<Result<Vec<_>, _>>()?);
    Ok(Some(v))
}

fn note_payload(c: &Connection, title_lc: &str, changed_at: i64) -> Result<Option<Value>> {
    let row: Option<(i64, String, Option<String>)> = c
        .query_row("SELECT n.id, n.title, r.uid FROM md_notes n LEFT JOIN records r ON r.id=n.record_id WHERE n.title=?1", [title_lc], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional()?;
    let Some((id, title, ruid)) = row else { return Ok(None) };
    let mut s = c.prepare("SELECT created_at, author, content, instruction FROM md_note_versions WHERE note_id=?1 ORDER BY id")?;
    let versions: Vec<Value> = s
        .query_map([id], |r| Ok(json!({"created_at": r.get::<_, i64>(0)?, "author": r.get::<_, String>(1)?, "content": r.get::<_, String>(2)?, "instruction": r.get::<_, Option<String>>(3)?})))?
        .collect::<Result<_, _>>()?;
    Ok(Some(json!({"t": "note", "title": title, "record_uid": ruid, "versions": versions, "changed_at": changed_at})))
}

/// Notes edited in Obsidian are only in the file; keep that text as a version before syncing.
fn capture_outside_edits(st: &AppState) -> Result<()> {
    let notes: Vec<(i64, String, String)> = st.db.read(|c| {
        let mut s = c.prepare("SELECT n.id, n.path, (SELECT content FROM md_note_versions v WHERE v.note_id=n.id ORDER BY id DESC LIMIT 1) FROM md_notes n")?;
        let v = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, Option<String>>(2)?.unwrap_or_default())))?.collect::<Result<Vec<_>, _>>()?;
        Ok(v)
    })?;
    for (id, path, last) in notes {
        if let Ok(disk) = std::fs::read_to_string(&path) {
            if disk != last {
                st.db.write(|c| {
                    c.execute("INSERT INTO md_note_versions(note_id, created_at, author, content, instruction) VALUES(?1,?2,'user',?3,'Edited outside Mindcorpus')", params![id, now_ms(), disk])?;
                    Ok(())
                })?;
            }
        }
    }
    Ok(())
}

/// Write one patch with everything that changed since the last one. Returns the number of items.
fn export(st: &AppState) -> Result<usize> {
    let key = local_key(st).ok_or_else(|| anyhow!("no vault key"))?;
    let dir = sync_dir(st).ok_or_else(|| anyhow!("no sync folder"))?;
    if !dir.join("vault.json").exists() {
        bail!("the sync folder {} is not reachable", dir.display());
    }
    capture_outside_edits(st)?;
    let me = machine_id(st)?;
    let now = now_ms();
    let (items, fps) = st.db.read(|c| {
        let known: HashMap<String, String> = {
            let mut s = c.prepare("SELECT key, fingerprint FROM sync_state")?;
            let v = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
            v
        };
        let mut items = vec![];
        let mut fps = vec![];
        for (k, fp) in record_fingerprints(c)?.into_iter().chain(note_fingerprints(c)?) {
            if known.get(&k) == Some(&fp) {
                continue;
            }
            let item = if let Some(uid) = k.strip_prefix("rec:") { record_payload(c, uid, now)? } else { note_payload(c, &k[5..], now)? };
            if let Some(i) = item {
                items.push(i);
                fps.push((k, fp));
            }
        }
        Ok((items, fps))
    })?;
    if items.is_empty() {
        return Ok(0);
    }
    let n_items = items.len();
    let plain = serde_json::to_vec(&json!({"format": 1, "machine": me, "created_at": now, "items": items}))?;
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    z.write_all(&plain)?;
    let packed = z.finish()?;
    let ts = chrono::Utc::now().format("%Y%m%d%H%M%S%3f").to_string();
    let base = format!("patch-{ts}-{me}");
    // debug builds can use small pieces so the multi-piece path gets tested
    let piece = if cfg!(debug_assertions) { std::env::var("MINDCORPUS_SYNC_PIECE").ok().and_then(|x| x.parse().ok()).unwrap_or(PIECE) } else { PIECE };
    let pieces: Vec<&[u8]> = packed.chunks(piece.max(1024)).collect();
    let n = pieces.len();
    for (i, p) in pieces.iter().enumerate() {
        let aad = format!("{base}|{}|{n}", i + 1);
        let mut out = MAGIC.to_vec();
        out.extend(seal(&key, p, aad.as_bytes())?);
        write_atomic(&dir.join(format!("{base}-{}of{n}.bin", i + 1)), &out)?;
    }
    st.db.write(|c| {
        let tx = c.transaction()?;
        for (k, fp) in &fps {
            tx.execute("INSERT INTO sync_state(key, fingerprint, changed_at) VALUES(?1,?2,?3) ON CONFLICT(key) DO UPDATE SET fingerprint=excluded.fingerprint, changed_at=excluded.changed_at", params![k, fp, now])?;
        }
        tx.commit()?;
        Ok(())
    })?;
    set(st, "sync_last_export", &now.to_string())?;
    Ok(n_items)
}

// ---------------------------------------------------------------- import

fn local_changed_at(c: &Connection, key: &str) -> Result<Option<i64>> {
    Ok(c.query_row("SELECT changed_at FROM sync_state WHERE key=?1", [key], |r| r.get(0)).optional()?)
}

fn store_fp(c: &Connection, key: &str, changed_at: i64) -> Result<()> {
    let fp = if let Some(uid) = key.strip_prefix("rec:") {
        record_fingerprints_one(c, uid)?
    } else {
        note_fingerprints(c)?.into_iter().find(|(k, _)| k == key).map(|x| x.1)
    };
    if let Some(fp) = fp {
        c.execute("INSERT INTO sync_state(key, fingerprint, changed_at) VALUES(?1,?2,?3) ON CONFLICT(key) DO UPDATE SET fingerprint=excluded.fingerprint, changed_at=excluded.changed_at", params![key, fp, changed_at])?;
    }
    Ok(())
}

fn record_fingerprints_one(c: &Connection, uid: &str) -> Result<Option<String>> {
    Ok(c
        .query_row(
            "SELECT r.content_hash||'|'||r.deleted||'|'||IFNULL(r.project_id,'')||'|'||r.title||'|'||
               IFNULL((SELECT MAX(id) FROM entry_versions v WHERE v.record_id=r.id),'')||'|'||
               IFNULL((SELECT group_concat(tag_name||':'||schema_name||':'||status, ',') FROM entry_tags t WHERE t.record_id=r.id),'')
             FROM records r WHERE r.uid=?1",
            [uid],
            |r| r.get(0),
        )
        .optional()?)
}

fn s(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or("").to_string()
}
fn os(v: &Value, k: &str) -> Option<String> {
    v[k].as_str().map(String::from)
}

fn apply_record(c: &mut Connection, v: &Value) -> Result<bool> {
    let uid = s(v, "uid");
    let key = format!("rec:{uid}");
    let incoming_at = v["changed_at"].as_i64().unwrap_or(0);
    if local_changed_at(c, &key)?.is_some_and(|t| t > incoming_at) {
        return Ok(false); // ours is newer
    }
    let messages: Vec<crate::importers::Msg> = v["messages"]
        .as_array()
        .map(|a| a.iter().map(|m| crate::importers::Msg { role: s(m, "role"), text: s(m, "text"), ts: m["ts"].as_i64() }).collect())
        .unwrap_or_default();
    let p = crate::importers::Parsed {
        uid: uid.clone(),
        kind: s(v, "kind"),
        title: s(v, "title"),
        path: os(v, "path"),
        url: os(v, "url"),
        created_at: v["created_at"].as_i64(),
        updated_at: v["updated_at"].as_i64(),
        messages,
        body: s(v, "body"),
        meta: serde_json::from_str(v["meta"].as_str().unwrap_or("{}")).unwrap_or(json!({})),
        project_hint: None,
    };
    // a record the user deleted here may be brought back by a newer change elsewhere (deleted is only ever a flag)
    c.execute("UPDATE records SET deleted=0 WHERE uid=?1 AND deleted=2", [&uid])?;
    crate::brainx::SKIP_VERSIONING.with(|f| f.set(true));
    let r = crate::ingest::ingest(c, &s(v, "source_id"), &s(v, "source_kind"), &p);
    crate::brainx::SKIP_VERSIONING.with(|f| f.set(false));
    let (_, id) = r?;
    let tx = c.transaction()?;
    // versions: add the ones we do not have yet (matched on time, author and text)
    let have: HashSet<(i64, String, String)> = {
        let mut st = tx.prepare("SELECT created_at, author, body FROM entry_versions WHERE record_id=?1")?;
        let v = st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?, crate::util::hash_str(&r.get::<_, String>(2)?))))?.collect::<Result<_, _>>()?;
        v
    };
    for ver in v["versions"].as_array().into_iter().flatten() {
        let body = s(ver, "body");
        let k = (ver["created_at"].as_i64().unwrap_or(0), s(ver, "author"), crate::util::hash_str(&body));
        if !have.contains(&k) {
            tx.execute("INSERT INTO entry_versions(record_id, created_at, author, title, body, summary_of_change) VALUES(?1,?2,?3,?4,?5,?6)",
                params![id, k.0, k.1, os(ver, "title"), body, os(ver, "summary_of_change")])?;
        }
    }
    let pid = match v["project"].as_str() {
        Some(name) => Some(crate::ingest::get_or_create_project(&tx, name, "auto")?),
        None => None,
    };
    tx.execute("UPDATE records SET project_id=?1, project_origin=?2, deleted=?3, excluded_reason=?4 WHERE id=?5", params![pid, os(v, "project_origin"), v["deleted"].as_i64().unwrap_or(0), os(v, "excluded_reason"), id])?;
    for t in v["tags"].as_array().into_iter().flatten() {
        tx.execute(
            "INSERT INTO entry_tags(record_id, tag_name, schema_name, author, status, created_at, decided_at) VALUES(?1,?2,?3,?4,?5,?6,?7)
             ON CONFLICT(record_id, tag_name, schema_name) DO UPDATE SET author=excluded.author, status=excluded.status, decided_at=excluded.decided_at",
            params![id, s(t, "tag"), s(t, "schema"), s(t, "author"), s(t, "status"), t["created_at"].as_i64().unwrap_or(0), t["decided_at"].as_i64()],
        )?;
    }
    store_fp(&tx, &key, incoming_at)?;
    tx.commit()?;
    Ok(true)
}

fn apply_note(st: &AppState, c: &mut Connection, v: &Value) -> Result<bool> {
    let title = s(v, "title");
    let key = format!("note:{}", title.to_lowercase());
    let incoming_at = v["changed_at"].as_i64().unwrap_or(0);
    if local_changed_at(c, &key)?.is_some_and(|t| t > incoming_at) {
        return Ok(false);
    }
    let dir = crate::brainx::notes_dir(st);
    std::fs::create_dir_all(&dir)?;
    let tx = c.transaction()?;
    let rid: Option<i64> = match v["record_uid"].as_str() {
        Some(u) => tx.query_row("SELECT id FROM records WHERE uid=?1", [u], |r| r.get(0)).optional()?,
        None => None,
    };
    let existing: Option<(i64, String)> = tx.query_row("SELECT id, path FROM md_notes WHERE title=?1", [&title], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    let (nid, path) = match existing {
        Some(x) => x,
        None => {
            let mut p = dir.join(crate::brainx::file_name_for(&title));
            let mut n = 2;
            while p.exists() {
                p = dir.join(crate::brainx::file_name_for(&format!("{title} ({n})")));
                n += 1;
            }
            tx.execute("INSERT INTO md_notes(title, path, record_id, created_at, updated_at) VALUES(?1,?2,?3,?4,?4)", params![title, p.to_string_lossy(), rid, now_ms()])?;
            (tx.last_insert_rowid(), p.to_string_lossy().to_string())
        }
    };
    // keep text that was only in the file (edited outside the app) before it is replaced
    let last: Option<String> = tx.query_row("SELECT content FROM md_note_versions WHERE note_id=?1 ORDER BY id DESC LIMIT 1", [nid], |r| r.get(0)).optional()?;
    if let Ok(disk) = std::fs::read_to_string(&path) {
        if last.as_deref() != Some(disk.as_str()) {
            tx.execute("INSERT INTO md_note_versions(note_id, created_at, author, content, instruction) VALUES(?1,?2,'user',?3,'Edited outside Mindcorpus')", params![nid, now_ms(), disk])?;
        }
    }
    let have: HashSet<(i64, String, String)> = {
        let mut q = tx.prepare("SELECT created_at, author, content FROM md_note_versions WHERE note_id=?1")?;
        let v = q.query_map([nid], |r| Ok((r.get(0)?, r.get(1)?, crate::util::hash_str(&r.get::<_, String>(2)?))))?.collect::<Result<_, _>>()?;
        v
    };
    let mut vers: Vec<&Value> = v["versions"].as_array().map(|a| a.iter().collect()).unwrap_or_default();
    vers.sort_by_key(|x| x["created_at"].as_i64().unwrap_or(0));
    for ver in &vers {
        let content = s(ver, "content");
        let k = (ver["created_at"].as_i64().unwrap_or(0), s(ver, "author"), crate::util::hash_str(&content));
        if !have.contains(&k) {
            tx.execute("INSERT INTO md_note_versions(note_id, created_at, author, content, instruction) VALUES(?1,?2,?3,?4,?5)", params![nid, k.0, k.1, content, os(ver, "instruction")])?;
        }
    }
    // the file shows the newest version
    if let Some(latest) = vers.last() {
        let content = s(latest, "content");
        if last.as_deref() != Some(content.as_str()) {
            tx.execute("INSERT INTO md_note_versions(note_id, created_at, author, content, instruction) SELECT ?1, ?2, ?3, ?4, 'Newest version from sync' WHERE (SELECT content FROM md_note_versions WHERE note_id=?1 ORDER BY id DESC LIMIT 1) IS NOT ?4",
                params![nid, now_ms(), s(latest, "author"), content])?;
            write_atomic(Path::new(&path), content.as_bytes())?;
        }
    }
    tx.execute("UPDATE md_notes SET updated_at=?1 WHERE id=?2", params![now_ms(), nid])?;
    store_fp(&tx, &key, incoming_at)?;
    tx.commit()?;
    Ok(true)
}

/// Read and apply every complete patch from other machines that is not applied yet. Returns items applied.
fn import(st: &AppState) -> Result<usize> {
    let key = local_key(st).ok_or_else(|| anyhow!("no vault key"))?;
    let dir = sync_dir(st).ok_or_else(|| anyhow!("no sync folder"))?;
    let me = machine_id(st)?;
    let applied: HashSet<String> = st.db.read(|c| {
        let mut s = c.prepare("SELECT file FROM sync_applied")?;
        let v = s.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        Ok(v)
    })?;
    // base name → (n, pieces)
    let mut groups: BTreeMap<String, (usize, BTreeMap<usize, PathBuf>)> = BTreeMap::new();
    for e in std::fs::read_dir(&dir)?.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let Some(stem) = name.strip_prefix("patch-").and_then(|x| x.strip_suffix(".bin")) else { continue };
        let Some((base, part)) = stem.rsplit_once('-') else { continue };
        let Some((k, n)) = part.split_once("of") else { continue };
        let (Ok(k), Ok(n)) = (k.parse::<usize>(), n.parse::<usize>()) else { continue };
        let base = format!("patch-{base}");
        if base.ends_with(&format!("-{me}")) || applied.contains(&base) {
            continue;
        }
        let g = groups.entry(base).or_insert((n, BTreeMap::new()));
        g.1.insert(k, e.path());
    }
    let mut total = 0;
    for (base, (n, parts)) in groups {
        if parts.len() < n {
            continue; // still arriving
        }
        let mut packed = vec![];
        for (k, path) in &parts {
            let bytes = std::fs::read(path)?;
            if !bytes.starts_with(MAGIC) {
                bail!("{} is not a Mindcorpus patch", path.display());
            }
            let aad = format!("{base}|{k}|{n}");
            packed.extend(open(&key, &bytes[MAGIC.len()..], aad.as_bytes()).with_context(|| format!("could not read {base}"))?);
        }
        let mut plain = vec![];
        flate2::read::ZlibDecoder::new(&packed[..]).read_to_end(&mut plain)?;
        let patch: Value = serde_json::from_slice(&plain)?;
        let items = patch["items"].as_array().cloned().unwrap_or_default();
        let mut count = 0;
        for it in &items {
            let ok = st.db.write(|c| match it["t"].as_str() {
                Some("record") => apply_record(c, it),
                Some("note") => apply_note(st, c, it),
                _ => Ok(false),
            });
            match ok {
                Ok(true) => count += 1,
                Ok(false) => {}
                Err(e) => st.db.log("warn", Some("sync"), &format!("could not apply an item from {base}: {e:#}")),
            }
        }
        st.db.write(|c| {
            c.execute("INSERT OR REPLACE INTO sync_applied(file, applied_at, items) VALUES(?1,?2,?3)", params![base, now_ms(), count as i64])?;
            Ok(())
        })?;
        total += count;
    }
    if total > 0 {
        st.wake.notify_one(); // index the new text
    }
    set(st, "sync_last_import", &now_ms().to_string())?;
    Ok(total)
}

pub fn run_once(st: &AppState) -> Result<(usize, usize)> {
    let _g = RUN.lock().unwrap_or_else(|e| e.into_inner());
    // our own changes first, so their time is known before newer changes from elsewhere are compared
    let out = export(st)?;
    let inn = import(st)?;
    Ok((out, inn))
}

pub async fn worker(st: Arc<AppState>) {
    tokio::time::sleep(std::time::Duration::from_secs(10)).await;
    loop {
        if enabled(&st) && local_key(&st).is_some() {
            let s2 = st.clone();
            let r = tokio::task::spawn_blocking(move || run_once(&s2)).await;
            let msg = match r {
                Ok(Ok(_)) => String::new(),
                Ok(Err(e)) => format!("{e:#}"),
                Err(e) => e.to_string(),
            };
            if setting(&st, "sync_last_error").unwrap_or_default() != msg {
                if !msg.is_empty() {
                    st.db.log("warn", Some("sync"), &msg);
                }
                let _ = set(&st, "sync_last_error", &msg);
            }
        }
        tokio::time::sleep(std::time::Duration::from_secs(30)).await;
    }
}

pub fn status(st: &AppState) -> Result<Value> {
    let dir = sync_dir(st);
    let me = machine_id(st)?;
    let (mut mine, mut others, mut machines) = (0, 0, HashSet::new());
    if let Some(d) = &dir {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if let Some(stem) = n.strip_prefix("patch-") {
                let m = stem.split('-').nth(1).unwrap_or("").to_string();
                if m == me { mine += 1 } else { others += 1; machines.insert(m); }
            }
        }
    }
    let applied: i64 = st.db.read(|c| Ok(c.query_row("SELECT COUNT(*) FROM sync_applied", [], |r| r.get(0))?))?;
    let num = |k: &str| setting(st, k).and_then(|x| x.parse::<i64>().ok());
    Ok(json!({
        "enabled": enabled(st), "key_present": local_key(st).is_some(), "folder": setting(st, "sync_folder"), "sync_dir": dir.as_ref().map(|d| d.to_string_lossy()),
        "vault_present": dir.as_ref().is_some_and(|d| d.join("vault.json").exists()), "machine": me,
        "patches_mine": mine, "patches_others": others, "other_machines": machines.len(), "patches_applied": applied,
        "last_export": num("sync_last_export"), "last_import": num("sync_last_import"), "last_error": setting(st, "sync_last_error"),
    }))
}

// ---------------------------------------------------------------- HTTP

type S = State<Arc<AppState>>;
type R = Result<Json<Value>, crate::api::ApiError>;

#[derive(Deserialize)]
struct SetupBody {
    folder: String,
    #[serde(default)]
    passphrase: String,
    #[serde(default)]
    phrase: String,
    #[serde(default)]
    secret: String,
}
#[derive(Deserialize)]
struct EnableBody {
    enabled: bool,
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f).await?
}

async fn h_status(State(st): S) -> R {
    Ok(Json(status(&st)?))
}
async fn h_setup(State(st): S, Json(b): Json<SetupBody>) -> R {
    let s2 = st.clone();
    let words = blocking(move || setup(&s2, &b.folder, &b.passphrase)).await?;
    Ok(Json(json!({"ok": true, "recovery_words": words})))
}
async fn h_pair_start(State(st): S) -> R {
    let s2 = st.clone();
    Ok(Json(blocking(move || pair_start(&s2)).await?))
}
async fn h_pair_join(State(st): S, Json(b): Json<SetupBody>) -> R {
    let s2 = st.clone();
    blocking(move || pair_join(&s2, &b.folder, &b.phrase)).await?;
    let s3 = st.clone();
    let (_, n) = blocking(move || run_once(&s3)).await?;
    Ok(Json(json!({"ok": true, "applied": n})))
}
async fn h_restore(State(st): S, Json(b): Json<SetupBody>) -> R {
    let s2 = st.clone();
    blocking(move || restore(&s2, &b.folder, &b.secret)).await?;
    let s3 = st.clone();
    let (_, n) = blocking(move || run_once(&s3)).await?;
    Ok(Json(json!({"ok": true, "applied": n})))
}
async fn h_enable(State(st): S, Json(b): Json<EnableBody>) -> R {
    if b.enabled && local_key(&st).is_none() {
        return Err(anyhow!("set up sync first").into());
    }
    set(&st, "sync_enabled", if b.enabled { "1" } else { "0" })?;
    st.db.log("info", Some("sync"), if b.enabled { "Sync turned on" } else { "Sync turned off (nothing was deleted)" });
    Ok(Json(json!({"ok": true})))
}
async fn h_now(State(st): S) -> R {
    if !enabled(&st) {
        return Err(anyhow!("sync is off").into());
    }
    let s2 = st.clone();
    let (out, inn) = blocking(move || run_once(&s2)).await?;
    Ok(Json(json!({"ok": true, "sent": out, "received": inn})))
}
async fn h_words(State(st): S) -> R {
    Ok(Json(json!({"recovery_words": show_words(&st)?})))
}

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/sync/status", get(h_status))
        .route("/sync/setup", post(h_setup))
        .route("/sync/pair/start", post(h_pair_start))
        .route("/sync/pair/join", post(h_pair_join))
        .route("/sync/restore", post(h_restore))
        .route("/sync/enable", post(h_enable))
        .route("/sync/now", post(h_now))
        .route("/sync/words", post(h_words))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seal_open_and_words_roundtrip() {
        let k = random::<32>();
        let s = seal(&k, b"hello", b"aad").unwrap();
        assert_eq!(open(&k, &s, b"aad").unwrap(), b"hello");
        assert!(open(&k, &s, b"other").is_err());
        assert!(open(&random::<32>(), &s, b"aad").is_err());
        let w = words_for(&k).unwrap();
        assert_eq!(w.split(' ').count(), 24);
        assert_eq!(key_from_words(&w.to_uppercase()).unwrap(), k);
        let numbered: String = w.split(' ').enumerate().map(|(i, x)| format!("{}. {x}\n", i + 1)).collect();
        assert_eq!(key_from_words(&numbered).unwrap(), k);
    }
}
