#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN_DIR="${HOME}/.local/bin"
APP_DIR="${HOME}/.local/share/applications"
ICON_DIR="${HOME}/.local/share/icons/hicolor/scalable/apps"

cargo build --release -p am-ui --manifest-path "${ROOT_DIR}/Cargo.toml"

install -d "${BIN_DIR}" "${APP_DIR}" "${ICON_DIR}"
install -m 755 "${ROOT_DIR}/target/release/am" "${BIN_DIR}/apple-music-rs"
ln -sf "${BIN_DIR}/apple-music-rs" "${BIN_DIR}/am"
install -m 644 "${ROOT_DIR}/assets/apple-music-rs.svg" "${ICON_DIR}/apple-music-rs.svg"

sed "s|^Exec=apple-music-rs$|Exec=${BIN_DIR}/apple-music-rs|" \
    "${ROOT_DIR}/assets/apple-music-rs.desktop" > "${APP_DIR}/apple-music-rs.desktop"
chmod 644 "${APP_DIR}/apple-music-rs.desktop"

if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "${APP_DIR}" || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -f -t "${HOME}/.local/share/icons/hicolor" || true
fi

echo "Installed apple-music-rs to ${BIN_DIR}/apple-music-rs and ${APP_DIR}/apple-music-rs.desktop"
