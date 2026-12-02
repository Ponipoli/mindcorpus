//! Shared application state used by the HTTP API, Tauri shell and background workers.
use crate::ai::Config;
use crate::db::Db;
use crate::search::{SharedIndex, VectorIndex};
use parking_lot::{Mutex, RwLock};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::Notify;

pub struct AppState {
    pub db: Db,
    pub data_dir: PathBuf,
    pub cfg: RwLock<Config>,
    pub index: SharedIndex,
    pub wake: Notify,
    pub paused: Mutex<HashSet<String>>,
    pub progress: Mutex<HashMap<String, String>>,
    pub embed_status: Mutex<String>,
    pub ai_status: Mutex<String>,
    pub agent_status: Mutex<String>,
    pub token: String,
}

impl AppState {
    pub fn open(data_dir: PathBuf) -> anyhow::Result<Arc<AppState>> {
        std::fs::create_dir_all(&data_dir)?;
        let db = Db::open(&data_dir.join("mindcorpus.db"))?;
        let cfg = Config::load(&db);
        // Vectors made by any other embedding model (the old Ollama one) are rebuilt with the built-in model.
        db.write(|c| {
            let stale: i64 = c.query_row("SELECT COUNT(*) FROM chunks WHERE embedding IS NOT NULL AND COALESCE(embed_model,'') != ?1", [crate::embed::MODEL], |r| r.get(0))?;
            if stale > 0 {
                c.execute("UPDATE chunks SET embedding=NULL, embed_model=NULL WHERE COALESCE(embed_model,'') != ?1", [crate::embed::MODEL])?;
                c.execute("UPDATE records SET embedding=NULL, status='new' WHERE deleted=0", [])?;
                c.execute("DELETE FROM links WHERE kind IN ('similar','duplicate')", [])?;
            }
            Ok(())
        })?;
        let index = VectorIndex::load(&db)?;
        let paused: HashSet<String> = db.get_setting("paused_sources").and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        // A per-install API token: the local API rejects requests without it, so web pages
        // open in a browser cannot read the archive through localhost.
        let token_path = data_dir.join("api_token");
        let token = match std::fs::read_to_string(&token_path) {
            Ok(t) if t.trim().len() >= 32 => t.trim().to_string(),
            _ => {
                let t = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
                std::fs::write(&token_path, &t)?;
                t
            }
        };
        // Sources that were mid-scan when the app last stopped are reset (crash recovery).
        db.write(|c| {
            c.execute("UPDATE sources SET status='idle' WHERE status='scanning'", [])?;
            Ok(())
        })?;
        Ok(Arc::new(AppState {
            db,
            data_dir,
            cfg: RwLock::new(cfg),
            index: Arc::new(RwLock::new(index)),
            wake: Notify::new(),
            paused: Mutex::new(paused),
            progress: Mutex::new(HashMap::new()),
            embed_status: Mutex::new("starting".into()),
            ai_status: Mutex::new("starting".into()),
            agent_status: Mutex::new("idle".into()),
            token,
        }))
    }

    pub fn config(&self) -> Config {
        self.cfg.read().clone()
    }

    pub fn is_paused(&self, id: &str) -> bool {
        self.paused.lock().contains(id)
    }

    pub fn set_paused(&self, id: &str, p: bool) {
        let mut s = self.paused.lock();
        if p {
            s.insert(id.to_string());
        } else {
            s.remove(id);
        }
        let _ = self.db.set_setting("paused_sources", &serde_json::to_string(&*s).unwrap_or_default());
    }

    pub fn wake_workers(&self) {
        self.wake.notify_waiters();
    }

    pub async fn sleep_until_woken(&self, secs: u64) {
        let _ = tokio::time::timeout(std::time::Duration::from_secs(secs), self.wake.notified()).await;
    }
}

pub fn default_data_dir() -> PathBuf {
    if let Ok(d) = std::env::var("MINDCORPUS_DATA") {
        return PathBuf::from(d);
    }
    dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".")).join("Mindcorpus")
}
