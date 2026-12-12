#!/usr/bin/env bash
set -euo pipefail

PROJECT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
BIN_DIR="${HOME}/.local/bin"
APP_DIR="${HOME}/.local/share/applications"
ICON_DIR="${HOME}/.local/share/icons/hicolor/scalable/apps"
DATA_DIR="${HOME}/.local/share/nitro-control"

command -v cargo >/dev/null || {
    echo "Не найден Cargo. Установи Rust и повтори запуск." >&2
    exit 1
}

cd "$PROJECT_DIR"
cargo build --release
install -Dm755 target/release/nitro-control "$BIN_DIR/nitro-control"
desktop_file="$(mktemp)"
trap 'rm -f "$desktop_file"' EXIT
sed \
    -e "s|^Exec=nitro-control$|Exec=\"${BIN_DIR}/nitro-control\"|" \
    -e "s|^TryExec=nitro-control$|TryExec=${BIN_DIR}/nitro-control|" \
    data/nitro-control.desktop > "$desktop_file"
install -Dm644 "$desktop_file" "$APP_DIR/nitro-control.desktop"
install -Dm644 data/io.github.q.nitrocontrol.svg "$ICON_DIR/io.github.q.nitrocontrol.svg"
install -Dm755 tools/install-hardware-driver.sh "$DATA_DIR/install-hardware-driver.sh"

niri_config="${HOME}/.config/niri/config.d/90-user-extra.kdl"
old_binary="${PROJECT_DIR}/target/debug/nitro-control"
if [[ -f "$niri_config" ]] && grep -Fq "$old_binary" "$niri_config"; then
    python3 - "$niri_config" "$old_binary" "$BIN_DIR/nitro-control" <<'PY'
from pathlib import Path
import sys

config = Path(sys.argv[1])
contents = config.read_text()
config.write_text(contents.replace(sys.argv[2], sys.argv[3]))
PY
    echo "Привязка клавиши NitroSense обновлена на установленную версию."
fi

if command -v update-desktop-database >/dev/null; then
    update-desktop-database "$APP_DIR" || true
fi

echo "Nitro Control установлен для пользователя."
echo "Команда: $BIN_DIR/nitro-control"
echo "Ярлык: $APP_DIR/nitro-control.desktop"
