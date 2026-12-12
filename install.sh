#!/usr/bin/env bash
# Быстрая установка Nitro Control на Arch Linux: зависимости, сборка, ярлык.
set -euo pipefail

PROJECT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"

if [[ "${EUID}" -eq 0 ]]; then
    echo "Запусти без sudo: ./install.sh (пароль спросит сам pacman)." >&2
    exit 1
fi

if ! command -v pacman >/dev/null; then
    echo "Автоматическая установка зависимостей работает только на Arch Linux и производных." >&2
    echo "Поставь GTK 4 и Rust 1.88+, затем запусти ./tools/install-user-app.sh" >&2
    exit 1
fi

packages=(base-devel gtk4 polkit smartmontools git)
# Если Rust уже стоит (например, через rustup), пакет rust не нужен и конфликтовал бы с ним.
command -v cargo >/dev/null || packages+=(rust)

echo "Устанавливаю зависимости: ${packages[*]}"
sudo pacman -S --needed "${packages[@]}"

"$PROJECT_DIR/tools/install-user-app.sh"
