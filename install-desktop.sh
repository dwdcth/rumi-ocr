#!/usr/bin/env bash
# install-desktop.sh — 安装 rumi-ocr.desktop 到用户启动器
# 用法: ./install-desktop.sh [--uninstall]

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
DESKTOP_SRC="$SCRIPT_DIR/rumi-ocr.desktop"
DESKTOP_DST="$HOME/.local/share/applications/rumi-ocr.desktop"
ICON_THEME_DIR="$HOME/.local/share/icons/hicolor"
ICON_SIZES=(16 32 48 64 128 256 512)

install_app() {
  mkdir -p "$(dirname "$DESKTOP_DST")"
  for sz in "${ICON_SIZES[@]}"; do
    src="$SCRIPT_DIR/ui/assets/icon-${sz}.png"
    dst="$ICON_THEME_DIR/${sz}x${sz}/apps/rumi-ocr.png"
    if [ -f "$src" ]; then
      mkdir -p "$(dirname "$dst")"
      cp "$src" "$dst"
    fi
  done
  if [ -f "$SCRIPT_DIR/ui/assets/icon.svg" ]; then
    dst_svg="$ICON_THEME_DIR/scalable/apps/rumi-ocr.svg"
    mkdir -p "$(dirname "$dst_svg")"
    cp "$SCRIPT_DIR/ui/assets/icon.svg" "$dst_svg"
  fi

  exec_path="rumi-ui"
  if [ -x "$SCRIPT_DIR/run-rumi-ui.sh" ]; then
    exec_path="$SCRIPT_DIR/run-rumi-ui.sh"
  elif [ -x "$SCRIPT_DIR/rumi-ui" ]; then
    exec_path="$SCRIPT_DIR/rumi-ui"
  elif [ -x "$SCRIPT_DIR/target/release/rumi-ui" ]; then
    exec_path="$SCRIPT_DIR/target/release/rumi-ui"
  elif [ -x "$SCRIPT_DIR/target/debug/rumi-ui" ]; then
    exec_path="$SCRIPT_DIR/target/debug/rumi-ui"
  fi
  awk -v exec_val="$exec_path" '
    /^Exec=/ { print "Exec=" exec_val; next }
    { print }
  ' "$DESKTOP_SRC" > "$DESKTOP_DST"
  chmod +x "$DESKTOP_DST"
  update-desktop-database "$HOME/.local/share/applications" 2>/dev/null || true
  gtk-update-icon-cache "$ICON_THEME_DIR" 2>/dev/null || true
  echo "✓ 已安装 rumi-ocr.desktop"
  echo "  图标: $ICON_THEME_DIR/{16..512,scalable}/apps/rumi-ocr.{png,svg}"
  echo "  入口: $DESKTOP_DST (Exec=$exec_path)"
}

uninstall_app() {
  rm -f "$DESKTOP_DST"
  for sz in "${ICON_SIZES[@]}"; do
    rm -f "$ICON_THEME_DIR/${sz}x${sz}/apps/rumi-ocr.png"
  done
  rm -f "$ICON_THEME_DIR/scalable/apps/rumi-ocr.svg"
  update-desktop-database "$HOME/.local/share/applications" 2>/dev/null || true
  gtk-update-icon-cache "$ICON_THEME_DIR" 2>/dev/null || true
  echo "✓ 已卸载 rumi-ocr.desktop"
}

case "${1:-}" in
  --uninstall) uninstall_app ;;
  *)           install_app   ;;
esac
