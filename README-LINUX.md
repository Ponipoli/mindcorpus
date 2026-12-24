# Mindcorpus on Linux

Linux support for [Mindcorpus](README.md), tested on Ubuntu 24.04 (GNOME / Wayland, Node 22, Rust 1.97).

## Install

```bash
git clone https://github.com/Ponipoli/mindcorpus.git
cd mindcorpus
scripts/install-linux.sh
```

The script builds the UI and the Rust/Tauri backend and installs:

- `~/.local/bin/mindcorpus` (binary)
- `~/.local/share/applications/mindcorpus.desktop` + icons in `~/.local/share/icons/hicolor`

Launch it from the application menu or with `mindcorpus`.

### Build dependencies

Debian/Ubuntu (standard Tauri prerequisites):

```bash
sudo apt-get install -y libwebkit2gtk-4.1-dev libayatana-appindicator3-dev libxdo-dev libssl-dev build-essential
```

Without root, `scripts/install-linux.sh` downloads the missing `-dev` packages with
`apt-get download` and unpacks them into `~/.local/share/mindcorpus/devroot` (a private
sysroot; nothing in `/usr` is touched). If you prefer to do it by hand:

```bash
mkdir -p /tmp/mc-debs && cd /tmp/mc-debs
apt-get install --dry-run libwebkit2gtk-4.1-dev libayatana-appindicator3-dev libxdo-dev libssl-dev build-essential \
  | awk '/^Inst /{print $2}' | sort -u | xargs apt-get download
for f in *.deb; do dpkg-deb -x "$f" ~/.local/share/mindcorpus/devroot; done
# rewrite prefix=/usr in the extracted .pc files, then:
export PKG_CONFIG_PATH="$HOME/.local/share/mindcorpus/devroot/usr/lib/x86_64-linux-gnu/pkgconfig:$HOME/.local/share/mindcorpus/devroot/usr/share/pkgconfig"
export LIBRARY_PATH="$HOME/.local/share/mindcorpus/devroot/usr/lib/x86_64-linux-gnu"
```

### Manual build

```bash
cd app && npm ci && npm run build && cd ..
cd src-tauri && cargo build --release
# binary: src-tauri/target/release/mindcorpus
```

## What was adapted for Linux

- `src-tauri/Cargo.toml`
  - `rfd` with `default-features = false`: its defaults (`xdg-portal`) clashed with the
    `gtk3` feature enabled by `tauri-plugin-dialog`, which made the build panic
    ("You can't enable both `gtk3` and `xdg-portal` features at once").
  - `keyring` with `linux-native-sync-persistent` + `crypto-rust`: without these the
    crate falls back to its in-memory mock store on Linux, so AI API keys and the Sync
    vault key were lost on every restart. They are now stored in the Secret Service
    (GNOME Keyring) or the kernel keyring.
- `src-tauri/src/connect.rs`
  - `claude` CLI is looked up on `PATH` (npm/native/package installs) instead of the
    Windows `claude.cmd` path.
  - Deep links (`claude://`, `codex://`, `cursor://`) are opened with `xdg-open`
    (macOS: `open`), not `rundll32.exe`.
- `src-tauri/src/importers/bookmarks.rs`
  - Chromium-based browser bookmarks are detected in their Linux locations
    (`~/.config/google-chrome`, `chromium`, `microsoft-edge`, `BraveSoftware/Brave-Browser`)
    and correct macOS paths.
- `src-tauri/src/importers/files.rs`
  - `is_sensitive` derives the file name/extension from the normalized path string, so
    Windows-style paths (e.g. a conversation's original `cwd`) are still blocked on Linux
    (`.env`, `*.pem`, `C:\Users\x\.ssh\...`). This makes the `sensitive_paths_blocked`
    unit test pass on Linux; all 40 `cargo test --lib` tests pass.
- `src-tauri/src/lib.rs`
  - Removed an unused `tauri::Manager` import on non-Windows (build warning).
  - `show_main_window` re-maps the window (hide + show) on Linux: on Wayland an already
    mapped window cannot raise itself without an activation token, so clicking the desktop
    icon or the tray item while Mindcorpus sits in the background showed nothing.
- UI text no longer says "Windows Credential Manager" / "Windows computers" where the
  behaviour is actually cross-platform.

## Data and paths

| What | Where |
|---|---|
| Data folder | `~/.local/share/Mindcorpus` (override with `MINDCORPUS_DATA`) |
| Local API | `http://127.0.0.1:<port>`, port in `api_port`, token in `api_token` |
| MCP server | `mindcorpus --mcp` (stdio) |
| Headless (indexer + API only) | `mindcorpus --headless` |
| AI keys / Sync vault key | GNOME Keyring (Secret Service), service `mindcorpus` |

## Multi-PC sync

Settings → Sync keeps several machines on the same brain through a folder you already
sync (Syncthing, USB stick, cloud drive…). Patches are encrypted with AES-256-GCM before
being written; the folder only ever contains unreadable files. Setup on the first PC
(pick the folder + a passphrase of 12+ characters, keep the 24 recovery words), then on
the other PC use "Join with a pairing phrase" with the 6 words shown by "Add another
computer". Works between Linux, Windows and macOS installs.

On Linux the vault key lives in the Secret Service keyring, so a keyring daemon
(`gnome-keyring` on GNOME) must be running and unlocked.

## Known limitations

- Windows Hello is Windows-only; the app lock falls back to the Mindcorpus password.
- "Continue in Cursor / Antigravity" looks for the Windows install paths when it needs
  to spawn the app; the Cursor deep link itself works through `xdg-open` when Cursor
  registers the `cursor://` handler.
- `tauri build` bundling (`.deb`/AppImage) has not been tested; use
  `scripts/install-linux.sh` or the manual `cargo build --release` above.
- The tray icon uses AppIndicator; on GNOME it needs the AppIndicator extension
  (usually preinstalled on Ubuntu).
