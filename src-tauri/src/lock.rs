//! App lock: at start-up and after inactivity the window shows only an unlock screen until the user
//! confirms with Windows Hello or the Mindcorpus password. Fully local; no account.
//!
//! This is a screen lock for the app window. The locked state lives here in the backend, so reloading the
//! window does not get past it. It does not encrypt the data on disk, and AI apps connected over MCP and the
//! browser extension keep working while the window is locked.
use crate::state::AppState;
use crate::util::now_ms;
use anyhow::{anyhow, bail, Result};
use argon2::password_hash::{rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering};
use std::sync::Arc;

static LOCKED: AtomicBool = AtomicBool::new(false);
static FAILS: AtomicU32 = AtomicU32::new(0);
static WAIT_UNTIL: AtomicI64 = AtomicI64::new(0);

fn enabled(st: &AppState) -> bool {
    st.db.get_setting("lock_password_hash").is_some_and(|s| !s.is_empty())
}
fn hello_on(st: &AppState) -> bool {
    st.db.get_setting("lock_hello").as_deref() == Some("1")
}
fn idle_min(st: &AppState) -> i64 {
    st.db.get_setting("lock_idle_min").and_then(|s| s.parse().ok()).unwrap_or(10)
}

/// Called once at start-up: an enabled lock starts locked.
pub fn init(st: &AppState) {
    LOCKED.store(enabled(st), Ordering::SeqCst);
}

fn hash(pw: &str) -> Result<String> {
    let salt = SaltString::generate(&mut OsRng);
    Ok(argon2::Argon2::default().hash_password(pw.as_bytes(), &salt).map_err(|e| anyhow!("{e}"))?.to_string())
}

fn check_password(st: &AppState, pw: &str) -> Result<bool> {
    let now = now_ms();
    let wait = WAIT_UNTIL.load(Ordering::SeqCst);
    if now < wait {
        bail!("too many wrong tries; wait {} s", (wait - now) / 1000 + 1);
    }
    let stored = st.db.get_setting("lock_password_hash").unwrap_or_default();
    let ok = PasswordHash::new(&stored).map(|h| argon2::Argon2::default().verify_password(pw.as_bytes(), &h).is_ok()).unwrap_or(false);
    if ok {
        FAILS.store(0, Ordering::SeqCst);
    } else {
        let f = FAILS.fetch_add(1, Ordering::SeqCst) + 1;
        if f >= 5 {
            // 30 s, then 60, 120 … up to 15 min
            let secs = (30i64 << (f - 5).min(5)).min(900);
            WAIT_UNTIL.store(now + secs * 1000, Ordering::SeqCst);
        }
    }
    Ok(ok)
}

// ---------------------------------------------------------------- Windows Hello

/// WinRT needs COM on the calling thread (a tokio worker thread has none).
#[cfg(windows)]
fn com_init() {
    unsafe {
        let _ = windows::Win32::System::WinRT::RoInitialize(windows::Win32::System::WinRT::RO_INIT_MULTITHREADED);
    }
}

#[cfg(windows)]
pub fn hello_state() -> Result<String> {
    use windows::Security::Credentials::UI::UserConsentVerifier;
    com_init();
    use windows::Security::Credentials::UI::UserConsentVerifierAvailability as A;
    let a = UserConsentVerifier::CheckAvailabilityAsync()?.join()?;
    Ok(match a {
        A::Available => "Available",
        A::DeviceNotPresent => "DeviceNotPresent",
        A::NotConfiguredForUser => "NotConfiguredForUser",
        A::DisabledByPolicy => "DisabledByPolicy",
        A::DeviceBusy => "DeviceBusy",
        _ => "Unknown",
    }
    .to_string())
}

#[cfg(windows)]
pub fn hello_available() -> bool {
    match hello_state() {
        Ok(s) => s == "Available",
        Err(_) => false,
    }
}
#[cfg(not(windows))]
pub fn hello_available() -> bool {
    false
}
#[cfg(not(windows))]
pub fn hello_state() -> Result<String> {
    Ok("not Windows".into())
}

/// Shows the Windows Hello prompt (face, fingerprint or PIN) over the main window. Blocks until answered.
#[cfg(windows)]
fn hello_verify() -> Result<bool> {
    use windows::Security::Credentials::UI::{UserConsentVerificationResult, UserConsentVerifier};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::WinRT::IUserConsentVerifierInterop;
    com_init();
    let msg = windows_core::HSTRING::from("Unlock Mindcorpus");
    let hwnd = crate::main_window_hwnd();
    let result = match hwnd {
        Some(h) => {
            let interop = windows_core::factory::<UserConsentVerifier, IUserConsentVerifierInterop>()?;
            let op: windows_future::IAsyncOperation<UserConsentVerificationResult> = unsafe { interop.RequestVerificationForWindowAsync(HWND(h as _), &msg)? };
            op.join()?
        }
        None => UserConsentVerifier::RequestVerificationAsync(&msg)?.join()?,
    };
    Ok(result == UserConsentVerificationResult::Verified)
}
#[cfg(not(windows))]
fn hello_verify() -> Result<bool> {
    bail!("Windows Hello is only available on Windows")
}

