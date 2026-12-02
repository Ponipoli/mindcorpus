//! SQLite storage: schema, migrations and a small connection pool.
use anyhow::Result;
use parking_lot::Mutex;
use rusqlite::{Connection, OpenFlags};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const SCHEMA_VERSION: i64 = 1;

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS file_state (path TEXT PRIMARY KEY, source_id TEXT NOT NULL, mtime INTEGER NOT NULL, size INTEGER NOT NULL, uid TEXT);
CREATE INDEX IF NOT EXISTS file_state_source ON file_state(source_id);

CREATE TABLE IF NOT EXISTS sources (
  id TEXT PRIMARY KEY,
  kind TEXT NOT NULL,            -- folder | claude_code | codex | antigravity | chatgpt_export | claude_export | gemini_takeout | chrome_bookmarks | capture
  name TEXT NOT NULL,
  path TEXT,
  enabled INTEGER NOT NULL DEFAULT 1,
  config TEXT NOT NULL DEFAULT '{}',
  created_at INTEGER NOT NULL,
  last_scan_at INTEGER,
  status TEXT NOT NULL DEFAULT 'idle',
  error TEXT
);

CREATE TABLE IF NOT EXISTS projects (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL,
  norm TEXT NOT NULL,
  description TEXT,
  status TEXT NOT NULL DEFAULT 'active',   -- active | paused | abandoned | done
  origin TEXT NOT NULL DEFAULT 'auto',     -- auto | user
  aliases TEXT NOT NULL DEFAULT '[]',
  summary TEXT,
  summary_model TEXT,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS projects_norm ON projects(norm);

CREATE TABLE IF NOT EXISTS records (
  id INTEGER PRIMARY KEY,
  uid TEXT NOT NULL UNIQUE,
  source_id TEXT NOT NULL,
  source_kind TEXT NOT NULL,
  kind TEXT NOT NULL,             -- conversation | document | code | note | bookmark | capture | image
  title TEXT NOT NULL,
  path TEXT,
  url TEXT,
  created_at INTEGER,             -- ms since epoch, NULL when unknown (never invented)
  updated_at INTEGER,
  indexed_at INTEGER NOT NULL,
  content_hash TEXT NOT NULL,
  size INTEGER NOT NULL DEFAULT 0,
  word_count INTEGER NOT NULL DEFAULT 0,
  project_id INTEGER REFERENCES projects(id) ON DELETE SET NULL,
  project_origin TEXT,            -- path | workspace | similarity | ai | user
  project_confidence REAL,
  summary TEXT,
  summary_model TEXT,
  status TEXT NOT NULL DEFAULT 'new',  -- new | embedded | processed | error
  ai_status TEXT NOT NULL DEFAULT 'pending', -- pending | done | skipped | error
  meta TEXT NOT NULL DEFAULT '{}',
  deleted INTEGER NOT NULL DEFAULT 0,
  embedding BLOB                  -- normalized record-level vector (mean of chunk vectors)
);
CREATE INDEX IF NOT EXISTS records_created ON records(created_at);
CREATE INDEX IF NOT EXISTS records_project ON records(project_id);
CREATE INDEX IF NOT EXISTS records_source ON records(source_id);
CREATE INDEX IF NOT EXISTS records_kind ON records(kind);
CREATE INDEX IF NOT EXISTS records_hash ON records(content_hash);
CREATE INDEX IF NOT EXISTS records_path ON records(path);

-- The original, unmodified content. AI summaries never overwrite this.
CREATE TABLE IF NOT EXISTS record_content (record_id INTEGER PRIMARY KEY REFERENCES records(id) ON DELETE CASCADE, body TEXT NOT NULL);

CREATE TABLE IF NOT EXISTS messages (
  id INTEGER PRIMARY KEY,
  record_id INTEGER NOT NULL REFERENCES records(id) ON DELETE CASCADE,
  idx INTEGER NOT NULL,
  role TEXT NOT NULL,
  ts INTEGER,
  text TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS messages_record ON messages(record_id, idx);

CREATE TABLE IF NOT EXISTS chunks (
  id INTEGER PRIMARY KEY,
  record_id INTEGER NOT NULL REFERENCES records(id) ON DELETE CASCADE,
  idx INTEGER NOT NULL,
  text TEXT NOT NULL,
  role TEXT,
  embedding BLOB,
  embed_model TEXT
);
CREATE INDEX IF NOT EXISTS chunks_record ON chunks(record_id);
CREATE INDEX IF NOT EXISTS chunks_pending ON chunks(embed_model);

CREATE VIRTUAL TABLE IF NOT EXISTS chunks_fts USING fts5(text, title, tokenize = 'porter unicode61 remove_diacritics 2');
CREATE VIRTUAL TABLE IF NOT EXISTS chunks_vocab USING fts5vocab(chunks_fts, 'row');

CREATE TABLE IF NOT EXISTS entities (
  id INTEGER PRIMARY KEY,
  kind TEXT NOT NULL,       -- topic | person | org | technology | product | concept
  name TEXT NOT NULL,
  norm TEXT NOT NULL,
  UNIQUE(kind, norm)
);
CREATE TABLE IF NOT EXISTS record_entities (
  record_id INTEGER NOT NULL REFERENCES records(id) ON DELETE CASCADE,
  entity_id INTEGER NOT NULL REFERENCES entities(id) ON DELETE CASCADE,
  weight REAL NOT NULL DEFAULT 1,
  origin TEXT NOT NULL,     -- heuristic | ai | user
  PRIMARY KEY(record_id, entity_id)
);
CREATE INDEX IF NOT EXISTS re_entity ON record_entities(entity_id);

CREATE TABLE IF NOT EXISTS memories (
  id INTEGER PRIMARY KEY,
  record_id INTEGER NOT NULL REFERENCES records(id) ON DELETE CASCADE,
  project_id INTEGER REFERENCES projects(id) ON DELETE SET NULL,
  kind TEXT NOT NULL,        -- decision | idea | task | question | goal | preference | fact | plan
  text TEXT NOT NULL,
  evidence TEXT,             -- verbatim quote from the source, verified to exist
  evidence_role TEXT,        -- user | assistant | document
  origin TEXT NOT NULL,      -- user_stated | ai_inferred
  confidence REAL NOT NULL,
  status TEXT NOT NULL DEFAULT 'active',  -- active | outdated | done | abandoned
  ts INTEGER,
  model TEXT,
  created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS memories_kind ON memories(kind);
CREATE INDEX IF NOT EXISTS memories_record ON memories(record_id);

CREATE TABLE IF NOT EXISTS links (
  src INTEGER NOT NULL REFERENCES records(id) ON DELETE CASCADE,
  dst INTEGER NOT NULL REFERENCES records(id) ON DELETE CASCADE,
  kind TEXT NOT NULL,        -- similar | duplicate | continues
  weight REAL NOT NULL,
  PRIMARY KEY(src, dst, kind)
);
CREATE INDEX IF NOT EXISTS links_dst ON links(dst);

CREATE TABLE IF NOT EXISTS audit (
  id INTEGER PRIMARY KEY,
  ts INTEGER NOT NULL,
  actor TEXT NOT NULL,       -- agent | user | system
  action TEXT NOT NULL,
  target TEXT NOT NULL,
  before TEXT,
  after TEXT,
  reason TEXT,
  undone INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS proposals (
  id INTEGER PRIMARY KEY,
  ts INTEGER NOT NULL,
  kind TEXT NOT NULL,        -- delete_duplicate | merge_projects
  payload TEXT NOT NULL,
  reason TEXT,
  status TEXT NOT NULL DEFAULT 'open'  -- open | accepted | rejected
);

CREATE TABLE IF NOT EXISTS activity (
  id INTEGER PRIMARY KEY,
  ts INTEGER NOT NULL,
  level TEXT NOT NULL,
  source TEXT,
  message TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS provider_log (
  id INTEGER PRIMARY KEY,
  ts INTEGER NOT NULL,
  provider TEXT NOT NULL,
  model TEXT NOT NULL,
  purpose TEXT NOT NULL,
  chars_sent INTEGER NOT NULL,
  record_ids TEXT NOT NULL DEFAULT '[]',
  external INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS chat_threads (id INTEGER PRIMARY KEY, title TEXT NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL);
-- What the assistant has learned about the user in chat (its own memory). origin: user_stated
-- (verified against the user's words in that chat) | ai_inferred (the assistant's interpretation).
CREATE TABLE IF NOT EXISTS notes (
  id INTEGER PRIMARY KEY,
  kind TEXT NOT NULL,
  text TEXT NOT NULL,
  origin TEXT NOT NULL,
  evidence TEXT,
  thread_id INTEGER,
  status TEXT NOT NULL DEFAULT 'active',
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS chat_messages (
  id INTEGER PRIMARY KEY,
  thread_id INTEGER NOT NULL REFERENCES chat_threads(id) ON DELETE CASCADE,
  role TEXT NOT NULL,
  text TEXT NOT NULL,
  citations TEXT NOT NULL DEFAULT '[]',
  ts INTEGER NOT NULL
);
"#;

pub fn open(path: &Path) -> Result<Connection> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(std::time::Duration::from_secs(30))?;
    conn.execute_batch(
        "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON; PRAGMA temp_store=MEMORY; PRAGMA cache_size=-64000;",
    )?;
    Ok(conn)
}

pub fn migrate(conn: &Connection) -> Result<()> {
    conn.execute_batch(SCHEMA)?;
    // Added 2026-11-20: what the chat AI did with its tools while writing an answer.
    if conn.prepare("SELECT steps FROM chat_messages LIMIT 0").is_err() {
        conn.execute_batch("ALTER TABLE chat_messages ADD COLUMN steps TEXT NOT NULL DEFAULT '[]'")?;
    }
    conn.execute(
        "INSERT OR IGNORE INTO settings(key,value) VALUES('schema_version', ?1)",
        [SCHEMA_VERSION.to_string()],
    )?;
    crate::brainx::migrate(conn)?;
    Ok(())
}

/// A writer connection guarded by a mutex plus a pool of reader connections.
/// WAL mode lets readers proceed while background indexing writes.
#[derive(Clone)]
pub struct Db {
    pub path: PathBuf,
    writer: Arc<Mutex<Connection>>,
    readers: Arc<Vec<Mutex<Connection>>>,
    next: Arc<std::sync::atomic::AtomicUsize>,
}

impl Db {
    pub fn open(path: &Path) -> Result<Db> {
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p)?;
        }
        let w = open(path)?;
        migrate(&w)?;
        let mut readers = Vec::new();
        for _ in 0..4 {
            readers.push(Mutex::new(open(path)?));
        }
        Ok(Db {
            path: path.to_path_buf(),
            writer: Arc::new(Mutex::new(w)),
            readers: Arc::new(readers),
            next: Arc::new(Default::default()),
        })
    }

    pub fn write<T>(&self, f: impl FnOnce(&mut Connection) -> Result<T>) -> Result<T> {
        let mut c = self.writer.lock();
        f(&mut c)
    }

    pub fn read<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let n = self.next.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % self.readers.len();
        // try any free reader first
        for i in 0..self.readers.len() {
            if let Some(c) = self.readers[(n + i) % self.readers.len()].try_lock() {
                return f(&c);
            }
        }
        let c = self.readers[n].lock();
        f(&c)
    }

    pub fn get_setting(&self, key: &str) -> Option<String> {
        self.read(|c| {
            Ok(c.query_row("SELECT value FROM settings WHERE key=?1", [key], |r| r.get::<_, String>(0)).ok())
        })
        .ok()
        .flatten()
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.write(|c| {
            c.execute(
                "INSERT INTO settings(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                [key, value],
            )?;
            Ok(())
        })
    }

    pub fn log(&self, level: &str, source: Option<&str>, msg: &str) {
        let _ = self.write(|c| {
            c.execute(
                "INSERT INTO activity(ts,level,source,message) VALUES(?1,?2,?3,?4)",
                rusqlite::params![crate::util::now_ms(), level, source, msg],
            )?;
            // keep activity bounded
            c.execute("DELETE FROM activity WHERE id < (SELECT MAX(id) - 5000 FROM activity)", [])?;
            Ok(())
        });
    }
}
