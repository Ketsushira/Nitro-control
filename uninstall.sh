#!/usr/bin/env bash
# Удаляет приложение. Настройки и системный драйвер не трогает.
set -euo pipefail

rm -f "${HOME}/.local/bin/nitro-control" \
    "${HOME}/.local/share/applications/nitro-control.desktop" \
    "${HOME}/.local/share/icons/hicolor/scalable/apps/io.github.q.nitrocontrol.svg"
rm -rf "${HOME}/.local/share/nitro-control"

echo "Nitro Control удалён. Настройки остались в ~/.config/nitro-control"
echo "Как удалить драйвер linuwu-sense, описано в README."
