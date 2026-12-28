#!/usr/bin/env bash
set -euo pipefail

APP="Horizon-Launcher"
APPDIR="${PWD}/build/${APP}.AppDir"

echo "Building release binary..."
cargo build --release

TARGET_DIR="${CARGO_TARGET_DIR:-}"
if [[ -z "${TARGET_DIR}" ]] && command -v python3 >/dev/null 2>&1; then
  TARGET_DIR="$(cargo metadata --no-deps --format-version 1 | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])' 2>/dev/null || true)"
fi
TARGET_DIR="${TARGET_DIR:-${PWD}/target}"
BIN="${TARGET_DIR}/release/horizon-launcher"

if [[ ! -f "${BIN}" ]]; then
  echo "ERROR: Built binary not found at ${BIN}"
  echo "Check: echo \$CARGO_TARGET_DIR or find / -name horizon-launcher 2>/dev/null"
  exit 1
fi

rm -rf "${APPDIR}"
mkdir -p "${APPDIR}/usr/bin"
mkdir -p "${APPDIR}/usr/share/applications"
mkdir -p "${APPDIR}/usr/share/icons/hicolor/256x256/apps"

cp "${BIN}" "${APPDIR}/usr/bin/horizon-launcher"
cp "packaging/horizon-launcher.desktop" "${APPDIR}/usr/share/applications/"
cp "packaging/horizon-launcher.desktop" "${APPDIR}/horizon-launcher.desktop"
if [[ -f "ui/assets/app_emblem.jpg" ]]; then
  cp "ui/assets/app_emblem.jpg" "${APPDIR}/usr/share/icons/hicolor/256x256/apps/horizon-launcher.jpg"
fi

cat > "${APPDIR}/AppRun" <<'EOF'
#!/usr/bin/env bash
HERE="$(dirname "$(readlink -f "${0}")")"
export XDG_DATA_DIRS="${HERE}/usr/share:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"
exec "${HERE}/usr/bin/horizon-launcher" "$@"
EOF
chmod +x "${APPDIR}/AppRun"

if ! command -v appimagetool >/dev/null 2>&1; then
  echo "Download appimagetool-x86_64.AppImage from https://github.com/AppImage/appimagetool/releases"
  exit 1
fi

ARCH=x86_64 appimagetool "${APPDIR}" "Horizon-Launcher-x86_64.AppImage"
echo "Done: Horizon-Launcher-x86_64.AppImage"
