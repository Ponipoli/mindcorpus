pub mod agent;
pub mod ai;
pub mod api;
pub mod chat;
pub mod connect;
pub mod db;
pub mod embed;
pub mod importers;
pub mod indexer;
pub mod mcp;
pub mod brainx;
pub mod stamps;
pub mod apix;
pub mod sync;
pub mod lock;
pub mod ingest;
pub mod memory;
pub mod search;
pub mod state;
pub mod util;

use state::AppState;
use std::path::PathBuf;
use std::sync::Arc;

pub struct Backend {
    pub state: Arc<AppState>,
    pub port: u16,
    /// Exclusive OS lock on the data folder, held for the life of the process (released by Windows
    /// even if the process crashes). A second copy can never open the same database.
    _lock: std::fs::File,
}

pub const ALREADY_RUNNING: &str = "Mindcorpus is already running for this data folder";

fn instance_lock(dir: &std::path::Path) -> anyhow::Result<std::fs::File> {
    std::fs::create_dir_all(dir)?;
    let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir.join("instance.lock"))?;
    match f.try_lock() {
        Ok(()) => Ok(f),
        Err(std::fs::TryLockError::WouldBlock) => Err(anyhow::anyhow!(ALREADY_RUNNING)),
        Err(std::fs::TryLockError::Error(e)) => Err(e.into()),
    }
}

/// Apply a staged restore before the database is opened.
fn apply_pending_restore(dir: &std::path::Path) {
    let pending = dir.join("restore-pending.db");
    if pending.exists() {
        let db = dir.join("mindcorpus.db");
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let _ = std::fs::rename(&db, dir.join(format!("mindcorpus.before-restore-{stamp}.db")));
        let _ = std::fs::remove_file(dir.join("mindcorpus.db-wal"));
        let _ = std::fs::remove_file(dir.join("mindcorpus.db-shm"));
        let _ = std::fs::rename(&pending, &db);
    }
}

pub static DB_HEALTH: parking_lot::RwLock<String> = parking_lot::RwLock::new(String::new());

fn db_health_and_backup(st: &state::AppState) {
    let check: anyhow::Result<String> = st.db.read(|c| Ok(c.query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0))?));
    let ok = matches!(&check, Ok(s) if s == "ok");
    *DB_HEALTH.write() = match &check {
        Ok(s) if s == "ok" => "ok".into(),
        Ok(s) => format!("damaged: {}", s.lines().next().unwrap_or("")),
        Err(e) => format!("damaged: {e}"),
    };
    if !ok {
        st.db.log("error", Some("app"), &format!("Database check failed ({}). Your automatic backups are in {}", DB_HEALTH.read(), st.data_dir.join("backups").display()));
        return; // never overwrite good backups with a damaged copy
    }
    let dir = st.data_dir.join("backups");
    let _ = std::fs::create_dir_all(&dir);
    let mut autos: Vec<std::path::PathBuf> = std::fs::read_dir(&dir).map(|r| r.flatten().map(|e| e.path()).filter(|p| p.file_name().map(|n| n.to_string_lossy().starts_with("auto-")).unwrap_or(false)).collect()).unwrap_or_default();
    autos.sort();
    let fresh = autos.last().and_then(|p| p.metadata().ok()).and_then(|m| m.modified().ok()).map(|t| t.elapsed().map(|e| e.as_secs() < 20 * 3600).unwrap_or(false)).unwrap_or(false);
    if fresh {
        return;
    }
    let out = dir.join(format!("auto-{}.db", chrono::Local::now().format("%Y%m%d-%H%M")));
    let res: anyhow::Result<()> = st.db.read(|c| {
        c.execute("VACUUM INTO ?1", [out.to_string_lossy()])?;
        Ok(())
    });
    match res {
        Ok(()) => {
            autos.push(out);
            autos.sort();
            while autos.len() > 3 {
                let _ = std::fs::remove_file(autos.remove(0));
            }
        }
        Err(e) => st.db.log("warn", Some("app"), &format!("automatic backup failed: {e}")),
    }
}

