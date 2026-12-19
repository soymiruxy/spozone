#!/usr/bin/env bash
set -euo pipefail

rm -rf "${XDG_DATA_HOME:-$HOME/.local/share}/spozone-app"
rm -f "$HOME/.local/bin/spozone"
rm -f "${XDG_DATA_HOME:-$HOME/.local/share}/applications/dev.spozone.app.desktop"
rm -f "${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/scalable/apps/dev.spozone.app.svg"
command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "${XDG_DATA_HOME:-$HOME/.local/share}/applications" || true

echo "Spozone desinstalado. Tu musica y biblioteca no fueron borradas."
