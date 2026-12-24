#!/usr/bin/env bash
# Build and install Mindcorpus on Linux (tested on Ubuntu 24.04).
#
#   scripts/install-linux.sh      build the app and install it into ~/.local
#
# Tauri needs the WebKitGTK / GTK3 development packages. If they are missing the script
# installs them with apt+sudo when possible; without root (or when sudo is unavailable)
# it falls back to downloading the -dev packages with `apt-get download` and unpacking
# them into a private sysroot (~/.local/share/mindcorpus/devroot). No system files are
# touched in that case.
set -euo pipefail

REPO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SHARE_DIR="${XDG_DATA_HOME:-$HOME/.local/share}"
DEVROOT="$SHARE_DIR/mindcorpus/devroot"
BIN_DIR="$HOME/.local/bin"

NEED_PC=(webkit2gtk-4.1 gtk+-3.0 libsoup-3.0 javascriptcoregtk-4.1 ayatana-appindicator3-0.1 openssl)
APT_PKGS=(libwebkit2gtk-4.1-dev libayatana-appindicator3-dev libxdo-dev libssl-dev build-essential)

log() { printf '\033[1m==> %s\033[0m\n' "$*"; }

deps_ok() {
  for p in "${NEED_PC[@]}"; do
    pkg-config --exists "$p" 2>/dev/null || return 1
  done
}

use_devroot() {
  [ -d "$DEVROOT/usr/lib/x86_64-linux-gnu/pkgconfig" ] || return 1
  export PKG_CONFIG_PATH="$DEVROOT/usr/lib/x86_64-linux-gnu/pkgconfig:$DEVROOT/usr/share/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
  export LIBRARY_PATH="$DEVROOT/usr/lib/x86_64-linux-gnu${LIBRARY_PATH:+:$LIBRARY_PATH}"
}

# Unpack the missing -dev packages into $DEVROOT (needs apt-get + dpkg-deb, no root).
setup_devroot() {
  command -v apt-get >/dev/null || { echo "apt-get not found; install the Tauri dependencies manually (see README-LINUX.md)" >&2; return 1; }
  command -v dpkg-deb >/dev/null || { echo "dpkg-deb not found" >&2; return 1; }
  local tmp; tmp="$(mktemp -d)"
  log "Downloading missing -dev packages into $DEVROOT (no root)"
  (
    cd "$tmp"
    apt-get install --dry-run "${APT_PKGS[@]}" 2>/dev/null | awk '/^Inst /{print $2}' | sort -u > pkgs.txt
    if [ -s pkgs.txt ]; then xargs -a pkgs.txt apt-get download >/dev/null; fi
  )
  mkdir -p "$DEVROOT"
  local f
  for f in "$tmp"/*.deb; do [ -e "$f" ] && dpkg-deb -x "$f" "$DEVROOT"; done
  rm -rf "$tmp"
  # Point the pkg-config files at the private sysroot.
  find "$DEVROOT" -name '*.pc' -print0 | xargs -0 sed -i "s|^prefix=/usr\$|prefix=$DEVROOT/usr|"
  # The -dev packages only ship the .so symlinks; link them to the runtime libraries in /usr/lib.
  while IFS= read -r -d '' l; do
    base=$(basename "$(readlink "$l")")
    found=""
    for cand in "/usr/lib/x86_64-linux-gnu/$base" "/usr/lib/$base"; do
      [ -e "$cand" ] && { found="$cand"; break; }
    done
    if [ -z "$found" ] && [ "${base%.so}" != "$base" ]; then
      stem="${base%.so}"
      for cand in /usr/lib/x86_64-linux-gnu/"$stem".so.* /usr/lib/"$stem".so.*; do
        [ -e "$cand" ] && { found="$cand"; break; }
      done
    fi
    [ -n "$found" ] && ln -sfn "$found" "$l"
  done < <(find "$DEVROOT/usr/lib" -xtype l -print0)
  use_devroot
}

resolve_deps() {
  if deps_ok; then log "System build dependencies OK"; return 0; fi
  if use_devroot && deps_ok; then log "Using private sysroot $DEVROOT"; return 0; fi
  if command -v apt-get >/dev/null; then
    log "Installing build dependencies with apt (sudo)"
    if sudo apt-get update -qq && sudo apt-get install -y "${APT_PKGS[@]}"; then
      deps_ok && return 0
    fi
  fi
  setup_devroot
  deps_ok || { echo "Build dependencies are still missing (see README-LINUX.md)" >&2; return 1; }
}

resolve_deps

log "Building the frontend"
(cd "$REPO_DIR/app" && npm ci --no-audit --no-fund && npm run build)

log "Building the release binary"
(cd "$REPO_DIR/src-tauri" && cargo build --release)

log "Installing into $BIN_DIR and $SHARE_DIR"
install -Dm755 "$REPO_DIR/src-tauri/target/release/mindcorpus" "$BIN_DIR/mindcorpus"
for s in 32 64 128; do
  install -Dm644 "$REPO_DIR/src-tauri/icons/${s}x${s}.png" "$SHARE_DIR/icons/hicolor/${s}x${s}/apps/mindcorpus.png"
done
install -Dm644 "$REPO_DIR/src-tauri/icons/128x128@2x.png" "$SHARE_DIR/icons/hicolor/256x256/apps/mindcorpus.png"
mkdir -p "$SHARE_DIR/applications"
cat > "$SHARE_DIR/applications/mindcorpus.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Mindcorpus
Comment=Local AI memory: searchable archive, RAG chat and MCP server
Exec=$BIN_DIR/mindcorpus
Icon=mindcorpus
Terminal=false
Categories=Utility;Office;
StartupWMClass=Mindcorpus
EOF
update-desktop-database "$SHARE_DIR/applications" 2>/dev/null || true
gtk-update-icon-cache -f -t "$SHARE_DIR/icons/hicolor" 2>/dev/null || true

log "Done. Launch Mindcorpus from the application menu or run: $BIN_DIR/mindcorpus"
