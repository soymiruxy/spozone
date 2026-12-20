#!/usr/bin/env bash
set -euo pipefail

APP_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/spozone-app"
BIN_DIR="$HOME/.local/bin"
APPS_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
ICON_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/scalable/apps"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

has_cmd() {
  [ -x "$BIN_DIR/$1" ] || command -v "$1" >/dev/null 2>&1
}

detect_pm() {
  for pm in pacman apt-get dnf zypper xbps-install apk; do
    if command -v "$pm" >/dev/null 2>&1; then
      echo "$pm"
      return
    fi
  done
  echo ""
}

run_priv() {
  if [ "$(id -u)" -eq 0 ]; then
    "$@"
  elif command -v sudo >/dev/null 2>&1; then
    sudo "$@"
  elif command -v doas >/dev/null 2>&1; then
    doas "$@"
  elif command -v pkexec >/dev/null 2>&1; then
    pkexec "$@"
  else
    echo "Se requieren permisos de administrador para ejecutar: $*"
    return 1
  fi
}

install_system_deps() {
  local pm="$1"
  shift
  local pkgs=("$@")
  [ "${#pkgs[@]}" -eq 0 ] && return 0
  echo "Instalando dependencias del sistema con $pm: ${pkgs[*]}"
  case "$pm" in
    pacman) run_priv pacman -S --needed --noconfirm "${pkgs[@]}" ;;
    apt-get)
      run_priv apt-get update -qq
      run_priv apt-get install -y --no-install-recommends "${pkgs[@]}"
      ;;
    dnf) run_priv dnf install -y --setopt=install_weak_deps=False "${pkgs[@]}" ;;
    zypper) run_priv zypper --non-interactive install --no-recommends "${pkgs[@]}" ;;
    xbps-install) run_priv xbps-install -Sy "${pkgs[@]}" ;;
    apk) run_priv apk add --no-cache "${pkgs[@]}" ;;
  esac
}

install_latest_ytdlp() {
  mkdir -p "$BIN_DIR"
  local dest="$BIN_DIR/yt-dlp"
  if [ -x "$SCRIPT_DIR/tools/yt-dlp" ]; then
    cp -f "$SCRIPT_DIR/tools/yt-dlp" "$dest" && chmod +x "$dest"
    echo "yt-dlp incluido instalado en $dest"
    return 0
  fi
  local url="https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp"
  echo "Descargando la ultima version oficial de yt-dlp..."
  if command -v curl >/dev/null 2>&1; then
    curl -fsSL "$url" -o "$dest" && chmod +x "$dest"
  elif command -v wget >/dev/null 2>&1; then
    wget -qO "$dest" "$url" && chmod +x "$dest"
  else
    return 1
  fi
}

map_pkg() {
  local pm="$1"
  local tool="$2"
  case "${pm}:${tool}" in
    pacman:gtk4) echo "gtk4" ;;
    pacman:adw) echo "libadwaita" ;;
    pacman:sqlite) echo "sqlite" ;;
    pacman:mpv) echo "mpv" ;;
    pacman:ffmpeg) echo "ffmpeg" ;;
    pacman:python3) echo "python" ;;
    pacman:yt-dlp) echo "yt-dlp" ;;
    apt-get:gtk4) echo "libgtk-4-1" ;;
    apt-get:adw) echo "libadwaita-1-0" ;;
    apt-get:sqlite) echo "libsqlite3-0" ;;
    apt-get:mpv) echo "mpv" ;;
    apt-get:ffmpeg) echo "ffmpeg" ;;
    apt-get:python3) echo "python3" ;;
    apt-get:yt-dlp) echo "yt-dlp" ;;
    dnf:gtk4) echo "gtk4" ;;
    dnf:adw) echo "libadwaita" ;;
    dnf:sqlite) echo "sqlite-libs" ;;
    dnf:mpv) echo "mpv" ;;
    dnf:ffmpeg) echo "ffmpeg-free" ;;
    dnf:python3) echo "python3" ;;
    dnf:yt-dlp) echo "yt-dlp" ;;
    zypper:gtk4) echo "libgtk-4-1" ;;
    zypper:adw) echo "libadwaita-1-0" ;;
    zypper:sqlite) echo "libsqlite3-0" ;;
    zypper:mpv) echo "mpv" ;;
    zypper:ffmpeg) echo "ffmpeg" ;;
    zypper:python3) echo "python3" ;;
    zypper:yt-dlp) echo "yt-dlp" ;;
    xbps-install:gtk4) echo "gtk4" ;;
    xbps-install:adw) echo "libadwaita" ;;
    xbps-install:sqlite) echo "sqlite" ;;
    xbps-install:mpv) echo "mpv" ;;
    xbps-install:ffmpeg) echo "ffmpeg" ;;
    xbps-install:python3) echo "python3" ;;
    xbps-install:yt-dlp) echo "yt-dlp" ;;
    apk:gtk4) echo "gtk4.0" ;;
    apk:adw) echo "libadwaita" ;;
    apk:sqlite) echo "sqlite-libs" ;;
    apk:mpv) echo "mpv" ;;
    apk:ffmpeg) echo "ffmpeg" ;;
    apk:python3) echo "python3" ;;
    apk:yt-dlp) echo "yt-dlp" ;;
    *) echo "" ;;
  esac
}

