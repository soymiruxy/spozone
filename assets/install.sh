#!/usr/bin/env bash
set -euo pipefail

APP_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/spozone-app"
BIN_DIR="$HOME/.local/bin"
APPS_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
ICON_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/scalable/apps"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

mkdir -p "$APP_DIR" "$BIN_DIR" "$APPS_DIR" "$ICON_DIR"
cp -f "$SCRIPT_DIR/spozone" "$APP_DIR/spozone"
chmod +x "$APP_DIR/spozone"
ln -sf "$APP_DIR/spozone" "$BIN_DIR/spozone"
cp -f "$SCRIPT_DIR/assets/dev.spozone.app.svg" "$ICON_DIR/dev.spozone.app.svg"

cat > "$APPS_DIR/dev.spozone.app.desktop" <<EOF
[Desktop Entry]
Name=Spozone
Comment=Reproductor musical nativo ligero
Exec=env MALLOC_ARENA_MAX=2 $BIN_DIR/spozone
Icon=dev.spozone.app
Terminal=false
Type=Application
Categories=AudioVideo;Audio;Music;Player;
StartupWMClass=dev.spozone.app
StartupNotify=true
EOF

command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$APPS_DIR" || true
command -v gtk-update-icon-cache >/dev/null 2>&1 && gtk-update-icon-cache -f -t "${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor" >/dev/null 2>&1 || true

echo "Spozone instalado. Ya puedes abrirlo desde tu lanzador de aplicaciones."