// ---------------------------------------------------------------- HTTP

type S = State<Arc<AppState>>;
type R = Result<Json<Value>, crate::api::ApiError>;

#[derive(Deserialize, Default)]
struct Body {
    #[serde(default)]
    password: String,
    #[serde(default)]
    new_password: String,
    #[serde(default)]
    hello: Option<bool>,
    #[serde(default)]
    idle_min: Option<i64>,
}

fn status_json(st: &AppState) -> Value {
    json!({"enabled": enabled(st), "locked": LOCKED.load(Ordering::SeqCst) && enabled(st), "hello": hello_on(st), "idle_min": idle_min(st)})
}

async fn h_status(State(st): S) -> R {
    Ok(Json(status_json(&st)))
}
async fn h_hello_available() -> R {
    let s = tokio::task::spawn_blocking(hello_state).await.map_err(|e| anyhow!("{e}"))?;
    let detail = match &s { Ok(x) => x.clone(), Err(e) => format!("error: {e}") };
    Ok(Json(json!({"available": s.is_ok_and(|x| x == "Available"), "detail": detail})))
}

/// Turn the lock on, or change its settings. Changing an existing lock needs the current password.
async fn h_setup(State(st): S, Json(b): Json<Body>) -> R {
    let st2 = st.clone();
    let out = tokio::task::spawn_blocking(move || -> Result<Value> {
        if enabled(&st2) && !check_password(&st2, &b.password)? {
            bail!("current password is wrong");
        }
        if !b.new_password.is_empty() {
            if b.new_password.chars().count() < 6 {
                bail!("use a password of at least 6 characters");
            }
            st2.db.set_setting("lock_password_hash", &hash(&b.new_password)?)?;
        } else if !enabled(&st2) {
            bail!("choose a password (it also works when Windows Hello is not available)");
        }
        if let Some(h) = b.hello {
            if h && !hello_available() {
                bail!("Windows Hello is not set up on this computer (Windows Settings → Accounts → Sign-in options)");
            }
            st2.db.set_setting("lock_hello", if h { "1" } else { "0" })?;
        }
        if let Some(m) = b.idle_min {
            st2.db.set_setting("lock_idle_min", &m.clamp(1, 240).to_string())?;
        }
        st2.db.log("info", Some("lock"), "App lock settings changed");
        Ok(status_json(&st2))
    })
    .await
    .map_err(|e| anyhow!("{e}"))??;
    Ok(Json(out))
}

async fn h_disable(State(st): S, Json(b): Json<Body>) -> R {
    let st2 = st.clone();
    tokio::task::spawn_blocking(move || -> Result<()> {
        if !check_password(&st2, &b.password)? {
            bail!("password is wrong");
        }
        st2.db.set_setting("lock_password_hash", "")?;
        st2.db.set_setting("lock_hello", "0")?;
        LOCKED.store(false, Ordering::SeqCst);
        st2.db.log("info", Some("lock"), "App lock turned off");
        Ok(())
    })
    .await
    .map_err(|e| anyhow!("{e}"))??;
    Ok(Json(status_json(&st)))
}

async fn h_lock(State(st): S) -> R {
    if enabled(&st) {
        LOCKED.store(true, Ordering::SeqCst);
    }
    Ok(Json(status_json(&st)))
}

async fn h_unlock(State(st): S, Json(b): Json<Body>) -> R {
    let st2 = st.clone();
    let ok = tokio::task::spawn_blocking(move || -> Result<bool> {
        if b.hello == Some(true) {
            if !hello_on(&st2) {
                bail!("Windows Hello is not turned on for Mindcorpus");
            }
            hello_verify()
        } else {
            check_password(&st2, &b.password)
        }
    })
    .await
    .map_err(|e| anyhow!("{e}"))??;
    if !ok {
        return Err(anyhow!("not unlocked").into());
    }
    LOCKED.store(false, Ordering::SeqCst);
    Ok(Json(status_json(&st)))
}

pub fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/lock/status", get(h_status))
        .route("/lock/hello", get(h_hello_available))
        .route("/lock/setup", post(h_setup))
        .route("/lock/disable", post(h_disable))
        .route("/lock/lock", post(h_lock))
        .route("/lock/unlock", post(h_unlock))
}
