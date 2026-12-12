# Поддержка оборудования: Acer Nitro ANV16S-41

Здесь описано, через какие интерфейсы Linux работает каждая функция. Приложение не обращается к регистрам EC напрямую.

| Функция | Интерфейс | Ограничения |
| --- | --- | --- |
| Температуры, обороты | `/sys/class/hwmon` | RPM видны, только если ядро публикует `fan*_input` |
| Загрузка CPU и сеть | `/proc/stat`, `/sys/class/net/*/statistics` | |
| Графика | `nvidia-smi`, `amdgpu` в sysfs/hwmon | |
| Батарея | `/sys/class/power_supply` | Набор атрибутов зависит от контроллера |
| Режимы питания | `/sys/firmware/acpi/platform_profile` | С `linuwu-sense` от батареи доступны только Эко и Сбалансированный |
| RGB клавиатуры | HID feature reports, ENEK5130 ([протокол](https://github.com/shwetankg07/kbrgb/blob/main/PROTOCOL.md)) | |
| Вентиляторы, лимит заряда, калибровка, USB-зарядка, LCD Overdrive, звук загрузки, таймер подсветки | атрибуты `linuwu-sense` | Нужен драйвер |
| GPU MUX (Optimus / только NVIDIA) | атрибут `gpu_mode` из [PR #154](https://github.com/0x7375646F/Linuwu-Sense/pull/154) | Применяется после перезагрузки |
| Запуск на NVIDIA | переменные [PRIME Render Offload](https://download.nvidia.com/XFree86/Linux-x86_64/550.40.07/README/primerenderoffload.html) | Только для выбранного приложения |
| Фильтр синего света | `wlsunset` | Приблизительные уровни, работает пока открыто приложение |
| Частота экрана от батареи | `niri msg output` | Только Niri |
| Звуковые пресеты | EasyEffects | Обычный эквалайзер, не Acer TrueHarmony |

## Чего нет

- Загрузочный логотип: безопасного интерфейса в Linux не найдено.
- Кнопка Mode: `wev` и `evtest` не показали события нажатия.
- Sticky Keys: это настройка окружения, а не ноутбука.

## Настройки приложения

Лежат в `~/.config/nitro-control/`: `scenarios.json`, `favorite-apps.json`, `display-saver.json`, `settings.json`.
