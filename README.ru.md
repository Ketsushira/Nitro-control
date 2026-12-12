# Nitro Control

[English](README.md) · **Русский**

Центр управления на GTK 4 для **Acer Nitro ANV16S-41** в Linux, написанный на Rust. Повторяет те функции NitroSense, которые доступны в Linux.

> Неофициальный проект, не связан с Acer и не одобрен ею.

## Быстрая установка (Arch Linux)

```sh
git clone https://github.com/Ketsushira/Nitro-control.git && cd Nitro-control && ./install.sh
```

Скрипт ставит зависимости через `pacman`, собирает приложение в `~/.local/bin` и добавляет ярлык в меню. Запускай обычным пользователем, без `sudo`.

В других дистрибутивах поставь пакеты разработки GTK 4 и Rust 1.88+, затем запусти `./tools/install-user-app.sh`.

## Возможности

| Функция | Что нужно |
| --- | --- |
| CPU, GPU, память, батарея, температуры, сеть, графики за 60 минут | ничего (для NVIDIA нужен `nvidia-smi`) |
| Режимы питания | `platform_profile` в ядре |
| RGB клавиатуры, 4 зоны | HID-контроллер ENEK5130 |
| Сценарии с автопереключением при запуске программы | ничего |
| Запуск приложений, избранное, запуск на NVIDIA | драйвер NVIDIA для PRIME |
| Проверка дисков SMART | `smartmontools`, `polkit` |
| Вентиляторы, GPU MUX, лимит заряда, калибровка, USB-зарядка, LCD Overdrive | драйвер `linuwu-sense` |
| Фильтр синего света | `wlsunset`, Niri |
| Снижение частоты экрана от батареи | Niri |
| Звуковые пресеты | EasyEffects |

Если функция недоступна, приложение так и показывает.

## Совместимость

Сделано под одну модель: **Nitro ANV16S-41**, Arch Linux, Niri. Другие ноутбуки Acer не проверялись, а установщик драйвера на них не запускается. Подробности: [docs/HARDWARE.md](docs/HARDWARE.md).

Действия с правами администратора идут через `pkexec`, поэтому в окружении должен работать агент polkit.

## Драйвер (по желанию)

Открой страницу «Вентиляторы» и нажми кнопку установки. Она собирает [Linuwu-Sense](https://github.com/0x7375646F/Linuwu-Sense) из закреплённого коммита **ещё не принятого** [pull request #154](https://github.com/0x7375646F/Linuwu-Sense/pull/154).

**На свой риск.** Это сторонний модуль ядра, который заменяет `acer_wmi`. Его установщик также добавляет системную службу, группу `linuwu_sense` и свои утилиты. Нужны `dkms`, `git` и заголовки работающего ядра; Secure Boot должен быть выключен или модуль подписан. После установки выйди из сеанса и войди снова.

## Клавиша NitroSense в Niri (по желанию)

Добавь внутрь `binds` в конфиге Niri:

```kdl
XF86Presentation { spawn "sh" "-c" "$HOME/.local/bin/nitro-control"; }
```

## Удаление

```sh
./uninstall.sh
```

Чтобы удалить и драйвер:

```sh
git clone https://github.com/0x7375646F/Linuwu-Sense.git && cd Linuwu-Sense
git fetch origin refs/pull/154/head && git checkout c8a7c08df7511069fbb5fe261023c0add9032b0d
sudo make uninstall
sudo rm -f /etc/tmpfiles.d/nitro-control-gpu-mode.conf
```

## Разработка

```sh
cargo run
cargo test
cargo clippy
```

Разбор концепций Rust на примере этого кода: [docs/RUST-LESSONS.md](docs/RUST-LESSONS.md).

## Лицензия

[MIT](LICENSE)
