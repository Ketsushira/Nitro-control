#!/usr/bin/env bash
set -euo pipefail

DRIVER_REPO="https://github.com/0x7375646F/Linuwu-Sense.git"
DRIVER_REF="refs/pull/154/head"
DRIVER_COMMIT="c8a7c08df7511069fbb5fe261023c0add9032b0d"
KERNEL_VERSION="$(uname -r)"
PRODUCT_NAME="$(cat /sys/class/dmi/id/product_name 2>/dev/null || true)"

if [[ "${EUID}" -ne 0 ]]; then
    echo "Запусти скрипт от root: sudo $0"
    exit 1
fi

if [[ "$PRODUCT_NAME" != "Nitro ANV16S-41" ]]; then
    echo "Этот установщик подготовлен для Nitro ANV16S-41; обнаружена модель: ${PRODUCT_NAME:-неизвестна}."
    exit 1
fi

if [[ ! -f "/lib/modules/${KERNEL_VERSION}/build/Makefile" ]]; then
    echo "Нет заголовков для работающего ядра ${KERNEL_VERSION}."
    echo "Перезагрузи ноутбук в установленное Arch-ядро, затем запусти скрипт снова."
    echo "Найденные ядра:"
    find /usr/lib/modules -mindepth 1 -maxdepth 1 -type d -printf '  %f\n' 2>/dev/null || true
    exit 1
fi

if ! command -v dkms >/dev/null || ! command -v git >/dev/null; then
    echo "Нужны пакеты dkms и git."
    exit 1
fi

if command -v mokutil >/dev/null && mokutil --sb-state 2>/dev/null | grep -qi 'SecureBoot enabled'; then
    echo "Secure Boot включён и отклонит неподписанный модуль. Сначала настрой подписание модуля или отключи Secure Boot."
    exit 1
fi

source_dir="$(mktemp -d /tmp/nitro-control-driver.XXXXXX)"
trap 'rm -rf "$source_dir"' EXIT
git -C "$source_dir" init -q
git -C "$source_dir" remote add origin "$DRIVER_REPO"
git -C "$source_dir" fetch --depth=1 origin "$DRIVER_REF"
git -C "$source_dir" checkout -q FETCH_HEAD
actual_commit="$(git -C "$source_dir" rev-parse HEAD)"
if [[ "$actual_commit" != "$DRIVER_COMMIT" ]]; then
    echo "Версия драйвера изменилась: ожидался ${DRIVER_COMMIT}, получен ${actual_commit}."
    exit 1
fi

echo "Предварительная сборка драйвера для ${KERNEL_VERSION}…"
make -C "$source_dir" KVER="$KERNEL_VERSION" all

blacklist="/etc/modprobe.d/blacklist-acer_wmi.conf"
backup=""
if [[ -e "$blacklist" ]]; then
    backup="${blacklist}.nitro-control-backup.$(date +%s)"
    cp -a "$blacklist" "$backup"
    echo "Сохранена копия прежнего файла: ${backup}"
fi

if ! make -C "$source_dir" KVER="$KERNEL_VERSION" install; then
    echo "Установка Linuwu-Sense завершилась ошибкой; возвращаю конфигурацию acer_wmi."
    if [[ -n "$backup" ]]; then
        cp -a "$backup" "$blacklist"
    else
        rm -f "$blacklist"
    fi
    modprobe -r linuwu_sense 2>/dev/null || true
    modprobe acer_wmi 2>/dev/null || true
    exit 1
fi

driver_root="/sys/module/linuwu_sense/drivers/platform:acer-wmi/acer-wmi"
gpu_mode_attribute=""
for model in nitro_sense predator_sense; do
    if [[ -e "${driver_root}/${model}/gpu_mode" ]]; then
        gpu_mode_attribute="${driver_root}/${model}/gpu_mode"
        break
    fi
done
if [[ -n "$gpu_mode_attribute" ]]; then
    permissions_file="/etc/tmpfiles.d/nitro-control-gpu-mode.conf"
    permission_entry="f ${gpu_mode_attribute} 0660 root linuwu_sense"
    touch "$permissions_file"
    if ! grep -qxF "$permission_entry" "$permissions_file"; then
        echo "$permission_entry" >> "$permissions_file"
    fi
    systemd-tmpfiles --create "$permissions_file"
    echo "Доступ к GPU MUX добавлен группе linuwu_sense."
else
    echo "Прошивка не предоставила атрибут gpu_mode; глобальный режим GPU недоступен."
fi

echo
echo "Драйвер установлен для ${KERNEL_VERSION}."
echo "Проверь: dkms status && lsmod | grep linuwu_sense"
echo "Если тебя добавили в группу linuwu_sense, выйди из сеанса и войди снова."