/// Start storage, the local API and all background workers. Must be called inside a tokio runtime.
pub async fn start_backend(data_dir: PathBuf) -> anyhow::Result<Backend> {
    // First, before anything touches the database: two copies on one database damaged it twice (2026-11-23).
    let lock = instance_lock(&data_dir)?;
    apply_pending_restore(&data_dir);
    crate::embed::set_cache_dir(data_dir.join("models"));
    crate::embed::warm_up();
    let st = AppState::open(data_dir.clone())?;
    let mut listener = None;
    let preferred: u16 = std::env::var("MINDCORPUS_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(47821);
    for port in preferred..preferred + 20 {
        if let Ok(l) = tokio::net::TcpListener::bind(("127.0.0.1", port)).await {
            listener = Some((l, port));
            break;
        }
    }
    let (listener, port) = listener.ok_or_else(|| anyhow::anyhow!("no free local port for the API"))?;
    st.db.set_setting("api_port", &port.to_string())?;
    std::fs::write(data_dir.join("api_port"), port.to_string())?;
    let app = api::router(st.clone());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    tokio::spawn(indexer::embed_worker(st.clone()));
    tokio::spawn(memory::process_worker(st.clone()));
    tokio::spawn(memory::agent_worker(st.clone()));
    tokio::spawn(stamps::worker(st.clone()));
    tokio::spawn(sync::worker(st.clone()));
    lock::init(&st);
    indexer::start_watcher(st.clone());
    let s2 = st.clone();
    std::thread::spawn(move || indexer::scan_all(&s2));
    // periodic full rescan catches anything the watcher missed (e.g. while the app was closed)
    let s3 = st.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_secs(30 * 60));
        indexer::scan_all(&s3);
    });
    // Health check + daily automatic backup (newest 3 kept), so damage is noticed and recoverable.
    let s4 = st.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(90));
        loop {
            db_health_and_backup(&s4);
            std::thread::sleep(std::time::Duration::from_secs(6 * 3600));
        }
    });
    st.db.log("info", Some("app"), &format!("Mindcorpus started; API on 127.0.0.1:{port}; {} vectors loaded", st.index.read().len()));
    Ok(Backend { state: st, port, _lock: lock })
}

#[derive(serde::Serialize, Clone)]
struct ApiInfo {
    base: String,
    token: String,
}

#[tauri::command]
fn api_info(info: tauri::State<'_, ApiInfo>) -> ApiInfo {
    info.inner().clone()
}

#[tauri::command]
fn open_capture(app: tauri::AppHandle) {
    show_capture(&app);
}

fn show_capture(app: &tauri::AppHandle) {
    show_capture_window(app, "capture", "index.html#/capture", "Quick capture");
}

/// Win+Shift+N: one line straight into today's daily note.
const DAILY_SHORTCUT: &str = "Super+Shift+N";

fn show_capture_window(app: &tauri::AppHandle, label: &str, url: &str, title: &str) {
    use tauri::Manager;
    if let Some(w) = app.get_webview_window(label) {
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }
    let _ = tauri::WebviewWindowBuilder::new(app, label, tauri::WebviewUrl::App(url.into()))
        // must match the main window's browser args (one WebView2 environment)
        .additional_browser_args("--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --force_high_performance_gpu")
        .title(title)
        .inner_size(560.0, 360.0)
        .resizable(false)
        .always_on_top(true)
        .decorations(true)
        .center()
        .build();
}

static APP: std::sync::OnceLock<tauri::AppHandle> = std::sync::OnceLock::new();

/// Native handle of the main window, for system dialogs (Windows Hello) that must sit on top of it.
pub fn main_window_hwnd() -> Option<isize> {
    #[cfg(windows)]
    {
        use tauri::Manager;
        let w = APP.get()?.get_webview_window("main")?;
        return w.hwnd().ok().map(|h| h.0 as isize);
    }
    #[allow(unreachable_code)]
    None
}

/// Bring the main window forward (used when Mindcorpus is opened a second time).
pub fn show_main_window() -> bool {
    use tauri::Manager;
    match APP.get().and_then(|a| a.get_webview_window("main")) {
        Some(w) => {
            // On Wayland an already-mapped window cannot raise itself without an activation token.
            // Re-mapping it (hide, then show) makes the compositor present it again like a new window,
            // so clicking the desktop icon or the tray item actually brings Mindcorpus to the front.
            #[cfg(all(unix, not(target_os = "macos")))]
            {
                let _ = w.hide();
            }
            let _ = w.show();
            let _ = w.unminimize();
            let _ = w.set_focus();
            true
        }
        None => false,
    }
}

/// Is a Mindcorpus instance already serving this data folder? Returns its address.
async fn running_instance(data_dir: &std::path::Path) -> Option<(String, String)> {
    let port = std::fs::read_to_string(data_dir.join("api_port")).ok()?;
    let token = std::fs::read_to_string(data_dir.join("api_token")).ok()?;
    let base = format!("http://127.0.0.1:{}", port.trim());
    let http = reqwest::Client::new();
    let r = http.get(format!("{base}/api/status")).header("x-mc-token", token.trim()).timeout(std::time::Duration::from_secs(2)).send().await.ok()?;
    r.status().is_success().then(|| (base, token.trim().to_string()))
}