mkdir -p "$APP_DIR" "$BIN_DIR" "$APPS_DIR" "$ICON_DIR"

PM="$(detect_pm)"
MISSING_TOOLS=()
ALREADY_OK=()
MISSING_LIBS=()

for tool in mpv ffmpeg python3; do
  if has_cmd "$tool"; then
    ALREADY_OK+=("$tool")
  else
    MISSING_TOOLS+=("$tool")
  fi
done

NEED_YTDLP=0
if has_cmd yt-dlp; then
  ALREADY_OK+=("yt-dlp")
elif [ -x "$SCRIPT_DIR/tools/yt-dlp" ]; then
  cp -f "$SCRIPT_DIR/tools/yt-dlp" "$BIN_DIR/yt-dlp" && chmod +x "$BIN_DIR/yt-dlp"
  ALREADY_OK+=("yt-dlp (incluido)")
else
  NEED_YTDLP=1
fi

if command -v ldd >/dev/null 2>&1; then
  LDD_OUT="$(ldd "$SCRIPT_DIR/spozone" 2>/dev/null || true)"
  echo "$LDD_OUT" | grep -q "libgtk-4.*not found" && MISSING_LIBS+=("gtk4")
  echo "$LDD_OUT" | grep -q "libadwaita-1.*not found" && MISSING_LIBS+=("adw")
  echo "$LDD_OUT" | grep -q "libsqlite3.*not found" && MISSING_LIBS+=("sqlite")
fi

echo "=== Instalador de Spozone ==="
if [ "${#ALREADY_OK[@]}" -gt 0 ]; then
  echo "Ya instalados (se mantienen): ${ALREADY_OK[*]}"
fi

PKGS_TO_INSTALL=()
for item in "${MISSING_LIBS[@]}" "${MISSING_TOOLS[@]}"; do
  if [ -n "$PM" ]; then
    pkg="$(map_pkg "$PM" "$item")"
    [ -n "$pkg" ] && PKGS_TO_INSTALL+=("$pkg")
  fi
done

if [ "${#PKGS_TO_INSTALL[@]}" -gt 0 ] || [ "$NEED_YTDLP" -eq 1 ]; then
  echo "Faltantes detectados: ${MISSING_LIBS[*]} ${MISSING_TOOLS[*]} $([ "$NEED_YTDLP" -eq 1 ] && echo yt-dlp)"
  DO_INSTALL="s"
  if [ -t 0 ]; then
    read -r -p "¿Instalar las dependencias faltantes ahora? (puede pedir contrasena) [S/n]: " ans || true
    case "${ans:-S}" in
      n|N|no|NO) DO_INSTALL="n" ;;
    esac
  fi
  if [ "$DO_INSTALL" = "s" ]; then
    if [ "${#PKGS_TO_INSTALL[@]}" -gt 0 ]; then
      if [ -n "$PM" ]; then
        install_system_deps "$PM" "${PKGS_TO_INSTALL[@]}" || echo "Aviso: no se pudieron instalar todas las dependencias del sistema."
      else
        echo "Aviso: no se detecto gestor de paquetes. Instala manualmente: ${MISSING_LIBS[*]} ${MISSING_TOOLS[*]}"
      fi
    fi
    if [ "$NEED_YTDLP" -eq 1 ]; then
      if ! install_latest_ytdlp; then
        if [ -n "$PM" ]; then
          pkg="$(map_pkg "$PM" yt-dlp)"
          [ -n "$pkg" ] && install_system_deps "$PM" "$pkg" || true
        fi
      fi
    fi
  fi
fi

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
