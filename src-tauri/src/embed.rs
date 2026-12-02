//! Built-in text embeddings (no Ollama, no cloud). A small quantized BGE model runs in-process
//! through ONNX Runtime on a couple of CPU threads, so indexing never uploads the archive and
//! never saturates the machine.
use anyhow::{anyhow, Result};
use fastembed::{EmbeddingModel, TextEmbedding, TextInitOptions};
use once_cell::sync::OnceCell;
use parking_lot::Mutex;
use std::path::PathBuf;

/// Stored next to every vector; vectors from any other model are rebuilt on start.
pub const MODEL: &str = "bge-small-en-v1.5-q";
/// BGE asks for this instruction on queries (not on passages).
const QUERY_PREFIX: &str = "Represent this sentence for searching relevant passages: ";

static CACHE_DIR: OnceCell<PathBuf> = OnceCell::new();
static MODEL_CELL: OnceCell<Mutex<TextEmbedding>> = OnceCell::new();
/// Questions get their own instance so they never wait behind a background indexing batch.
static QUERY_CELL: OnceCell<Mutex<TextEmbedding>> = OnceCell::new();

pub fn set_cache_dir(dir: PathBuf) {
    let _ = CACHE_DIR.set(dir);
}

/// Threads used for embedding: at most 2, so the rest of the PC stays responsive.
fn threads() -> usize {
    let n = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    (n / 4).clamp(1, 2)
}

fn model() -> Result<&'static Mutex<TextEmbedding>> {
    load(&MODEL_CELL, threads())
}
fn query_model() -> Result<&'static Mutex<TextEmbedding>> {
    load(&QUERY_CELL, 1)
}
fn load(cell: &'static OnceCell<Mutex<TextEmbedding>>, n_threads: usize) -> Result<&'static Mutex<TextEmbedding>> {
    cell.get_or_try_init(|| {
        let dir = CACHE_DIR.get().cloned().unwrap_or_else(|| std::env::temp_dir().join("mindcorpus-models"));
        std::fs::create_dir_all(&dir)?;
        let m = TextEmbedding::try_new(
            TextInitOptions::new(EmbeddingModel::BGESmallENV15Q)
                .with_cache_dir(dir)
                .with_intra_threads(n_threads)
                .with_max_length(512)
                .with_show_download_progress(false),
        )
        .map_err(|e| anyhow!("embedding model failed to load: {e}"))?;
        Ok(Mutex::new(m))
    })
}

fn run(texts: Vec<String>) -> Result<Vec<Vec<f32>>> {
    run_with(model()?, texts)
}
fn run_with(m: &Mutex<TextEmbedding>, texts: Vec<String>) -> Result<Vec<Vec<f32>>> {
    let mut out = m.lock().embed(&texts, Some(16)).map_err(|e| anyhow!("embedding failed: {e}"))?;
    for v in &mut out {
        crate::util::normalize(v);
    }
    Ok(out)
}

/// Embed stored passages (runs on a blocking thread).
pub async fn passages(texts: Vec<String>) -> Result<Vec<Vec<f32>>> {
    tokio::task::spawn_blocking(move || run(texts)).await?
}

/// Embed a search query.
pub async fn query(q: &str) -> Result<Vec<f32>> {
    let t = format!("{QUERY_PREFIX}{q}");
    let mut v = tokio::task::spawn_blocking(move || run_with(query_model()?, vec![t])).await??;
    v.pop().ok_or_else(|| anyhow!("no vector"))
}

// ---------- load control ----------
static LOW_POWER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

pub fn set_power_mode(mode: &str) {
    LOW_POWER.store(mode != "balanced", std::sync::atomic::Ordering::Relaxed);
}
pub fn low_power() -> bool {
    LOW_POWER.load(std::sync::atomic::Ordering::Relaxed)
}
/// Pause between embedding batches: in low-power mode the worker runs roughly a third of the time.
pub fn batch_pause_ms() -> u64 {
    if low_power() { 1500 } else { 150 }
}

/// Load the question model in the background at startup so the first search is quick.
pub fn warm_up() {
    std::thread::spawn(|| {
        let _ = query_model();
    });
}