/// The app cannot start (usually a damaged database): say so instead of vanishing, and write it down.
fn show_start_error(e: &anyhow::Error) {
    let dir = state::default_data_dir();
    let text = format!(
        "Mindcorpus could not start:\n\n{e:#}\n\nYour data folder is {}\nAutomatic backups are in {}\n\nNothing has been deleted.",
        dir.display(),
        dir.join("backups").display()
    );
    let _ = std::fs::write(dir.join("startup-error.txt"), format!("{}\n{text}\n", chrono::Local::now().to_rfc3339()));
    rfd::MessageDialog::new().set_title("Mindcorpus").set_description(&text).set_level(rfd::MessageLevel::Error).show();
}

pub fn run() {
    use tauri::Manager;
    let background = std::env::args().any(|a| a == "--background");
    let data_dir = state::default_data_dir();
    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    // Already running (e.g. in the tray): the data-folder lock in start_backend refuses a second copy,
    // whether or not the first one is answering quickly. Ask the running one to show its window.
    let backend = match rt.block_on(start_backend(data_dir.clone())) {
        Ok(b) => b,
        Err(e) if e.to_string() == ALREADY_RUNNING => {
            if !background {
                for _ in 0..20 {
                    if let Some((base, token)) = rt.block_on(running_instance(&data_dir)) {
                        let _ = rt.block_on(async move { reqwest::Client::new().post(format!("{base}/api/window/show")).header("x-mc-token", token).timeout(std::time::Duration::from_secs(5)).send().await });
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(500));
                }
            }
            return;
        }
        Err(e) => {
            show_start_error(&e);
            return;
        }
    };
    let info = ApiInfo { base: format!("http://127.0.0.1:{}", backend.port), token: backend.state.token.clone() };
    let shortcut = backend.state.config().capture_shortcut;

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|_app, _, _| {
            show_main_window();
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, sc, ev| {
                    if ev.state == tauri_plugin_global_shortcut::ShortcutState::Pressed {
                        let daily = DAILY_SHORTCUT.parse::<tauri_plugin_global_shortcut::Shortcut>().map(|d| d.id() == sc.id()).unwrap_or(false);
                        if daily {
                            show_capture_window(app, "daily", "index.html#/capture/daily", "Add to today's note");
                        } else {
                            show_capture(app);
                        }
                    }
                })
                .build(),
        )
        .manage(info)
        .invoke_handler(tauri::generate_handler![api_info, open_capture])
        .setup(move |app| {
            use tauri::menu::{Menu, MenuItem};
            let _ = APP.set(app.handle().clone());
            // Started by another AI app (`--background`): stay in the tray until the user opens it.
            if !background {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.show();
                }
            }
            use tauri::tray::TrayIconBuilder;
            use tauri_plugin_global_shortcut::GlobalShortcutExt;
            if let Err(e) = app.global_shortcut().register(shortcut.as_str()) {
                eprintln!("could not register capture shortcut {shortcut}: {e}");
            }
            if let Err(e) = app.global_shortcut().register(DAILY_SHORTCUT) {
                eprintln!("could not register daily-note shortcut {DAILY_SHORTCUT}: {e}");
            }
            let show = MenuItem::with_id(app, "show", "Open Mindcorpus", true, None::<&str>)?;
            let cap = MenuItem::with_id(app, "capture", "Quick capture", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit (stops indexing)", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show, &cap, &quit])?;
            let mut tray = TrayIconBuilder::new().menu(&menu).tooltip("Mindcorpus — indexing in the background").on_menu_event(|app, e| match e.id.as_ref() {
                "show" => {
                    show_main_window();
                }
                "capture" => show_capture(app),
                "quit" => app.exit(0),
                _ => {}
            });
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            tray.build(app)?;
            Ok(())
        })
        .on_window_event(|w, e| {
            // Closing the main window keeps the indexer running in the tray.
            if let tauri::WindowEvent::CloseRequested { api, .. } = e {
                if w.label() == "main" {
                    let _ = w.hide();
                    api.prevent_close();
                } else {
                    let _ = w.hide();
                    api.prevent_close();
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running Mindcorpus");
    drop(rt);
}

#[cfg(test)]
mod tests {
    #[test]
    fn second_copy_cannot_take_the_data_folder() {
        let dir = std::env::temp_dir().join(format!("mc-lock-{}", std::process::id()));
        let first = super::instance_lock(&dir).expect("first lock");
        let second = super::instance_lock(&dir);
        assert_eq!(second.err().map(|e| e.to_string()).as_deref(), Some(super::ALREADY_RUNNING));
        drop(first);
        assert!(super::instance_lock(&dir).is_ok(), "lock is free again once the first copy exits");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
