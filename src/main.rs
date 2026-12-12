mod blue_light;
mod device;
mod lighting;
mod scenario;

use blue_light::BlueLightController;
use device::{Snapshot, Temperature, available_driver_file, collect_snapshot, write_value};
use gtk::prelude::*;
use gtk::{
    Align, Application, ApplicationWindow, Box as GtkBox, Button, ColorButton, CssProvider,
    DrawingArea, DropDown, Grid, Label, ListBox, Orientation, Scale, SearchEntry, Stack,
    StackTransitionType,
};
use lighting::Rgb;
use scenario::{Scenario, ScenarioStore};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::rc::Rc;
use std::time::Duration;

const APP_ID: &str = "io.github.q.nitrocontrol";
const PROFILE_FILE: &str = "/sys/firmware/acpi/platform_profile";

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if arguments.first().is_some_and(|arg| arg == "--admin") {
        std::process::exit(run_admin_command(&arguments[1..]));
    }

    let app = Application::builder().application_id(APP_ID).build();
    app.connect_activate(build_window);
    app.run();
}

fn run_admin_command(arguments: &[String]) -> i32 {
    let Some(operation) = arguments.first().map(String::as_str) else {
        eprintln!("Не указана аппаратная команда");
        return 2;
    };

    let result = match operation {
        "profile" if arguments.len() == 2 => {
            let requested = &arguments[1];
            let supported = std::fs::read_to_string("/sys/firmware/acpi/platform_profile_choices")
                .unwrap_or_default();
            if !supported
                .split_whitespace()
                .any(|profile| profile == requested)
            {
                eprintln!("Профиль не поддерживается этим ядром: {requested}");
                return 2;
            }
            write_value(Path::new(PROFILE_FILE), requested)
        }
        "fan" if arguments.len() == 3 => {
            let Some(path) = available_driver_file("fan_speed") else {
                eprintln!("Драйвер не предоставляет управление вентиляторами");
                return 3;
            };
            let values = (&arguments[1], &arguments[2]);
            if !valid_fan_text(values.0) || !valid_fan_text(values.1) {
                eprintln!("Скорость должна быть 0 (авто) или от 20 до 100 процентов");
                return 2;
            }
            write_value(&path, &format!("{},{}", values.0, values.1))
        }
        "battery-limiter"
            if arguments.len() == 2 && ["0", "1"].contains(&arguments[1].as_str()) =>
        {
            let Some(path) = available_driver_file("battery_limiter") else {
                eprintln!("Драйвер не предоставляет ограничитель заряда");
                return 3;
            };
            write_value(&path, &arguments[1])
        }
        "battery-calibration"
            if arguments.len() == 2 && ["0", "1"].contains(&arguments[1].as_str()) =>
        {
            let Some(path) = available_driver_file("battery_calibration") else {
                eprintln!("Драйвер не предоставляет калибровку батареи");
                return 3;
            };
            write_value(&path, &arguments[1])
        }
        "driver" if arguments.len() == 3 => {
            let name = arguments[1].as_str();
            let value = arguments[2].as_str();
            let valid = match name {
                "usb_charging" => ["0", "10", "20", "30"].contains(&value),
                "gpu_mode" => ["0", "1"].contains(&value),
                "lcd_override" | "boot_animation_sound" | "backlight_timeout" => {
                    ["0", "1"].contains(&value)
                }
                _ => false,
            };
            if !valid {
                eprintln!("Недопустимое значение системной настройки");
                return 2;
            }
            let Some(path) = available_driver_file(name) else {
                eprintln!("Драйвер не предоставляет настройку {name}");
                return 3;
            };
            write_value(&path, value)
        }
        "smart-health" if arguments.len() >= 2 => {
            let mut output_lines = Vec::new();
            for name in &arguments[1..] {
                if name.is_empty()
                    || !name
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
                {
                    eprintln!("Некорректное имя накопителя");
                    return 2;
                }
                let sys_path = Path::new("/sys/block").join(name).join("device");
                if !sys_path.exists() {
                    eprintln!("Накопитель /dev/{name} не подтверждён sysfs");
                    return 2;
                }
                let result = Command::new("smartctl")
                    .args(["-j", "-H", &format!("/dev/{name}")])
                    .output();
                let Ok(result) = result else {
                    eprintln!("Не удалось запустить smartctl");
                    return 1;
                };
                let parsed: serde_json::Value = match serde_json::from_slice(&result.stdout) {
                    Ok(parsed) => parsed,
                    Err(_) => {
                        output_lines.push(format!("{name}|UNKNOWN"));
                        continue;
                    }
                };
                let health = match parsed.pointer("/smart_status/passed") {
                    Some(serde_json::Value::Bool(true)) => "PASSED",
                    Some(serde_json::Value::Bool(false)) => "FAILED",
                    _ => "UNKNOWN",
                };
                output_lines.push(format!("{name}|{health}"));
            }
            println!("{}", output_lines.join("\n"));
            return 0;
        }
        "rgb" if arguments.len() == 9 => {
            let parsed = || -> Result<_, String> {
                let effect = arguments[1]
                    .parse::<u8>()
                    .map_err(|_| "неверный эффект".to_owned())?;
                let brightness = arguments[2]
                    .parse::<u8>()
                    .map_err(|_| "неверная яркость".to_owned())?;
                let speed = arguments[3]
                    .parse::<u8>()
                    .map_err(|_| "неверная скорость".to_owned())?;
                let direction = arguments[4]
                    .parse::<u8>()
                    .map_err(|_| "неверное направление".to_owned())?;
                let colors = [
                    parse_color(&arguments[5])?,
                    parse_color(&arguments[6])?,
                    parse_color(&arguments[7])?,
                    parse_color(&arguments[8])?,
                ];
                Ok((effect, brightness, speed, direction, colors))
            };
            match parsed() {
                Ok((effect, brightness, speed, direction, colors)) => {
                    lighting::apply(effect, brightness, speed, direction, colors)
                }
                Err(error) => {
                    eprintln!("Некорректная RGB-команда: {error}");
                    return 2;
                }
            }
        }
        _ => {
            eprintln!("Неизвестная или некорректная команда аппаратного управления");
            return 2;
        }
    };

    match result {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("Не удалось применить настройку: {error}");
            1
        }
    }
}

/// Всё, от чего зависит вид кнопок профилей: список, активный, драйвер, питание.
type ProfileButtonsState = (Vec<String>, Option<String>, bool, Option<bool>);

/// Список сценариев в строке приложения и имя процесса этого приложения.
type AppLinkControl = (DropDown, Option<String>);

#[derive(Clone)]
struct ViewState {
    current_profile: Label,
    battery: Label,
    battery_health: Label,
    battery_time: Label,
    battery_calibration_state: Label,
    battery_calibration_button: Button,
    window: ApplicationWindow,
    gpu: Label,
    gpu_stats: Label,
    amd_gpu_stats: Label,
    cpu_cores: Label,
    network_rates: Label,
    cpu_load: Label,
    gpu_load: Label,
    memory: Label,
    checkup_memory: Label,
    checkup_storage: Label,
    checkup_smart: Label,
    display_saver_state: Label,
    display_saver_button: Button,
    display_saver_enabled: Rc<Cell<bool>>,
    display_original_mode: Rc<RefCell<Option<(String, String)>>>,
    display_last_power_state: Rc<Cell<Option<bool>>>,
    blue_light_state: Label,
    blue_light_level: DropDown,
    blue_light_controller: Rc<RefCell<BlueLightController>>,
    cpu_temp: Label,
    gpu_temp: Label,
    nvme_temp: Label,
    fan_state: Label,
    home_fan_state: Label,
    fan_rpm_state: Label,
    home_fan_rpm_state: Label,
    temperature_unit: DropDown,
    fahrenheit: Rc<Cell<bool>>,
    monitor_temperature_unit: Label,
    driver_state: Label,
    driver_install_button: Button,
    status: Label,
    temperatures: GtkBox,
    profile_buttons: GtkBox,
    home_scenario_choice: DropDown,
    home_scenario_apply: Button,
    favorite_apps_view: gtk::FlowBox,
    favorite_app_ids: Rc<RefCell<HashSet<String>>>,
    app_link_controls: Rc<RefCell<Vec<AppLinkControl>>>,
    fan_cpu: Scale,
    fan_gpu: Scale,
    limiter_button: Button,
    lcd_overdrive_button: Button,
    boot_sound_button: Button,
    backlight_timeout_button: Button,
    usb_charging_button: Button,
    gpu_mode_state: Label,
    gpu_mode_choice: DropDown,
    gpu_mode_apply: Button,
    gpu_mode_initial: Option<u8>,
    gpu_mode_pending_reboot: Rc<Cell<bool>>,
    // Последние значения, уже показанные в виджетах. Виджет перезаписывается только
    // при их изменении, чтобы обновление раз в 2 секунды не сбрасывало выбор пользователя.
    shown_fans: Rc<Cell<Option<(u8, u8)>>>,
    shown_gpu_mode: Rc<Cell<Option<u8>>>,
    shown_driver: Rc<Cell<Option<bool>>>,
    shown_profiles: Rc<RefCell<Option<ProfileButtonsState>>>,
    refreshing: Rc<Cell<bool>>,
    rgb_effect: DropDown,
    rgb_brightness: Scale,
    rgb_speed: Scale,
    rgb_direction: DropDown,
    rgb_colors: Vec<ColorButton>,
    scenario_name: gtk::Entry,
    scenario_apps: gtk::Entry,
    scenario_profile_ac: DropDown,
    scenario_profile_battery: DropDown,
    scenario_fan_cpu: Scale,
    scenario_fan_gpu: Scale,
    scenario_rgb_effect: DropDown,
    scenario_rgb_brightness: Scale,
    scenario_rgb_speed: Scale,
    scenario_rgb_direction: DropDown,
    scenario_rgb_colors: Vec<ColorButton>,
    scenario_audio_preset: DropDown,
    audio_preset_choices: Vec<String>,
    audio_open_button: Button,
    scenario_list: GtkBox,
    scenario_save_button: Button,
    scenario_cancel_button: Button,
    editing_scenario: Rc<RefCell<Option<String>>>,
    profile_choices: Vec<String>,
    scenarios: Rc<RefCell<ScenarioStore>>,
    active_scenario: Rc<RefCell<Option<String>>>,
    last_profile_sync: Rc<RefCell<Option<(bool, String)>>>,
    previous_linked_apps: Rc<RefCell<HashSet<String>>>,
    history: Rc<RefCell<ChartHistory>>,
    charts: Vec<DrawingArea>,
    last_snapshot: Rc<RefCell<Snapshot>>,
}

#[derive(Default)]
struct ChartHistory {
    cpu_temperature: Vec<f64>,
    gpu_temperature: Vec<f64>,
    cpu_load: Vec<f64>,
    gpu_load: Vec<f64>,
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct DisplaySaverSettings {
    enabled: bool,
    output: Option<String>,
    original_mode: Option<String>,
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct AppSettings {
    fahrenheit: bool,
}

#[derive(Clone, Copy)]
enum ChartKind {
    CpuTemp,
    GpuTemp,
    CpuLoad,
    GpuLoad,
}

fn build_window(app: &Application) {
    if let Some(existing) = app.active_window() {
        existing.present();
        return;
    }
    install_theme();
    let snapshot = collect_snapshot();
    let last_snapshot = Rc::new(RefCell::new(snapshot.clone()));
    let app_settings = load_app_settings();
    let fahrenheit = Rc::new(Cell::new(app_settings.fahrenheit));

    let window = ApplicationWindow::builder()
        .application(app)
        .title("Nitro Control")
        .default_width(1180)
        .default_height(780)
        .build();

    let root = GtkBox::new(Orientation::Horizontal, 0);
    root.add_css_class("app-root");
    let sidebar = GtkBox::new(Orientation::Vertical, 8);
    sidebar.set_width_request(210);
    sidebar.set_margin_top(24);
    sidebar.set_margin_bottom(24);
    sidebar.set_margin_start(18);
    sidebar.set_margin_end(12);
    sidebar.add_css_class("sidebar");

    let brand = Label::new(None);
    brand.set_markup(
        "<span size='x-large' weight='bold'>NITRO <span foreground='#ff6b2c'>CONTROL</span></span>",
    );
    brand.set_halign(Align::Start);
    brand.set_margin_bottom(28);
    sidebar.append(&brand);

    let stack = Stack::new();
    stack.set_transition_type(StackTransitionType::Crossfade);
    stack.set_transition_duration(150);
    stack.set_hexpand(true);
    stack.set_vexpand(true);

    let current_profile = Label::new(Some("—"));
    current_profile.add_css_class("big-value");
    let battery = Label::new(Some("—"));
    battery.add_css_class("big-value");
    let battery_health = Label::new(Some("Состояние аккумулятора: проверка…"));
    battery_health.set_halign(Align::Start);
    let battery_time = Label::new(Some("Оценка времени работы: недоступна"));
    battery_time.set_halign(Align::Start);
    let battery_calibration_state =
        Label::new(Some("Калибровка доступна после установки Linuwu-Sense"));
    battery_calibration_state.set_halign(Align::Start);
    let battery_calibration_button = Button::with_label("Калибровка · нужен драйвер");
    let gpu = Label::new(Some("—"));
    gpu.add_css_class("big-value");
    let gpu_stats = Label::new(Some("Ожидание датчиков NVIDIA"));
    let amd_gpu_stats = Label::new(Some("Ожидание датчиков AMD"));
    let cpu_cores = Label::new(Some("Сбор данных по ядрам…"));
    cpu_cores.set_halign(Align::Start);
    let network_rates = Label::new(Some("Сбор данных о сети…"));
    network_rates.set_halign(Align::Start);
    let cpu_load = Label::new(Some("—"));
    cpu_load.add_css_class("big-value");
    let gpu_load = Label::new(Some("—"));
    gpu_load.add_css_class("big-value");
    let memory = Label::new(Some("—"));
    memory.add_css_class("big-value");
    let checkup_memory = Label::new(Some("—"));
    checkup_memory.set_halign(Align::Start);
    let checkup_storage = Label::new(Some("Хранилище: проверка…"));
    checkup_storage.set_halign(Align::Start);
    let checkup_smart = Label::new(Some("SMART накопителей ещё не проверен"));
    checkup_smart.set_halign(Align::Start);
    let display_settings = load_display_saver_settings();
    let display_saver_state = Label::new(Some(if display_settings.enabled {
        "Экономия экрана включена · проверяю питание…"
    } else {
        "Экономия экрана выключена"
    }));
    display_saver_state.set_halign(Align::Start);
    let display_saver_button = Button::with_label(if display_settings.enabled {
        "Выключить экономию экрана"
    } else {
        "Включить экономию экрана"
    });
    let display_saver_enabled = Rc::new(Cell::new(display_settings.enabled));
    let display_original_mode = Rc::new(RefCell::new(
        display_settings.output.zip(display_settings.original_mode),
    ));
    let display_last_power_state = Rc::new(Cell::new(None));
    let blue_light_state = muted_label("Фильтр синего света выключен");
    blue_light_state.set_halign(Align::Start);
    let blue_light_level = DropDown::from_strings(&[
        "Выключен",
        "Слабый · 5000 K",
        "Средний · 4300 K",
        "Сильный · 3800 K",
    ]);
    let blue_light_controller = Rc::new(RefCell::new(BlueLightController::default()));
    let cpu_temp = Label::new(Some("—"));
    cpu_temp.add_css_class("big-value");
    let gpu_temp = Label::new(Some("—"));
    gpu_temp.add_css_class("big-value");
    let nvme_temp = Label::new(Some("—"));
    nvme_temp.add_css_class("big-value");
    let fan_state = Label::new(Some("Автоматическая кривая прошивки"));
    let home_fan_state = Label::new(Some("Уровень команд вентиляторов недоступен"));
    home_fan_state.set_halign(Align::Start);
    let fan_rpm_state = Label::new(Some("RPM: датчики не обнаружены"));
    fan_rpm_state.set_halign(Align::Start);
    let home_fan_rpm_state = Label::new(Some("RPM: датчики не обнаружены"));
    home_fan_rpm_state.set_halign(Align::Start);
    let temperature_unit = DropDown::from_strings(&["Цельсий · °C", "Фаренгейт · °F"]);
    temperature_unit.set_selected(u32::from(app_settings.fahrenheit));
    let monitor_temperature_unit = Label::new(Some("Температура в графиках: °C"));
    monitor_temperature_unit.set_halign(Align::Start);
    let driver_state = Label::new(Some("Драйвер управления не найден"));
    let driver_install_button = Button::with_label("Установить Linuwu-Sense");
    let status = Label::new(Some("Готово"));
    status.set_halign(Align::Start);
    status.add_css_class("muted");
    let temperatures = GtkBox::new(Orientation::Vertical, 6);
    let profile_buttons = GtkBox::new(Orientation::Horizontal, 8);
    let fan_cpu = fan_scale();
    let fan_gpu = fan_scale();
    let limiter_button = Button::with_label("Загрузить состояние…");
    let lcd_overdrive_button = Button::with_label("Загрузить состояние…");
    let boot_sound_button = Button::with_label("Загрузить состояние…");
    let backlight_timeout_button = Button::with_label("Загрузить состояние…");
    let usb_charging_button = Button::with_label("Загрузить состояние…");
    let gpu_mode_state = muted_label("Режим GPU не предоставлен драйвером");
    let gpu_mode_choice = DropDown::from_strings(&["Optimus", "Только NVIDIA"]);
    let gpu_mode_apply = Button::with_label("Записать режим GPU");
    gpu_mode_apply.add_css_class("accent-button");
    let rgb_effect = DropDown::from_strings(&[
        "Статичный цвет",
        "Дыхание",
        "Неон",
        "Волна",
        "Зум",
        "Метеор",
        "Случайные вспышки",
    ]);
    let rgb_brightness = Scale::with_range(Orientation::Horizontal, 0.0, 100.0, 1.0);
    rgb_brightness.set_value(100.0);
    rgb_brightness.set_draw_value(true);
    let rgb_speed = Scale::with_range(Orientation::Horizontal, 0.0, 10.0, 1.0);
    rgb_speed.set_value(5.0);
    rgb_speed.set_draw_value(true);
    let rgb_direction = DropDown::from_strings(&["Слева направо", "Справа налево"]);
    let rgb_colors: Vec<ColorButton> = (0..4).map(|_| ColorButton::new()).collect();
    for (index, color) in rgb_colors.iter().enumerate() {
        color.set_title(&format!("Цвет зоны {}", index + 1));
        color.set_rgba(&gtk::gdk::RGBA::new(1.0, 0.35, 0.12, 1.0));
    }
    let profile_items: Vec<&str> = snapshot.profiles.iter().map(String::as_str).collect();
    let scenario_profile_ac = DropDown::from_strings(&profile_items);
    let scenario_profile_battery = DropDown::from_strings(&profile_items);
    let ac_selection = snapshot
        .profile
        .as_deref()
        .and_then(|profile| snapshot.profiles.iter().position(|item| item == profile))
        .unwrap_or(0);
    let battery_selection = snapshot
        .profiles
        .iter()
        .position(|profile| profile == "low-power" || profile == "eco")
        .or_else(|| {
            snapshot
                .profiles
                .iter()
                .position(|profile| profile == "balanced")
        })
        .unwrap_or(0);
    scenario_profile_ac.set_selected(ac_selection as u32);
    scenario_profile_battery.set_selected(battery_selection as u32);
    let scenario_fan_cpu = fan_scale();
    let scenario_fan_gpu = fan_scale();
    let scenario_rgb_effect = DropDown::from_strings(&[
        "Статичный цвет",
        "Дыхание",
        "Неон",
        "Волна",
        "Зум",
        "Метеор",
        "Случайные вспышки",
    ]);
    let scenario_rgb_brightness = Scale::with_range(Orientation::Horizontal, 0.0, 100.0, 1.0);
    scenario_rgb_brightness.set_value(100.0);
    scenario_rgb_brightness.set_draw_value(true);
    let scenario_rgb_speed = Scale::with_range(Orientation::Horizontal, 0.0, 10.0, 1.0);
    scenario_rgb_speed.set_value(5.0);
    scenario_rgb_speed.set_draw_value(true);
    let scenario_rgb_direction = DropDown::from_strings(&["Слева направо", "Справа налево"]);
    let audio_preset_choices = available_easyeffects_presets();
    let mut audio_preset_labels = vec!["Без изменений".to_owned()];
    audio_preset_labels.extend(
        audio_preset_choices
            .iter()
            .map(|name| builtin_audio_preset_label(name).unwrap_or_else(|| name.clone())),
    );
    let audio_preset_labels: Vec<&str> = audio_preset_labels.iter().map(String::as_str).collect();
    let scenario_audio_preset = DropDown::from_strings(&audio_preset_labels);
    let audio_open_button = Button::with_label("Открыть EasyEffects");
    let scenario_rgb_colors: Vec<ColorButton> = (0..4).map(|_| ColorButton::new()).collect();
    for (index, color) in scenario_rgb_colors.iter().enumerate() {
        color.set_title(&format!("Цвет сценария · зона {}", index + 1));
        color.set_rgba(&gtk::gdk::RGBA::new(1.0, 0.35, 0.12, 1.0));
    }
    let scenario_name = gtk::Entry::builder()
        .placeholder_text("Имя сценария, например «Игры»")
        .hexpand(true)
        .build();
    let scenario_apps = gtk::Entry::builder()
        .placeholder_text("Процессы для авто-переключения: steam, cs2")
        .hexpand(true)
        .build();
    let scenario_list = GtkBox::new(Orientation::Vertical, 8);
    let scenario_save_button = Button::with_label("Сохранить сценарий");
    scenario_save_button.add_css_class("accent-button");
    let scenario_cancel_button = Button::with_label("Отмена");
    scenario_cancel_button.set_visible(false);
    let editing_scenario = Rc::new(RefCell::new(None));
    let scenarios = Rc::new(RefCell::new(ScenarioStore::load()));
    let scenario_names: Vec<String> = scenarios
        .borrow()
        .scenarios
        .iter()
        .map(|scenario| scenario.name.clone())
        .collect();
    let scenario_name_labels: Vec<&str> = scenario_names.iter().map(String::as_str).collect();
    let home_scenario_choice = DropDown::from_strings(if scenario_name_labels.is_empty() {
        &["Нет сохранённых сценариев"]
    } else {
        &scenario_name_labels
    });
    let home_scenario_apply = Button::with_label("Применить сценарий");
    home_scenario_apply.set_sensitive(!scenario_names.is_empty());
    let favorite_apps_view = gtk::FlowBox::new();
    favorite_apps_view.set_selection_mode(gtk::SelectionMode::None);
    favorite_apps_view.set_row_spacing(6);
    favorite_apps_view.set_column_spacing(6);
    favorite_apps_view.set_max_children_per_line(4);
    let favorite_app_ids = Rc::new(RefCell::new(load_favorite_app_ids()));
    let app_link_controls = Rc::new(RefCell::new(Vec::new()));
    let active_scenario = Rc::new(RefCell::new(None));
    let last_profile_sync = Rc::new(RefCell::new(None));
    let gpu_mode_pending_reboot = Rc::new(Cell::new(false));
    let previous_linked_apps = Rc::new(RefCell::new(HashSet::new()));
    let history = Rc::new(RefCell::new(ChartHistory::default()));
    let charts = vec![
        chart_widget(history.clone(), ChartKind::CpuTemp, fahrenheit.clone()),
        chart_widget(history.clone(), ChartKind::GpuTemp, fahrenheit.clone()),
        chart_widget(history.clone(), ChartKind::CpuLoad, fahrenheit.clone()),
        chart_widget(history.clone(), ChartKind::GpuLoad, fahrenheit.clone()),
    ];
    let refs = ViewState {
        window: window.clone(),
        current_profile: current_profile.clone(),
        battery: battery.clone(),
        battery_health: battery_health.clone(),
        battery_time: battery_time.clone(),
        battery_calibration_state: battery_calibration_state.clone(),
        battery_calibration_button: battery_calibration_button.clone(),
        gpu: gpu.clone(),
        gpu_stats: gpu_stats.clone(),
        amd_gpu_stats: amd_gpu_stats.clone(),
        cpu_cores: cpu_cores.clone(),
        network_rates: network_rates.clone(),
        cpu_load: cpu_load.clone(),
        gpu_load: gpu_load.clone(),
        memory: memory.clone(),
        checkup_memory: checkup_memory.clone(),
        checkup_storage: checkup_storage.clone(),
        checkup_smart: checkup_smart.clone(),
        display_saver_state: display_saver_state.clone(),
        display_saver_button: display_saver_button.clone(),
        display_saver_enabled: display_saver_enabled.clone(),
        display_original_mode: display_original_mode.clone(),
        display_last_power_state: display_last_power_state.clone(),
        blue_light_state: blue_light_state.clone(),
        blue_light_level: blue_light_level.clone(),
        blue_light_controller: blue_light_controller.clone(),
        cpu_temp: cpu_temp.clone(),
        gpu_temp: gpu_temp.clone(),
        nvme_temp: nvme_temp.clone(),
        fan_state: fan_state.clone(),
        home_fan_state: home_fan_state.clone(),
        fan_rpm_state: fan_rpm_state.clone(),
        home_fan_rpm_state: home_fan_rpm_state.clone(),
        temperature_unit: temperature_unit.clone(),
        fahrenheit: fahrenheit.clone(),
        monitor_temperature_unit: monitor_temperature_unit.clone(),
        driver_state: driver_state.clone(),
        driver_install_button: driver_install_button.clone(),
        status: status.clone(),
        temperatures: temperatures.clone(),
        profile_buttons: profile_buttons.clone(),
        home_scenario_choice: home_scenario_choice.clone(),
        home_scenario_apply: home_scenario_apply.clone(),
        favorite_apps_view: favorite_apps_view.clone(),
        favorite_app_ids: favorite_app_ids.clone(),
        app_link_controls: app_link_controls.clone(),
        fan_cpu: fan_cpu.clone(),
        fan_gpu: fan_gpu.clone(),
        limiter_button: limiter_button.clone(),
        lcd_overdrive_button: lcd_overdrive_button.clone(),
        boot_sound_button: boot_sound_button.clone(),
        backlight_timeout_button: backlight_timeout_button.clone(),
        usb_charging_button: usb_charging_button.clone(),
        gpu_mode_state: gpu_mode_state.clone(),
        gpu_mode_choice: gpu_mode_choice.clone(),
        gpu_mode_apply: gpu_mode_apply.clone(),
        gpu_mode_initial: snapshot.gpu_mode,
        gpu_mode_pending_reboot: gpu_mode_pending_reboot.clone(),
        shown_fans: Rc::default(),
        shown_gpu_mode: Rc::default(),
        shown_driver: Rc::default(),
        shown_profiles: Rc::default(),
        refreshing: Rc::default(),
        rgb_effect: rgb_effect.clone(),
        rgb_brightness: rgb_brightness.clone(),
        rgb_speed: rgb_speed.clone(),
        rgb_direction: rgb_direction.clone(),
        rgb_colors: rgb_colors.clone(),
        scenario_name: scenario_name.clone(),
        scenario_apps: scenario_apps.clone(),
        scenario_profile_ac: scenario_profile_ac.clone(),
        scenario_profile_battery: scenario_profile_battery.clone(),
        scenario_fan_cpu: scenario_fan_cpu.clone(),
        scenario_fan_gpu: scenario_fan_gpu.clone(),
        scenario_rgb_effect: scenario_rgb_effect.clone(),
        scenario_rgb_brightness: scenario_rgb_brightness.clone(),
        scenario_rgb_speed: scenario_rgb_speed.clone(),
        scenario_rgb_direction: scenario_rgb_direction.clone(),
        scenario_rgb_colors: scenario_rgb_colors.clone(),
        scenario_audio_preset: scenario_audio_preset.clone(),
        audio_preset_choices: audio_preset_choices.clone(),
        audio_open_button: audio_open_button.clone(),
        scenario_list: scenario_list.clone(),
        scenario_save_button: scenario_save_button.clone(),
        scenario_cancel_button: scenario_cancel_button.clone(),
        editing_scenario: editing_scenario.clone(),
        profile_choices: snapshot.profiles.clone(),
        scenarios: scenarios.clone(),
        active_scenario: active_scenario.clone(),
        last_profile_sync: last_profile_sync.clone(),
        previous_linked_apps: previous_linked_apps.clone(),
        history: history.clone(),
        charts: charts.clone(),
        last_snapshot: last_snapshot.clone(),
    };

    stack.add_named(&home_page(&refs, &snapshot), Some("home"));
    stack.add_named(&mode_page(&refs, &snapshot), Some("mode"));
    stack.add_named(&fan_page(&refs), Some("fans"));
    stack.add_named(&monitor_page(&refs), Some("monitor"));
    stack.add_named(&checkup_page(&refs), Some("checkup"));
    stack.add_named(&app_center_page(&refs), Some("apps"));
    stack.add_named(&lighting_page(&refs), Some("lighting"));
    stack.add_named(&settings_page(&refs), Some("settings"));

    for (name, title, icon) in [
        ("home", "Главная", "⌂"),
        ("mode", "Режимы", "◈"),
        ("fans", "Вентиляторы", "◉"),
        ("lighting", "Подсветка", "✦"),
        ("monitor", "Мониторинг", "▥"),
        ("checkup", "Проверка", "✓"),
        ("apps", "Приложения", "▦"),
        ("settings", "Настройки", "⚙"),
    ] {
        let button = Button::with_label(&format!("{icon}   {title}"));
        button.add_css_class("nav-button");
        let stack_ref = stack.clone();
        button.connect_clicked(move |_| stack_ref.set_visible_child_name(name));
        sidebar.append(&button);
    }

    let spacer = GtkBox::new(Orientation::Vertical, 0);
    spacer.set_vexpand(true);
    sidebar.append(&spacer);
    let machine = Label::new(Some("ACER NITRO V 16S AI\nANV16S-41"));
    machine.set_halign(Align::Start);
    machine.add_css_class("muted");
    sidebar.append(&machine);

    root.append(&sidebar);
    let content = GtkBox::new(Orientation::Vertical, 12);
    content.set_margin_top(18);
    content.set_margin_bottom(16);
    content.set_margin_end(24);
    content.set_hexpand(true);
    let header = GtkBox::new(Orientation::Horizontal, 0);
    header.set_margin_bottom(8);
    header.append(&status);
    content.append(&header);
    let scrolled = gtk::ScrolledWindow::new();
    scrolled.set_vexpand(true);
    scrolled.set_hexpand(true);
    scrolled.set_child(Some(&stack));
    content.append(&scrolled);
    root.append(&content);
    window.set_child(Some(&root));

    refresh_views(&refs);
    setup_actions(&refs);

    record_history(&refs, &snapshot);

    let refs_timer = refs.clone();
    gtk::glib::timeout_add_local(Duration::from_secs(2), move || {
        // Если предыдущий опрос датчиков ещё идёт, новый не запускаем.
        if !refs_timer.refreshing.replace(true) {
            let refs = refs_timer.clone();
            gtk::glib::spawn_future_local(async move {
                if let Some(next) = refresh_snapshot(&refs).await {
                    record_history(&refs, &next);
                    check_app_sync(&refs);
                    sync_active_scenario_profile(&refs);
                    sync_display_power_saver(&refs, &next);
                    for chart in &refs.charts {
                        chart.queue_draw();
                    }
                }
                refs.refreshing.set(false);
            });
        }
        gtk::glib::ControlFlow::Continue
    });

    let refs_close = refs.clone();
    window.connect_close_request(move |_| {
        refs_close.blue_light_controller.borrow_mut().stop();
        restore_display_mode_on_close(&refs_close);
        gtk::glib::Propagation::Proceed
    });

    window.present();
}

/// Читает датчики в фоновом потоке (nvidia-smi может отвечать долго),
/// а виджеты обновляет уже в потоке интерфейса.
async fn refresh_snapshot(refs: &ViewState) -> Option<Snapshot> {
    let next = gtk::gio::spawn_blocking(collect_snapshot).await.ok()?;
    *refs.last_snapshot.borrow_mut() = next.clone();
    update_labels(refs, &next);
    Some(next)
}

/// То же, что `try_setting`, но не замораживает окно, пока pkexec ждёт пароль.
async fn try_setting_in_background(operation: &[&str]) -> Result<(), String> {
    let operation: Vec<String> = operation.iter().map(|part| (*part).to_owned()).collect();
    gtk::gio::spawn_blocking(move || {
        let parts: Vec<&str> = operation.iter().map(String::as_str).collect();
        try_setting(&parts)
    })
    .await
    .unwrap_or_else(|_| Err("Фоновая операция аварийно завершилась".into()))
}

fn home_page(refs: &ViewState, snapshot: &Snapshot) -> GtkBox {
    let page = page_column(
        "Состояние ноутбука",
        "Основные показатели обновляются автоматически.",
    );
    let grid = Grid::new();
    grid.set_column_spacing(12);
    grid.set_row_spacing(12);
    grid.attach(
        &metric_card("Режим питания", &refs.current_profile, "Профиль ядра"),
        0,
        0,
        1,
        1,
    );
    grid.attach(
        &metric_card("Процессор", &refs.cpu_temp, "Температура"),
        1,
        0,
        1,
        1,
    );
    grid.attach(
        &metric_card(
            "Видеокарта",
            &refs.gpu_temp,
            if snapshot.gpu_name.is_some()
                || snapshot.amd_gpu_name.is_some()
                || snapshot.amd_gpu_load_percent.is_some()
            {
                "Температура NVIDIA / AMD"
            } else {
                "Графика не обнаружена"
            },
        ),
        2,
        0,
        1,
        1,
    );
    grid.attach(
        &metric_card("Оперативная память", &refs.memory, "Использовано"),
        0,
        1,
        1,
        1,
    );
    grid.attach(
        &metric_card("Аккумулятор", &refs.battery, "Состояние заряда"),
        1,
        1,
        1,
        1,
    );
    grid.attach(
        &metric_card("SSD", &refs.nvme_temp, "Температура накопителя"),
        2,
        1,
        1,
        1,
    );
    grid.attach(
        &metric_card("Загрузка CPU", &refs.cpu_load, "Все ядра"),
        0,
        2,
        1,
        1,
    );
    grid.attach(
        &metric_card("Загрузка GPU", &refs.gpu_load, "NVIDIA / AMD"),
        1,
        2,
        1,
        1,
    );
    page.append(&grid);

    let quick_access = card();
    quick_access.append(&section_title("Сценарий"));
    let scenario_row = GtkBox::new(Orientation::Horizontal, 8);
    scenario_row.append(&refs.home_scenario_choice);
    scenario_row.append(&refs.home_scenario_apply);
    quick_access.append(&scenario_row);
    quick_access.append(&section_title("Приложения"));
    quick_access.append(&refs.favorite_apps_view);
    page.append(&quick_access);

    page.append(&section_title("Режим питания"));
    if snapshot.profiles.is_empty() {
        page.append(&muted_label("Ядро не сообщает доступные профили питания."));
    } else {
        page.append(&muted_label(
            "Открой раздел «Режимы», чтобы изменить профиль.",
        ));
    }

    let cooling_card = card();
    cooling_card.append(&section_title("Охлаждение"));
    cooling_card.append(&refs.home_fan_state);
    cooling_card.append(&refs.home_fan_rpm_state);
    page.append(&cooling_card);

    let gpu_card = card();
    gpu_card.append(&section_title("NVIDIA GPU"));
    gpu_card.append(&refs.gpu);
    gpu_card.append(&refs.gpu_stats);
    gpu_card.append(&section_title("Встроенная графика AMD"));
    gpu_card.append(&refs.amd_gpu_stats);
    page.append(&gpu_card);
    page
}

fn mode_page(refs: &ViewState, snapshot: &Snapshot) -> GtkBox {
    let page = page_column(
        "Режимы производительности",
        "Отображаются профили, которые предоставляет ядро. С Linuwu-Sense набор зависит от питания: от батареи доступны Эко и Сбалансированный, от адаптера — Quiet, Сбалансированный, Производительность и Турбо.",
    );
    let profile_card = card();
    profile_card.append(&section_title("Профиль платформы"));
    profile_card.append(&muted_label(
        "Набор режимов зависит от драйвера, питания и BIOS.",
    ));
    profile_card.append(&refs.profile_buttons);
    if snapshot.profiles.is_empty() {
        profile_card.append(&muted_label("Доступные режимы не обнаружены."));
    }
    page.append(&profile_card);

    let note = card();
    note.append(&section_title("Сценарии"));
    note.append(&muted_label("Сценарий сохраняет режимы питания, настройки вентиляторов и подсветку. Для применения выбери режим, подходящий текущему источнику питания."));
    note.append(&muted_label("Профиль при питании от сети"));
    note.append(&refs.scenario_profile_ac);
    note.append(&muted_label("Профиль при питании от аккумулятора"));
    note.append(&refs.scenario_profile_battery);
    note.append(&labeled_scale("CPU · вентилятор", &refs.scenario_fan_cpu));
    note.append(&labeled_scale("GPU · вентилятор", &refs.scenario_fan_gpu));
    note.append(&muted_label("0% — авто · ручное управление: от 20 до 100%"));
    note.append(&section_title("Подсветка сценария"));
    note.append(&refs.scenario_rgb_effect);
    note.append(&labeled_scale("Яркость RGB", &refs.scenario_rgb_brightness));
    note.append(&labeled_scale("Скорость эффекта", &refs.scenario_rgb_speed));
    note.append(&refs.scenario_rgb_direction);
    let scenario_colors = GtkBox::new(Orientation::Horizontal, 8);
    for (index, color) in refs.scenario_rgb_colors.iter().enumerate() {
        let zone = GtkBox::new(Orientation::Vertical, 4);
        zone.append(&muted_label(&format!("Зона {}", index + 1)));
        zone.append(color);
        scenario_colors.append(&zone);
    }
    note.append(&scenario_colors);
    note.append(&section_title("Звуковой профиль · EasyEffects"));
    note.append(&muted_label("Поддерживаются пользовательские выходные пресеты EasyEffects. Они настраиваются в этой программе и не являются фирменными эффектами Acer TrueHarmony."));
    if refs.audio_preset_choices.is_empty() {
        note.append(&muted_label("Пока пресетов нет: открой EasyEffects, создай или импортируй выходной пресет, затем перезапусти Nitro Control."));
    }
    note.append(&refs.scenario_audio_preset);
    note.append(&refs.audio_open_button);
    note.append(&muted_label(
        "Связать с приложениями для автоматического переключения (имена процессов через запятую).",
    ));
    note.append(&refs.scenario_apps);
    let scenario_name_row = GtkBox::new(Orientation::Horizontal, 8);
    scenario_name_row.append(&refs.scenario_name);
    scenario_name_row.append(&refs.scenario_save_button);
    scenario_name_row.append(&refs.scenario_cancel_button);
    note.append(&scenario_name_row);
    note.append(&refs.scenario_list);
    page.append(&note);
    page
}

fn fan_page(refs: &ViewState) -> GtkBox {
    let page = page_column(
        "Охлаждение",
        "Пока драйвер отсутствует, автоматическая кривая ноутбука продолжает работать.",
    );
    let card = card();
    card.append(&section_title("Управление вентиляторами"));
    card.append(&refs.driver_state);
    card.append(&refs.driver_install_button);
    card.append(&refs.fan_state);
    card.append(&refs.fan_rpm_state);
    let buttons = GtkBox::new(Orientation::Horizontal, 8);
    let auto = Button::with_label("Авто");
    let max = Button::with_label("Максимум");
    let refs_auto = refs.clone();
    auto.connect_clicked(move |_| apply_fans(&refs_auto, 0, 0));
    let refs_max = refs.clone();
    max.connect_clicked(move |_| apply_fans(&refs_max, 100, 100));
    buttons.append(&auto);
    buttons.append(&max);
    card.append(&buttons);

    card.append(&labeled_scale("Вентилятор CPU", &refs.fan_cpu));
    card.append(&labeled_scale("Вентилятор GPU", &refs.fan_gpu));
    let apply = Button::with_label("Применить свои значения");
    apply.add_css_class("accent-button");
    let refs_apply = refs.clone();
    apply.connect_clicked(move |_| {
        apply_fans(
            &refs_apply,
            refs_apply.fan_cpu.value() as u8,
            refs_apply.fan_gpu.value() as u8,
        )
    });
    card.append(&apply);
    page.append(&card);
    page.append(&muted_label("Для защиты вентиляторов ручное значение ограничено диапазоном 20–100%; 0 означает автоматический режим."));
    page
}

fn monitor_page(refs: &ViewState) -> GtkBox {
    let page = page_column(
        "Мониторинг",
        "Датчики и графики за последние 60 минут; история собирается пока приложение запущено.",
    );
    let chart_grid = Grid::new();
    page.append(&refs.monitor_temperature_unit);
    chart_grid.set_column_spacing(12);
    chart_grid.set_row_spacing(12);
    chart_grid.attach(
        &chart_card("CPU · температура", &refs.charts[0]),
        0,
        0,
        1,
        1,
    );
    chart_grid.attach(
        &chart_card("GPU · температура", &refs.charts[1]),
        1,
        0,
        1,
        1,
    );
    chart_grid.attach(&chart_card("CPU · нагрузка", &refs.charts[2]), 0, 1, 1, 1);
    chart_grid.attach(&chart_card("GPU · нагрузка", &refs.charts[3]), 1, 1, 1, 1);
    page.append(&chart_grid);
    let temperatures_card = card();
    temperatures_card.append(&section_title("Температуры"));
    temperatures_card.append(&refs.temperatures);
    page.append(&temperatures_card);
    let performance = card();
    performance.append(&section_title("Процессор по ядрам · нагрузка и частота"));
    performance.append(&refs.cpu_cores);
    performance.append(&section_title("Сеть"));
    performance.append(&refs.network_rates);
    page.append(&performance);
    page
}

fn checkup_page(refs: &ViewState) -> GtkBox {
    let page = page_column(
        "Проверка системы",
        "Сводка по доступному состоянию батареи, памяти и системного раздела.",
    );
    let card = card();
    card.append(&section_title("Батарея"));
    card.append(&refs.battery_health);
    card.append(&refs.battery_time);
    card.append(&refs.battery_calibration_state);
    card.append(&refs.battery_calibration_button);
    card.append(&section_title("Оперативная память"));
    card.append(&refs.checkup_memory);
    card.append(&section_title("Системное хранилище"));
    card.append(&refs.checkup_storage);
    card.append(&section_title("Здоровье накопителей (SMART)"));
    card.append(&refs.checkup_smart);
    let smart_check = Button::with_label("Проверить всё");
    smart_check.add_css_class("accent-button");
    let refs_smart = refs.clone();
    smart_check.connect_clicked(move |button| {
        let refs = refs_smart.clone();
        let button = button.clone();
        button.set_sensitive(false);
        gtk::glib::spawn_future_local(async move {
            refresh_snapshot(&refs).await;
            refs.checkup_smart
                .set_text("Запрашиваю SMART-статус накопителей…");
            check_smart_health(&refs).await;
            refs.status.set_text("Проверка системы завершена");
            button.set_sensitive(true);
        });
    });
    card.append(&smart_check);
    card.append(&muted_label("Оценка батареи сравнивает текущую полную ёмкость с заводской и служит ориентиром. SMART проверяется вручную по запросу и требует системных прав."));
    page.append(&card);
    page
}

fn app_center_page(refs: &ViewState) -> GtkBox {
    let page = page_column(
        "Центр приложений",
        "Запускай приложения обычно или передавай отдельный запуск NVIDIA PRIME Render Offload.",
    );
    let card = card();
    card.append(&muted_label("Запуск на NVIDIA влияет только на выбранное приложение; это не глобальный режим NVIDIA GPU only."));
    let search = SearchEntry::new();
    search.set_placeholder_text(Some("Найти приложение…"));
    let list = ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::None);
    let nvidia_available = Path::new("/proc/driver/nvidia/gpus").exists();
    let status = muted_label("Приложения загружаются…");
    card.append(&search);
    card.append(&list);
    card.append(&status);
    page.append(&card);

    let list_changed = list.clone();
    let status_changed = status.clone();
    let refs_changed = refs.clone();
    search.connect_search_changed(move |entry| {
        populate_app_list(
            &list_changed,
            &status_changed,
            &entry.text(),
            nvidia_available,
            &refs_changed,
        );
    });
    populate_app_list(&list, &status, "", nvidia_available, refs);
    page
}

fn populate_app_list(
    list: &ListBox,
    status: &Label,
    query: &str,
    nvidia_available: bool,
    refs: &ViewState,
) {
    refs.app_link_controls.borrow_mut().clear();
    while let Some(child) = list.first_child() {
        list.remove(&child);
    }
    let query = query.trim().to_lowercase();
    let mut apps: Vec<_> = gtk::gio::AppInfo::all()
        .into_iter()
        .filter(|app| app.should_show())
        .filter(|app| {
            query.is_empty()
                || app.display_name().to_lowercase().contains(&query)
                || app
                    .description()
                    .is_some_and(|description| description.to_lowercase().contains(&query))
        })
        .collect();
    apps.sort_by_key(|app| app.display_name().to_lowercase());
    for app in &apps {
        let process_name = app
            .executable()
            .file_name()
            .map(|name| name.to_string_lossy().to_lowercase());
        let row = GtkBox::new(Orientation::Horizontal, 12);
        row.set_margin_top(5);
        row.set_margin_bottom(5);
        let name = Label::new(Some(&app.display_name()));
        name.set_halign(Align::Start);
        name.set_hexpand(true);
        let launch = Button::with_label("Запустить");
        let app_normal = app.clone();
        let status_launch = status.clone();
        launch.connect_clicked(move |_| {
            match app_normal.launch(&[], None::<&gtk::gio::AppLaunchContext>) {
                Ok(()) => {
                    status_launch.set_text(&format!("Запущено: {}", app_normal.display_name()))
                }
                Err(error) => {
                    status_launch.set_text(&format!("Не удалось запустить приложение: {error}"))
                }
            }
        });
        let nvidia = Button::with_label("На NVIDIA");
        nvidia.set_sensitive(nvidia_available);
        nvidia.set_tooltip_text(Some(
            "Запустить отдельное приложение через NVIDIA PRIME Render Offload",
        ));
        let app_nvidia = app.clone();
        let status_nvidia = status.clone();
        nvidia.connect_clicked(move |_| {
            let context = gtk::gio::AppLaunchContext::new();
            context.setenv("__NV_PRIME_RENDER_OFFLOAD", "1");
            context.setenv("__GLX_VENDOR_LIBRARY_NAME", "nvidia");
            context.setenv("__VK_LAYER_NV_optimus", "NVIDIA_only");
            match app_nvidia.launch(&[], Some(&context)) {
                Ok(()) => status_nvidia.set_text(&format!(
                    "Запрос запуска на NVIDIA отправлен: {}",
                    app_nvidia.display_name()
                )),
                Err(error) => {
                    status_nvidia.set_text(&format!("Не удалось запустить на NVIDIA: {error}"))
                }
            }
        });
        let app_id = app.id().map(|id| id.to_string());
        let favorite = Button::with_label(
            if app_id
                .as_ref()
                .is_some_and(|id| refs.favorite_app_ids.borrow().contains(id))
            {
                "★"
            } else {
                "☆"
            },
        );
        favorite.set_tooltip_text(Some("Закрепить или убрать приложение с главного экрана"));
        favorite.set_sensitive(app_id.is_some());
        let refs_favorite = refs.clone();
        let status_favorite = status.clone();
        let favorite_button = favorite.clone();
        favorite.connect_clicked(move |_| {
            let Some(app_id) = app_id.as_deref() else {
                return;
            };
            match toggle_favorite_app(&refs_favorite, app_id) {
                Ok(pinned) => {
                    favorite_button.set_label(if pinned { "★" } else { "☆" });
                    status_favorite.set_text(if pinned {
                        "Приложение закреплено на главном экране"
                    } else {
                        "Приложение убрано с главного экрана"
                    });
                }
                Err(error) => {
                    status_favorite.set_text(&format!("Не удалось сохранить избранное: {error}"))
                }
            }
        });
        let mut scenario_labels = vec!["Не связывать".to_owned()];
        let scenarios = refs.scenarios.borrow().scenarios.clone();
        scenario_labels.extend(scenarios.iter().map(|scenario| scenario.name.clone()));
        let scenario_label_refs: Vec<&str> = scenario_labels.iter().map(String::as_str).collect();
        let scenario_choice = DropDown::from_strings(&scenario_label_refs);
        scenario_choice.set_tooltip_text(Some(
            "Сценарий, который будет включаться при запуске приложения",
        ));
        let linked_scenario = process_name.as_ref().and_then(|process_name| {
            scenarios.iter().position(|scenario| {
                scenario
                    .linked_apps
                    .iter()
                    .any(|linked| linked == process_name)
            })
        });
        scenario_choice.set_selected(linked_scenario.map_or(0, |index| index as u32 + 1));
        refs.app_link_controls
            .borrow_mut()
            .push((scenario_choice.clone(), process_name.clone()));
        scenario_choice.set_sensitive(process_name.is_some());
        let link = Button::with_label("Сохранить связь");
        link.set_sensitive(process_name.is_some());
        let refs_link = refs.clone();
        let status_link = status.clone();
        let process_link = process_name.clone();
        let scenario_choice_link = scenario_choice.clone();
        link.connect_clicked(move |_| {
            let Some(process_name) = process_link.as_deref() else {
                status_link.set_text("Не удалось определить исполняемый файл приложения");
                return;
            };
            save_app_scenario_link(
                &refs_link,
                &status_link,
                process_name,
                scenario_choice_link.selected() as usize,
            );
        });
        row.append(&name);
        row.append(&favorite);
        row.append(&launch);
        row.append(&nvidia);
        row.append(&scenario_choice);
        row.append(&link);
        list.append(&row);
    }
    status.set_text(if apps.is_empty() {
        "Подходящие приложения не найдены"
    } else {
        "Выбери приложение для запуска или привяжи к нему сценарий"
    });
}

fn save_app_scenario_link(refs: &ViewState, status: &Label, process_name: &str, selected: usize) {
    let mut updated = refs.scenarios.borrow().clone();
    for scenario in &mut updated.scenarios {
        scenario.linked_apps.retain(|linked| linked != process_name);
    }
    if selected > 0 {
        let Some(scenario) = updated.scenarios.get_mut(selected - 1) else {
            let message = "Список сценариев изменился; обнови Центр приложений";
            refs.status.set_text(message);
            status.set_text(message);
            return;
        };
        scenario.linked_apps.push(process_name.to_owned());
        scenario.linked_apps.sort();
        scenario.linked_apps.dedup();
    }
    match updated.save() {
        Ok(()) => {
            *refs.scenarios.borrow_mut() = updated;
            refresh_scenario_list(refs);
            let message = if selected == 0 {
                format!("Связь приложения «{process_name}» со сценарием удалена")
            } else {
                format!("Приложение «{process_name}» связано со сценарием")
            };
            refs.status.set_text(&message);
            status.set_text(&message);
        }
        Err(error) => {
            let message = format!("Не удалось сохранить связь: {error}");
            refs.status.set_text(&message);
            status.set_text(&message);
        }
    }
}

fn lighting_page(refs: &ViewState) -> GtkBox {
    let page = page_column(
        "Подсветка клавиатуры",
        "У ANV16S-41 клавиатура использует отдельный ENE HID-контроллер.",
    );
    let card = card();
    card.append(&section_title("Эффект подсветки"));
    card.append(&refs.rgb_effect);
    card.append(&labeled_scale("Яркость", &refs.rgb_brightness));
    card.append(&labeled_scale("Скорость эффекта", &refs.rgb_speed));
    card.append(&refs.rgb_direction);
    card.append(&section_title("Цвет четырёх зон"));
    let colors = GtkBox::new(Orientation::Horizontal, 10);
    for (index, color) in refs.rgb_colors.iter().enumerate() {
        let zone = GtkBox::new(Orientation::Vertical, 4);
        let label = muted_label(&format!("Зона {}", index + 1));
        zone.append(&label);
        zone.append(color);
        colors.append(&zone);
    }
    card.append(&colors);
    let apply = Button::with_label("Применить подсветку");
    apply.add_css_class("accent-button");
    let refs_apply = refs.clone();
    apply.connect_clicked(move |_| apply_lighting(&refs_apply));
    card.append(&apply);
    card.append(&muted_label("Цвет и эффект применяются по нажатию кнопки. Контроллер сбрасывает подсветку после полного выключения."));
    page.append(&card);
    page
}

fn settings_page(refs: &ViewState) -> GtkBox {
    let page = page_column(
        "Персональные настройки",
        "Функции, доступные через обнаруженный драйвер.",
    );
    let card = card();
    card.append(&section_title("Единицы температуры"));
    card.append(&refs.temperature_unit);
    card.append(&section_title("Режим GPU"));
    card.append(&refs.gpu_mode_state);
    card.append(&refs.gpu_mode_choice);
    card.append(&refs.gpu_mode_apply);
    card.append(&muted_label(
        "Optimus / NVIDIA GPU only. Изменение режима прошивки вступит в силу после ручной перезагрузки.",
    ));
    card.append(&section_title("Аккумулятор"));
    card.append(&muted_label(
        "Ограничитель заряда — до 80% (когда поддерживается драйвером).",
    ));
    card.append(&refs.limiter_button);
    card.append(&section_title("Экран и загрузка"));
    card.append(&section_title("BlueLight Shield · фильтр синего света"));
    card.append(&muted_label("Приблизительный программный оттенок для встроенного экрана. Требует wlsunset и поддержки gamma-control в Wayland; это не фирменные уровни Acer."));
    card.append(&refs.blue_light_state);
    card.append(&refs.blue_light_level);
    let apply_blue_light = Button::with_label("Применить оттенок");
    apply_blue_light.add_css_class("accent-button");
    let refs_blue_light = refs.clone();
    apply_blue_light.connect_clicked(move |_| apply_blue_light_filter(&refs_blue_light));
    card.append(&apply_blue_light);
    card.append(&muted_label("На батарее переключает встроенный экран на доступную более низкую частоту. Работает, пока Nitro Control открыт в Niri."));
    card.append(&refs.display_saver_state);
    card.append(&refs.display_saver_button);
    card.append(&refs.lcd_overdrive_button);
    card.append(&refs.boot_sound_button);
    card.append(&refs.backlight_timeout_button);
    card.append(&section_title("USB-питание при выключенном ноутбуке"));
    card.append(&muted_label(
        "Выбери порог заряда, до которого USB-порт будет подавать питание в выключенном состоянии.",
    ));
    card.append(&refs.usb_charging_button);
    page.append(&card);
    page.append(&muted_label(
        "Статус драйвера также отображается на странице охлаждения.",
    ));
    page
}

fn setup_actions(refs: &ViewState) {
    let snapshot = refs.last_snapshot.borrow().clone();
    add_profile_buttons(refs, &snapshot);

    let refs_temperature_unit = refs.clone();
    refs.temperature_unit
        .connect_selected_notify(move |choice| {
            let fahrenheit = choice.selected() == 1;
            refs_temperature_unit.fahrenheit.set(fahrenheit);
            persist_app_settings(fahrenheit, &refs_temperature_unit.status);
            let snapshot = refs_temperature_unit.last_snapshot.borrow().clone();
            update_labels(&refs_temperature_unit, &snapshot);
        });

    let refs_calibration = refs.clone();
    refs.battery_calibration_button.connect_clicked(move |_| {
        request_battery_calibration(&refs_calibration);
    });

    let refs_driver_install = refs.clone();
    refs.driver_install_button.connect_clicked(move |_| {
        request_driver_install(&refs_driver_install);
    });

    let refs_display_saver = refs.clone();
    refs.display_saver_button.connect_clicked(move |_| {
        let enabled = !refs_display_saver.display_saver_enabled.get();
        if enabled && refs_display_saver.display_original_mode.borrow().is_none() {
            match query_internal_display_mode() {
                Ok((output, current, _)) => {
                    *refs_display_saver.display_original_mode.borrow_mut() =
                        Some((output, current));
                }
                Err(error) => {
                    refs_display_saver.display_saver_state.set_text(&error);
                    return;
                }
            }
        }
        refs_display_saver.display_saver_enabled.set(enabled);
        refs_display_saver.display_last_power_state.set(None);
        refs_display_saver
            .display_saver_button
            .set_label(if enabled {
                "Выключить экономию экрана"
            } else {
                "Включить экономию экрана"
            });
        persist_display_saver_settings(&refs_display_saver);
        let power = refs_display_saver.last_snapshot.borrow().on_ac_power;
        apply_display_power_saver(&refs_display_saver, power.unwrap_or(true));
    });

    let refs_gpu_mode = refs.clone();
    refs.gpu_mode_apply.connect_clicked(move |_| {
        let mode = if refs_gpu_mode.gpu_mode_choice.selected() == 1 {
            "1"
        } else {
            "0"
        };
        run_setting(&refs_gpu_mode, &["driver", "gpu_mode", mode]);
    });

    let refs_home_scenario = refs.clone();
    refs.home_scenario_apply.connect_clicked(move |_| {
        let selected = refs_home_scenario.home_scenario_choice.selected() as usize;
        let scenario = refs_home_scenario
            .scenarios
            .borrow()
            .scenarios
            .get(selected)
            .cloned();
        if let Some(scenario) = scenario {
            apply_scenario(&refs_home_scenario, &scenario);
        } else {
            refs_home_scenario
                .status
                .set_text("Сначала создай сценарий в разделе «Режимы»");
        }
    });

    let refs_limiter = refs.clone();
    refs.limiter_button.connect_clicked(move |_| {
        let current = refs_limiter
            .last_snapshot
            .borrow()
            .battery_limiter
            .unwrap_or(false);
        run_setting(
            &refs_limiter,
            &["battery-limiter", if current { "0" } else { "1" }],
        );
    });

    type ReadFlag = fn(&Snapshot) -> Option<bool>;
    let toggles: [(&Button, &'static str, ReadFlag); 3] = [
        (&refs.lcd_overdrive_button, "lcd_override", |s| {
            s.lcd_overdrive
        }),
        (&refs.boot_sound_button, "boot_animation_sound", |s| {
            s.boot_animation_sound
        }),
        (&refs.backlight_timeout_button, "backlight_timeout", |s| {
            s.backlight_timeout
        }),
    ];
    for (button, key, read) in toggles {
        let refs_toggle = refs.clone();
        button.connect_clicked(move |_| {
            // Состояние читается в момент нажатия, а не при запуске программы.
            let current = read(&refs_toggle.last_snapshot.borrow());
            let next = if current == Some(true) { "0" } else { "1" };
            run_setting(&refs_toggle, &["driver", key, next]);
        });
    }
    let refs_usb = refs.clone();
    refs.usb_charging_button.connect_clicked(move |_| {
        let current = refs_usb
            .last_snapshot
            .borrow()
            .usb_charging_limit
            .unwrap_or(0);
        let next = match current {
            0 => 10,
            10 => 20,
            20 => 30,
            _ => 0,
        };
        run_setting(&refs_usb, &["driver", "usb_charging", &next.to_string()]);
    });

    let refs_save = refs.clone();
    refs.scenario_save_button
        .connect_clicked(move |_| save_scenario(&refs_save));
    let refs_cancel = refs.clone();
    refs.scenario_cancel_button
        .connect_clicked(move |_| cancel_scenario_edit(&refs_cancel));
    let refs_audio_open = refs.clone();
    refs.audio_open_button
        .connect_clicked(move |_| match launch_easyeffects(&[]) {
            Ok(()) => refs_audio_open.status.set_text(
                "EasyEffects запущен; после сохранения пресета перезапусти Nitro Control",
            ),
            Err(error) => refs_audio_open.status.set_text(&error),
        });
    refresh_scenario_list(refs);
}

fn request_driver_install(refs: &ViewState) {
    let snapshot = refs.last_snapshot.borrow();
    if !snapshot.driver_install_ready {
        refs.driver_state.set_text(
            snapshot
                .driver_setup_hint
                .as_deref()
                .unwrap_or("Сначала подготовь ядро и его заголовки"),
        );
        return;
    }
    drop(snapshot);

    let Some(home) = std::env::var_os("HOME").map(std::path::PathBuf::from) else {
        refs.driver_state
            .set_text("Не удалось определить домашний каталог");
        return;
    };
    let installer = home.join(".local/share/nitro-control/install-hardware-driver.sh");
    if !installer.is_file() {
        refs.driver_state
            .set_text("Переустанови Nitro Control, чтобы получить установщик драйвера");
        return;
    }
    let Some(user) = std::env::var("USER").ok().filter(|user| {
        !user.is_empty()
            && user
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte))
    }) else {
        refs.driver_state
            .set_text("Не удалось определить имя пользователя для прав на sysfs");
        return;
    };

    match Command::new("pkexec")
        .arg("/usr/bin/env")
        .arg(format!("SUDO_USER={user}"))
        .arg(&installer)
        .spawn()
    {
        Ok(_) => refs
            .driver_state
            .set_text("Ожидаю подтверждение системных прав…"),
        Err(error) => refs.driver_state.set_text(&format!(
            "Не удалось открыть запрос системных прав: {error}"
        )),
    }
}

fn apply_blue_light_filter(refs: &ViewState) {
    let level = refs.blue_light_level.selected();
    let temperature = match level {
        0 => None,
        1 => Some(5000),
        2 => Some(4300),
        3 => Some(3800),
        _ => {
            refs.blue_light_state
                .set_text("Выбери один из уровней оттенка");
            return;
        }
    };
    if temperature.is_none() {
        match refs.blue_light_controller.borrow_mut().set(None, "") {
            Ok(()) => refs
                .blue_light_state
                .set_text("Фильтр выключен · исходный оттенок восстановлен"),
            Err(error) => refs.blue_light_state.set_text(&error),
        }
        return;
    }
    let output = match query_internal_display_mode() {
        Ok((output, _, _)) => output,
        Err(error) => {
            refs.blue_light_state.set_text(&error);
            return;
        }
    };
    match refs
        .blue_light_controller
        .borrow_mut()
        .set(temperature, &output)
    {
        Ok(()) => {
            let message = temperature.map_or_else(
                || "Фильтр выключен · исходный оттенок восстановлен".to_owned(),
                |temperature| format!("wlsunset запущен для {output}: {temperature} K"),
            );
            refs.blue_light_state.set_text(&message);
        }
        Err(error) => refs.blue_light_state.set_text(&error),
    }
}

fn save_scenario(refs: &ViewState) {
    let name = refs.scenario_name.text().trim().to_owned();
    let editing_original = refs.editing_scenario.borrow().clone();
    if name.is_empty() {
        refs.status.set_text("Укажи имя сценария перед сохранением");
        return;
    }
    let Some(ac_profile) = selected_profile(refs, &refs.scenario_profile_ac) else {
        refs.status.set_text("Профили питания недоступны");
        return;
    };
    let Some(battery_profile) = selected_profile(refs, &refs.scenario_profile_battery) else {
        refs.status.set_text("Выбери профиль для работы от батареи");
        return;
    };
    let driver_available = refs.last_snapshot.borrow().driver_available;
    if driver_available
        && (!profile_available(&ac_profile, driver_available, Some(true))
            || !profile_available(&battery_profile, driver_available, Some(false)))
    {
        refs.status.set_text(
            "Linuwu-Sense не поддерживает Quiet/Performance/Turbo от батареи; выбери Эко или Сбалансированный",
        );
        return;
    }
    if !valid_fan_value(refs.scenario_fan_cpu.value() as u8)
        || !valid_fan_value(refs.scenario_fan_gpu.value() as u8)
    {
        refs.status
            .set_text("Вентиляторы в сценарии: 0 (авто) или от 20 до 100%");
        return;
    }
    let colors = std::array::from_fn(|index| color_channels(&refs.scenario_rgb_colors[index]));
    let effects = [0x02, 0x04, 0x05, 0x07, 0x09, 0x0a, 0x0b];
    let Some(rgb_effect) = effects
        .get(refs.scenario_rgb_effect.selected() as usize)
        .copied()
    else {
        refs.status.set_text("Выбран неизвестный RGB-эффект");
        return;
    };
    let mut linked_apps: Vec<String> = refs
        .scenario_apps
        .text()
        .split(',')
        .map(|app| app.trim().to_lowercase())
        .filter(|app| !app.is_empty())
        .collect();
    linked_apps.sort();
    linked_apps.dedup();
    let scenario = Scenario {
        name: name.clone(),
        linked_apps,
        audio_preset: selected_audio_preset(refs),
        ac_profile,
        battery_profile,
        cpu_fan: refs.scenario_fan_cpu.value() as u8,
        gpu_fan: refs.scenario_fan_gpu.value() as u8,
        rgb_effect,
        rgb_brightness: refs.scenario_rgb_brightness.value() as u8,
        rgb_speed: refs.scenario_rgb_speed.value() as u8,
        rgb_direction: refs.scenario_rgb_direction.selected() as u8 + 1,
        rgb_colors: colors,
    };
    let current_store = refs.scenarios.borrow().clone();
    if current_store
        .scenarios
        .iter()
        .any(|saved| saved.name == name && editing_original.as_deref() != Some(saved.name.as_str()))
    {
        refs.status.set_text("Это имя уже занято другим сценарием");
        return;
    }
    if let Some((app, owner)) = current_store.scenarios.iter().find_map(|saved| {
        if editing_original.as_deref() == Some(saved.name.as_str()) {
            return None;
        }
        scenario
            .linked_apps
            .iter()
            .find(|app| saved.linked_apps.contains(app))
            .map(|app| (app.clone(), saved.name.clone()))
    }) {
        refs.status.set_text(&format!(
            "Процесс «{app}» уже привязан к сценарию «{owner}»"
        ));
        return;
    }
    let mut updated_store = current_store;
    if let Some(original) = &editing_original {
        updated_store
            .scenarios
            .retain(|saved| saved.name != *original);
    }
    updated_store.scenarios.retain(|saved| saved.name != name);
    updated_store.scenarios.push(scenario);
    if let Err(error) = updated_store.save() {
        refs.status
            .set_text(&format!("Не удалось сохранить сценарий: {error}"));
        return;
    }
    *refs.scenarios.borrow_mut() = updated_store;
    *refs.editing_scenario.borrow_mut() = None;
    refs.scenario_save_button.set_label("Сохранить сценарий");
    refs.scenario_cancel_button.set_visible(false);
    refs.scenario_name.set_text("");
    refs.scenario_apps.set_text("");
    refs.scenario_audio_preset.set_selected(0);
    refresh_scenario_list(refs);
    refs.status.set_text(if editing_original.is_some() {
        "Сценарий изменён"
    } else {
        "Сценарий сохранён в ~/.config/nitro-control/scenarios.json"
    });
}

fn edit_scenario(refs: &ViewState, scenario: &Scenario) {
    refs.scenario_name.set_text(&scenario.name);
    refs.scenario_apps
        .set_text(&scenario.linked_apps.join(", "));
    let audio_index = refs
        .audio_preset_choices
        .iter()
        .position(|preset| preset == &scenario.audio_preset)
        .map(|index| index + 1)
        .unwrap_or(0);
    refs.scenario_audio_preset.set_selected(audio_index as u32);
    if let Some(index) = refs
        .profile_choices
        .iter()
        .position(|value| value == &scenario.ac_profile)
    {
        refs.scenario_profile_ac.set_selected(index as u32);
    }
    if let Some(index) = refs
        .profile_choices
        .iter()
        .position(|value| value == &scenario.battery_profile)
    {
        refs.scenario_profile_battery.set_selected(index as u32);
    }
    refs.scenario_fan_cpu.set_value(scenario.cpu_fan as f64);
    refs.scenario_fan_gpu.set_value(scenario.gpu_fan as f64);
    let effects = [0x02, 0x04, 0x05, 0x07, 0x09, 0x0a, 0x0b];
    if let Some(index) = effects
        .iter()
        .position(|effect| effect == &scenario.rgb_effect)
    {
        refs.scenario_rgb_effect.set_selected(index as u32);
    }
    refs.scenario_rgb_brightness
        .set_value(scenario.rgb_brightness as f64);
    refs.scenario_rgb_speed.set_value(scenario.rgb_speed as f64);
    refs.scenario_rgb_direction
        .set_selected(scenario.rgb_direction.saturating_sub(1) as u32);
    for (button, [red, green, blue]) in refs.scenario_rgb_colors.iter().zip(scenario.rgb_colors) {
        button.set_rgba(&gtk::gdk::RGBA::new(
            red as f32 / 255.0,
            green as f32 / 255.0,
            blue as f32 / 255.0,
            1.0,
        ));
    }
    *refs.editing_scenario.borrow_mut() = Some(scenario.name.clone());
    refs.scenario_save_button.set_label("Сохранить изменения");
    refs.scenario_cancel_button.set_visible(true);
    refs.status
        .set_text("Редактирование сценария · измени нужные параметры и сохрани");
}

fn cancel_scenario_edit(refs: &ViewState) {
    *refs.editing_scenario.borrow_mut() = None;
    refs.scenario_name.set_text("");
    refs.scenario_apps.set_text("");
    refs.scenario_audio_preset.set_selected(0);
    refs.scenario_save_button.set_label("Сохранить сценарий");
    refs.scenario_cancel_button.set_visible(false);
    refs.status.set_text("Редактирование отменено");
}

fn selected_profile(refs: &ViewState, selector: &DropDown) -> Option<String> {
    refs.profile_choices
        .get(selector.selected() as usize)
        .cloned()
}

fn selected_audio_preset(refs: &ViewState) -> String {
    refs.scenario_audio_preset
        .selected()
        .checked_sub(1)
        .and_then(|index| refs.audio_preset_choices.get(index as usize))
        .cloned()
        .unwrap_or_default()
}

fn easyeffects_output_dirs() -> Vec<std::path::PathBuf> {
    let mut directories = Vec::new();
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    if let Some(config_home) = std::env::var_os("XDG_CONFIG_HOME") {
        directories.push(Path::new(&config_home).join("easyeffects/output"));
    }
    if let Some(home) = &home {
        directories.extend([
            home.join(".config/easyeffects/output"),
            home.join(".var/app/com.github.wwmm.easyeffects/config/easyeffects/output"),
        ]);
    }
    if let Some(data_home) = std::env::var_os("XDG_DATA_HOME") {
        directories.push(Path::new(&data_home).join("easyeffects/output/wwmm-presets"));
    } else if let Some(home) = &home {
        directories.push(home.join(".local/share/easyeffects/output/wwmm-presets"));
    }
    directories.extend([
        Path::new("/usr/share/easyeffects/output/wwmm-presets").to_owned(),
        Path::new("/usr/local/share/easyeffects/output/wwmm-presets").to_owned(),
        Path::new("/etc/easyeffects/output").to_owned(),
    ]);
    directories.sort();
    directories.dedup();
    directories
}

fn available_easyeffects_presets() -> Vec<String> {
    create_builtin_easyeffects_presets();
    let mut presets = HashSet::new();
    for directory in easyeffects_output_dirs() {
        let Ok(entries) = fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let candidates = if path.is_dir() {
                fs::read_dir(path)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|entry| entry.path())
                    .collect::<Vec<_>>()
            } else {
                vec![path]
            };
            for candidate in candidates {
                if candidate.extension().is_some_and(|ext| ext == "json")
                    && let Some(name) = candidate.file_stem().and_then(|name| name.to_str())
                {
                    presets.insert(name.to_owned());
                }
            }
        }
    }
    let mut presets: Vec<_> = presets.into_iter().collect();
    presets.sort_by_key(|name| name.to_lowercase());
    presets
}

fn builtin_audio_preset_label(name: &str) -> Option<String> {
    let genre = match name {
        "NitroControl-Shooter-Approx" => "Shooter",
        "NitroControl-RPG-Approx" => "RPG",
        "NitroControl-Strategy-Approx" => "Strategy",
        "NitroControl-Movies-Approx" => "Movies",
        "NitroControl-Music-Approx" => "Music",
        "NitroControl-Voice-Approx" => "Voice",
        _ => return None,
    };
    Some(format!("{genre} · EQ Nitro Control (приблизительный)"))
}

fn create_builtin_easyeffects_presets() {
    if !executable_is_available("easyeffects") {
        return;
    }
    let output_directory = if let Some(config_home) = std::env::var_os("XDG_CONFIG_HOME") {
        Path::new(&config_home).join("easyeffects/output")
    } else {
        std::env::var_os("HOME")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| ".".into())
            .join(".config/easyeffects/output")
    };
    if fs::create_dir_all(&output_directory).is_err() {
        return;
    }
    const FREQUENCIES: [f64; 10] = [
        31.0, 63.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
    ];
    const PRESETS: [(&str, [f64; 10]); 6] = [
        (
            "NitroControl-Shooter-Approx",
            [0.0, -1.0, -1.0, 0.0, 0.5, 1.0, 2.0, 2.5, 1.5, 0.5],
        ),
        (
            "NitroControl-RPG-Approx",
            [0.5, 1.0, 1.5, 1.0, 0.0, 0.0, 0.5, 1.0, 1.0, 0.5],
        ),
        (
            "NitroControl-Strategy-Approx",
            [-0.5, -0.5, -0.5, 0.0, 0.5, 1.0, 1.5, 1.0, 0.5, 0.0],
        ),
        (
            "NitroControl-Movies-Approx",
            [1.5, 2.0, 1.5, 0.5, 0.0, 0.0, 0.0, 0.5, 1.0, 0.5],
        ),
        (
            "NitroControl-Music-Approx",
            [1.0, 1.0, 0.5, 0.0, -0.5, 0.0, 0.5, 1.0, 1.0, 0.5],
        ),
        (
            "NitroControl-Voice-Approx",
            [-1.0, -1.0, -0.5, 0.0, 0.5, 1.5, 2.0, 1.0, 0.0, -0.5],
        ),
    ];
    for (name, gains) in PRESETS {
        let path = output_directory.join(format!("{name}.json"));
        if path.exists() {
            continue;
        }
        let bands: serde_json::Map<String, serde_json::Value> = FREQUENCIES
            .iter()
            .zip(gains)
            .enumerate()
            .map(|(index, (frequency, gain))| {
                (
                    format!("band{index}"),
                    serde_json::json!({
                        "frequency": frequency,
                        "gain": gain,
                        "mode": "RLC (BT)",
                        "mute": false,
                        "q": 1.0,
                        "slope": "x1",
                        "solo": false,
                        "type": "Bell",
                        "width": 4.0
                    }),
                )
            })
            .collect();
        let equalizer = serde_json::json!({
            "balance": 0.0,
            "bypass": false,
            "decramp": "Off",
            "input-gain": 0.0,
            "left": bands,
            "mode": "IIR",
            "num-bands": FREQUENCIES.len(),
            "output-gain": -3.0,
            "pitch-left": 0.0,
            "pitch-right": 0.0,
            "right": bands,
            "split-channels": false
        });
        let preset = serde_json::json!({
            "output": {
                "blocklist": [],
                "equalizer#0": equalizer,
                "plugins_order": ["equalizer#0"]
            }
        });
        if let Ok(contents) = serde_json::to_vec_pretty(&preset) {
            let _ = fs::write(path, contents);
        }
    }
}

fn executable_is_available(name: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|paths| {
        std::env::split_paths(&paths).any(|directory| directory.join(name).is_file())
    })
}

fn launch_easyeffects(arguments: &[&str]) -> Result<(), String> {
    match Command::new("easyeffects").args(arguments).spawn() {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Command::new("flatpak")
            .args(["run", "com.github.wwmm.easyeffects"])
            .args(arguments)
            .spawn()
            .map(|_| ())
            .map_err(|flatpak_error| format!("EasyEffects не удалось запустить: {flatpak_error}")),
        Err(error) => Err(format!("EasyEffects не удалось запустить: {error}")),
    }
}

fn apply_audio_preset(name: &str) -> Result<(), String> {
    if !available_easyeffects_presets()
        .iter()
        .any(|preset| preset == name)
    {
        return Err(format!(
            "Пресет EasyEffects «{name}» больше не найден; обнови список, перезапустив Nitro Control"
        ));
    }
    launch_easyeffects(&["--load-preset", name])
        .map_err(|error| format!("не удалось применить звуковой профиль: {error}"))
}

fn refresh_scenario_list(refs: &ViewState) {
    let scenario_names: Vec<String> = refs
        .scenarios
        .borrow()
        .scenarios
        .iter()
        .map(|scenario| scenario.name.clone())
        .collect();
    let mut labels = scenario_names.clone();
    if labels.is_empty() {
        labels.push("Нет сохранённых сценариев".to_owned());
    }
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    let model = gtk::StringList::new(&labels);
    refs.home_scenario_choice.set_model(Some(&model));
    refs.home_scenario_choice.set_selected(0);
    refs.home_scenario_apply
        .set_sensitive(!scenario_names.is_empty());
    let mut app_labels = vec!["Не связывать".to_owned()];
    app_labels.extend(scenario_names);
    let app_labels: Vec<&str> = app_labels.iter().map(String::as_str).collect();
    let scenario_store = refs.scenarios.borrow().scenarios.clone();
    for (choice, process_name) in refs.app_link_controls.borrow().iter() {
        let model = gtk::StringList::new(&app_labels);
        choice.set_model(Some(&model));
        let linked_index = process_name.as_ref().and_then(|process_name| {
            scenario_store.iter().position(|scenario| {
                scenario
                    .linked_apps
                    .iter()
                    .any(|linked| linked == process_name)
            })
        });
        choice.set_selected(linked_index.map_or(0, |index| index as u32 + 1));
    }
    while let Some(child) = refs.scenario_list.first_child() {
        refs.scenario_list.remove(&child);
    }
    let scenarios = refs.scenarios.borrow().scenarios.clone();
    let driver_available = refs.last_snapshot.borrow().driver_available;
    if scenarios.is_empty() {
        refs.scenario_list
            .append(&muted_label("Сохранённых сценариев пока нет."));
        return;
    }
    for scenario in scenarios {
        let row = GtkBox::new(Orientation::Horizontal, 8);
        let label = Label::new(Some(&format!(
            "{} · сеть: {} · батарея: {}{}{}",
            scenario.name,
            human_profile(&scenario.ac_profile, driver_available),
            human_profile(&scenario.battery_profile, driver_available),
            if scenario.linked_apps.is_empty() {
                String::new()
            } else {
                format!(" · авто: {}", scenario.linked_apps.join(", "))
            },
            if scenario.audio_preset.is_empty() {
                String::new()
            } else {
                format!(" · звук: {}", scenario.audio_preset)
            }
        )));
        label.set_halign(Align::Start);
        label.set_hexpand(true);
        let apply = Button::with_label("Применить");
        apply.add_css_class("accent-button");
        let refs_apply = refs.clone();
        let scenario_apply = scenario.clone();
        apply.connect_clicked(move |_| apply_scenario(&refs_apply, &scenario_apply));
        let edit = Button::with_label("Изменить");
        let refs_edit = refs.clone();
        let scenario_edit = scenario.clone();
        edit.connect_clicked(move |_| edit_scenario(&refs_edit, &scenario_edit));
        let duplicate = Button::with_label("Дублировать");
        let refs_duplicate = refs.clone();
        let scenario_duplicate = scenario.clone();
        duplicate.connect_clicked(move |_| {
            let mut store = refs_duplicate.scenarios.borrow().clone();
            let base_name = format!("{} (копия)", scenario_duplicate.name);
            let mut name = base_name.clone();
            let mut suffix = 2;
            while store.scenarios.iter().any(|saved| saved.name == name) {
                name = format!("{base_name} {suffix}");
                suffix += 1;
            }
            let mut copy = scenario_duplicate.clone();
            copy.name = name;
            copy.linked_apps.clear();
            store.scenarios.push(copy);
            match store.save() {
                Ok(()) => {
                    *refs_duplicate.scenarios.borrow_mut() = store;
                    refresh_scenario_list(&refs_duplicate);
                    refs_duplicate
                        .status
                        .set_text("Сценарий скопирован; привязки приложений очищены");
                }
                Err(error) => refs_duplicate
                    .status
                    .set_text(&format!("Не удалось сохранить копию: {error}")),
            }
        });
        let remove = Button::with_label("Удалить");
        let refs_remove = refs.clone();
        let name = scenario.name.clone();
        remove.connect_clicked(move |_| {
            let mut store = refs_remove.scenarios.borrow().clone();
            store.scenarios.retain(|saved| saved.name != name);
            match store.save() {
                Ok(()) => {
                    *refs_remove.scenarios.borrow_mut() = store;
                    refresh_scenario_list(&refs_remove);
                    refs_remove.status.set_text("Сценарий удалён");
                }
                Err(error) => refs_remove
                    .status
                    .set_text(&format!("Не удалось сохранить изменения: {error}")),
            }
        });
        row.append(&label);
        row.append(&apply);
        row.append(&edit);
        row.append(&duplicate);
        row.append(&remove);
        refs.scenario_list.append(&row);
    }
}

fn favorite_app_ids_path() -> std::path::PathBuf {
    if let Some(config_home) = std::env::var_os("XDG_CONFIG_HOME") {
        return Path::new(&config_home)
            .join("nitro-control")
            .join("favorite-apps.json");
    }
    std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| ".".into())
        .join(".config/nitro-control/favorite-apps.json")
}

fn load_favorite_app_ids() -> HashSet<String> {
    fs::read(favorite_app_ids_path())
        .ok()
        .and_then(|contents| serde_json::from_slice::<Vec<String>>(&contents).ok())
        .unwrap_or_default()
        .into_iter()
        .collect()
}

fn save_favorite_app_ids(ids: &HashSet<String>) -> Result<(), String> {
    let path = favorite_app_ids_path();
    let parent = path
        .parent()
        .ok_or_else(|| "Не удалось определить каталог избранного".to_owned())?;
    fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    let mut ids: Vec<_> = ids.iter().cloned().collect();
    ids.sort();
    let contents = serde_json::to_vec_pretty(&ids).map_err(|error| error.to_string())?;
    let temporary = parent.join("favorite-apps.json.tmp");
    fs::write(&temporary, contents).map_err(|error| error.to_string())?;
    fs::rename(&temporary, path).map_err(|error| error.to_string())
}

fn toggle_favorite_app(refs: &ViewState, app_id: &str) -> Result<bool, String> {
    let mut next = refs.favorite_app_ids.borrow().clone();
    let pinned = if next.remove(app_id) {
        false
    } else {
        next.insert(app_id.to_owned());
        true
    };
    save_favorite_app_ids(&next)?;
    *refs.favorite_app_ids.borrow_mut() = next;
    refresh_home_favorites(refs);
    Ok(pinned)
}

fn refresh_home_favorites(refs: &ViewState) {
    while let Some(child) = refs.favorite_apps_view.first_child() {
        refs.favorite_apps_view.remove(&child);
    }
    let favorite_ids = refs.favorite_app_ids.borrow().clone();
    let mut apps: Vec<_> = gtk::gio::AppInfo::all()
        .into_iter()
        .filter(|app| app.should_show())
        .filter(|app| {
            app.id()
                .is_some_and(|id| favorite_ids.contains(id.as_str()))
        })
        .collect();
    apps.sort_by_key(|app| app.display_name().to_lowercase());
    if apps.is_empty() {
        refs.favorite_apps_view.insert(
            &muted_label("Закрепи приложения звёздочкой в Центре приложений."),
            -1,
        );
        return;
    }
    for app in apps {
        let row = GtkBox::new(Orientation::Horizontal, 4);
        let launch = Button::with_label(&app.display_name());
        launch.set_tooltip_text(app.description().as_deref());
        let app_launch = app.clone();
        let refs_launch = refs.clone();
        launch.connect_clicked(move |_| {
            match app_launch.launch(&[], None::<&gtk::gio::AppLaunchContext>) {
                Ok(()) => refs_launch
                    .status
                    .set_text(&format!("Запущено: {}", app_launch.display_name())),
                Err(error) => refs_launch
                    .status
                    .set_text(&format!("Не удалось запустить приложение: {error}")),
            }
        });
        let remove = Button::with_label("×");
        let app_id = app.id().map(|id| id.to_string());
        let refs_remove = refs.clone();
        remove.connect_clicked(move |_| {
            if let Some(app_id) = app_id.as_deref() {
                match toggle_favorite_app(&refs_remove, app_id) {
                    Ok(_) => refs_remove
                        .status
                        .set_text("Ярлык удалён с главного экрана"),
                    Err(error) => refs_remove
                        .status
                        .set_text(&format!("Не удалось сохранить изменения: {error}")),
                }
            }
        });
        row.append(&launch);
        row.append(&remove);
        refs.favorite_apps_view.insert(&row, -1);
    }
}

fn check_app_sync(refs: &ViewState) {
    let scenarios = refs.scenarios.borrow().scenarios.clone();
    let watched: HashSet<String> = scenarios
        .iter()
        .flat_map(|scenario| scenario.linked_apps.iter().cloned())
        .collect();
    if watched.is_empty() {
        refs.previous_linked_apps.borrow_mut().clear();
        return;
    }
    let running = running_process_names();
    let current: HashSet<String> = watched
        .into_iter()
        .filter(|name| running.contains(name))
        .collect();
    let launched: HashSet<String> = {
        let mut previous = refs.previous_linked_apps.borrow_mut();
        let launched = current.difference(&previous).cloned().collect();
        *previous = current;
        launched
    };
    let Some((scenario, app)) = scenarios.iter().find_map(|scenario| {
        scenario
            .linked_apps
            .iter()
            .find(|app| launched.contains(*app))
            .map(|app| (scenario, app))
    }) else {
        return;
    };
    refs.status.set_text(&format!(
        "Приложение {app} запущено · переключаю сценарий «{}»",
        scenario.name
    ));
    apply_scenario(refs, scenario);
}

fn running_process_names() -> HashSet<String> {
    let Ok(processes) = fs::read_dir("/proc") else {
        return HashSet::new();
    };
    let mut names = HashSet::new();
    for process in processes.flatten() {
        let pid = process.file_name();
        if !pid
            .to_string_lossy()
            .bytes()
            .all(|byte| byte.is_ascii_digit())
        {
            continue;
        }
        let directory = process.path();
        if let Ok(comm) = fs::read_to_string(directory.join("comm")) {
            let comm = comm.trim().to_lowercase();
            if !comm.is_empty() {
                names.insert(comm);
            }
        }
        if let Ok(executable) = fs::read_link(directory.join("exe"))
            && let Some(name) = executable.file_name().and_then(|name| name.to_str())
        {
            names.insert(name.to_lowercase());
        }
        if let Ok(command_line) = fs::read(directory.join("cmdline"))
            && let Some(first) = command_line.split(|byte| *byte == 0).next()
            && let Ok(first) = std::str::from_utf8(first)
            && let Some(name) = Path::new(first).file_name().and_then(|name| name.to_str())
        {
            names.insert(name.to_lowercase());
        }
    }
    names
}

fn apply_scenario(refs: &ViewState, scenario: &Scenario) {
    let refs = refs.clone();
    let scenario = scenario.clone();
    gtk::glib::spawn_future_local(async move {
        apply_scenario_steps(&refs, &scenario).await;
    });
}

async fn apply_scenario_steps(refs: &ViewState, scenario: &Scenario) {
    // Пока мы ждали пароль, пользователь мог выбрать другой сценарий.
    let replaced = || refs.active_scenario.borrow().as_deref() != Some(scenario.name.as_str());
    let snapshot = refs.last_snapshot.borrow().clone();
    *refs.active_scenario.borrow_mut() = Some(scenario.name.clone());
    if let Some(index) = refs
        .scenarios
        .borrow()
        .scenarios
        .iter()
        .position(|saved| saved.name == scenario.name)
    {
        refs.home_scenario_choice.set_selected(index as u32);
    }
    *refs.last_profile_sync.borrow_mut() = None;
    let profile = if snapshot.on_ac_power == Some(true) {
        &scenario.ac_profile
    } else if snapshot.on_ac_power == Some(false) {
        &scenario.battery_profile
    } else {
        ""
    };
    let mut unavailable = Vec::new();
    if profile.is_empty() {
        unavailable.push("источник питания пока неизвестен".to_owned());
    } else {
        let on_ac = snapshot.on_ac_power == Some(true);
        *refs.last_profile_sync.borrow_mut() = Some((on_ac, profile.to_owned()));
        if let Err(error) = try_setting_in_background(&["profile", profile]).await {
            unavailable.push(format!("режим питания: {error}"));
        }
    }
    if replaced() {
        return;
    }
    if snapshot.driver_available {
        if let Err(error) = try_setting_in_background(&[
            "fan",
            &scenario.cpu_fan.to_string(),
            &scenario.gpu_fan.to_string(),
        ])
        .await
        {
            unavailable.push(format!("вентиляторы: {error}"));
        }
    } else {
        unavailable.push("вентиляторы: требуется драйвер linuwu-sense".to_owned());
    }

    let colors = scenario.rgb_colors.map(|color| Rgb {
        red: color[0],
        green: color[1],
        blue: color[2],
    });
    let rgb_values = [
        "rgb".to_owned(),
        scenario.rgb_effect.to_string(),
        scenario.rgb_brightness.to_string(),
        scenario.rgb_speed.to_string(),
        scenario.rgb_direction.to_string(),
        color_hex(colors[0]),
        color_hex(colors[1]),
        color_hex(colors[2]),
        color_hex(colors[3]),
    ];
    let rgb_args: Vec<&str> = rgb_values.iter().map(String::as_str).collect();
    if replaced() {
        return;
    }
    if let Err(error) = try_setting_in_background(&rgb_args).await {
        unavailable.push(format!("подсветка: {error}"));
    }
    if !scenario.audio_preset.is_empty()
        && let Err(error) = apply_audio_preset(&scenario.audio_preset)
    {
        unavailable.push(format!("звук: {error}"));
    }

    refresh_snapshot(refs).await;
    if replaced() {
        return;
    }
    if unavailable.is_empty() {
        refs.status
            .set_text(&format!("Сценарий «{}» применён", scenario.name));
    } else {
        refs.status.set_text(&format!(
            "Сценарий «{}» применён частично: {}",
            scenario.name,
            unavailable.join("; ")
        ));
    }
}

fn sync_active_scenario_profile(refs: &ViewState) {
    let snapshot = refs.last_snapshot.borrow().clone();
    let Some(on_ac) = snapshot.on_ac_power else {
        return;
    };
    let Some(name) = refs.active_scenario.borrow().clone() else {
        return;
    };
    let scenario = refs
        .scenarios
        .borrow()
        .scenarios
        .iter()
        .find(|scenario| scenario.name == name)
        .cloned();
    let Some(scenario) = scenario else {
        *refs.active_scenario.borrow_mut() = None;
        *refs.last_profile_sync.borrow_mut() = None;
        return;
    };
    let profile = if on_ac {
        scenario.ac_profile
    } else {
        scenario.battery_profile
    };
    let key = (on_ac, profile.clone());
    if refs.last_profile_sync.borrow().as_ref() == Some(&key) {
        return;
    }
    *refs.last_profile_sync.borrow_mut() = Some(key);
    if snapshot.profile.as_deref() == Some(profile.as_str()) {
        return;
    }
    let refs = refs.clone();
    gtk::glib::spawn_future_local(async move {
        match try_setting_in_background(&["profile", &profile]).await {
            Ok(()) => refs.status.set_text(&format!(
                "Питание изменилось · для сценария «{}» включён профиль «{}»",
                scenario.name, profile
            )),
            Err(error) => refs.status.set_text(&format!(
                "Питание изменилось · профиль «{}» сценария «{}» не применён: {}",
                profile, scenario.name, error
            )),
        }
    });
}

fn sync_display_power_saver(refs: &ViewState, snapshot: &Snapshot) {
    let Some(on_ac) = snapshot.on_ac_power else {
        return;
    };
    if refs.display_last_power_state.get() == Some(on_ac) {
        return;
    }
    if refs.display_saver_enabled.get() {
        apply_display_power_saver(refs, on_ac);
    } else {
        refs.display_last_power_state.set(Some(on_ac));
    }
}

fn app_settings_path() -> std::path::PathBuf {
    config_dir().join("settings.json")
}

fn config_dir() -> std::path::PathBuf {
    if let Some(config_home) = std::env::var_os("XDG_CONFIG_HOME") {
        return Path::new(&config_home).join("nitro-control");
    }
    std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| ".".into())
        .join(".config/nitro-control")
}

fn display_saver_settings_path() -> std::path::PathBuf {
    config_dir().join("display-saver.json")
}

fn load_app_settings() -> AppSettings {
    fs::read(app_settings_path())
        .ok()
        .and_then(|contents| serde_json::from_slice(&contents).ok())
        .unwrap_or_default()
}

fn persist_app_settings(fahrenheit: bool, status: &Label) {
    let settings = AppSettings { fahrenheit };
    let result = (|| -> Result<(), String> {
        let directory = config_dir();
        fs::create_dir_all(directory).map_err(|error| error.to_string())?;
        let contents = serde_json::to_vec_pretty(&settings).map_err(|error| error.to_string())?;
        fs::write(app_settings_path(), contents).map_err(|error| error.to_string())
    })();
    if let Err(error) = result {
        status.set_text(&format!(
            "Единицы выбраны, но настройка не сохранена: {error}"
        ));
    }
}

fn load_display_saver_settings() -> DisplaySaverSettings {
    fs::read(display_saver_settings_path())
        .ok()
        .and_then(|contents| serde_json::from_slice(&contents).ok())
        .unwrap_or_default()
}

fn persist_display_saver_settings(refs: &ViewState) {
    let original = refs.display_original_mode.borrow().clone();
    let settings = DisplaySaverSettings {
        enabled: refs.display_saver_enabled.get(),
        output: original.as_ref().map(|(output, _)| output.clone()),
        original_mode: original.map(|(_, mode)| mode),
    };
    let result = (|| -> Result<(), String> {
        let path = display_saver_settings_path();
        let parent = path
            .parent()
            .ok_or_else(|| "Не удалось определить каталог настроек".to_owned())?;
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        let contents = serde_json::to_vec_pretty(&settings).map_err(|error| error.to_string())?;
        fs::write(path, contents).map_err(|error| error.to_string())
    })();
    if let Err(error) = result {
        refs.display_saver_state
            .set_text(&format!("Настройка действует, но не сохранена: {error}"));
    }
}

fn restore_display_mode_on_close(refs: &ViewState) {
    if !refs.display_saver_enabled.get() {
        return;
    }
    let Some((output, mode)) = refs.display_original_mode.borrow().clone() else {
        return;
    };
    let _ = Command::new("niri")
        .args(["msg", "output", &output, "mode", &mode])
        .status();
}

fn query_internal_display_mode() -> Result<(String, String, Option<String>), String> {
    let output = Command::new("niri")
        .args(["msg", "-j", "outputs"])
        .output()
        .map_err(|error| format!("Не удалось связаться с Niri: {error}"))?;
    if !output.status.success() {
        return Err("Niri не вернул список экранов".into());
    }
    let outputs: serde_json::Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("Не удалось разобрать список экранов: {error}"))?;
    let Some((name, info)) = outputs
        .as_object()
        .and_then(|outputs| outputs.iter().find(|(name, _)| name.starts_with("eDP-")))
    else {
        return Err("Встроенный экран eDP не обнаружен в Niri".into());
    };
    let modes = info
        .get("modes")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "Niri не сообщил режимы встроенного экрана".to_owned())?;
    let make_mode = |mode: &serde_json::Value| -> Option<String> {
        let width = mode.get("width")?.as_u64()?;
        let height = mode.get("height")?.as_u64()?;
        let refresh = mode.get("refresh_rate")?.as_u64()?;
        Some(format!("{width}x{height}@{:.3}", refresh as f64 / 1000.0))
    };
    let current_index = info
        .get("current_mode")
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| "Не удалось определить текущий режим встроенного экрана".to_owned())?
        as usize;
    let current_info = modes
        .get(current_index)
        .ok_or_else(|| "Текущий режим отсутствует в списке Niri".to_owned())?;
    let current = make_mode(current_info)
        .ok_or_else(|| "Не удалось разобрать текущий режим экрана".to_owned())?;
    let current_width = current_info
        .get("width")
        .and_then(serde_json::Value::as_u64);
    let current_height = current_info
        .get("height")
        .and_then(serde_json::Value::as_u64);
    let current_refresh = current_info
        .get("refresh_rate")
        .and_then(serde_json::Value::as_u64);
    let saver = modes
        .iter()
        .filter(|mode| {
            mode.get("width").and_then(serde_json::Value::as_u64) == current_width
                && mode.get("height").and_then(serde_json::Value::as_u64) == current_height
                && mode
                    .get("refresh_rate")
                    .and_then(serde_json::Value::as_u64)
                    .is_some_and(|refresh| refresh <= 60000 && Some(refresh) <= current_refresh)
        })
        .max_by_key(|mode| {
            mode.get("refresh_rate")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0)
        })
        .and_then(make_mode);
    Ok((name.clone(), current, saver))
}

fn apply_display_power_saver(refs: &ViewState, on_ac: bool) {
    refs.display_last_power_state.set(Some(on_ac));
    let Some((saved_output, original_mode)) = refs.display_original_mode.borrow().clone() else {
        refs.display_saver_state
            .set_text("Исходная частота экрана не сохранена");
        return;
    };
    let (output, current_mode, saver_mode) = match query_internal_display_mode() {
        Ok(mode) => mode,
        Err(error) => {
            refs.display_saver_state.set_text(&error);
            return;
        }
    };
    if output != saved_output {
        refs.display_saver_state
            .set_text("Встроенный экран изменился; снова выключи и включи экономию");
        return;
    }
    let target = if refs.display_saver_enabled.get() && !on_ac {
        let Some(saver_mode) = saver_mode else {
            refs.display_saver_state
                .set_text("Для текущего разрешения нет режима ниже 60 Гц");
            return;
        };
        saver_mode
    } else {
        original_mode
    };
    if current_mode == target {
        refs.display_saver_state
            .set_text(if refs.display_saver_enabled.get() {
                if on_ac {
                    "Экономия включена · от сети исходная частота экрана"
                } else {
                    "Экономия включена · экран использует пониженную частоту"
                }
            } else {
                "Экономия экрана выключена · исходная частота восстановлена"
            });
        return;
    }
    let result = Command::new("niri")
        .args(["msg", "output", &output, "mode", &target])
        .status();
    match result {
        Ok(status) if status.success() => {
            if !refs.display_saver_enabled.get() {
                *refs.display_original_mode.borrow_mut() = None;
                persist_display_saver_settings(refs);
            }
            refs.display_saver_state.set_text(if on_ac {
                "Питание от сети · исходная частота экрана восстановлена"
            } else {
                "Питание от батареи · включён режим экрана с низкой частотой"
            });
        }
        Ok(_) => refs
            .display_saver_state
            .set_text("Niri не смог изменить частоту экрана"),
        Err(error) => refs
            .display_saver_state
            .set_text(&format!("Не удалось изменить частоту экрана: {error}")),
    }
}

fn color_channels(color: &ColorButton) -> [u8; 3] {
    let rgba = color.rgba();
    [
        (rgba.red().clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba.green().clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba.blue().clamp(0.0, 1.0) * 255.0).round() as u8,
    ]
}

fn refresh_views(refs: &ViewState) {
    let snapshot = refs.last_snapshot.borrow().clone();
    update_labels(refs, &snapshot);
    add_profile_buttons(refs, &snapshot);
    refresh_scenario_list(refs);
    refresh_home_favorites(refs);
}

fn request_battery_calibration(refs: &ViewState) {
    let snapshot = refs.last_snapshot.borrow().clone();
    if snapshot.battery_calibration == Some(true) {
        run_setting(refs, &["battery-calibration", "0"]);
        return;
    }
    if snapshot.battery_calibration.is_none() {
        refs.battery_calibration_state
            .set_text("Калибровка требует Linuwu-Sense с поддержкой этой функции");
        return;
    }
    if snapshot.on_ac_power != Some(true) {
        refs.battery_calibration_state
            .set_text("Подключи адаптер питания перед калибровкой");
        return;
    }

    let dialog = gtk::MessageDialog::builder()
        .transient_for(&refs.window)
        .modal(true)
        .message_type(gtk::MessageType::Warning)
        .text("Начать калибровку батареи?")
        .secondary_text("Цикл зарядит батарею до 100%, разрядит до 0% и снова зарядит. Подключи адаптер и не отключай его до завершения. Процесс может занять много часов.")
        .buttons(gtk::ButtonsType::None)
        .build();
    dialog.add_button("Отмена", gtk::ResponseType::Cancel);
    dialog.add_button("Начать калибровку", gtk::ResponseType::Accept);
    let refs_confirm = refs.clone();
    dialog.connect_response(move |dialog, response| {
        dialog.close();
        if response == gtk::ResponseType::Accept {
            if refs_confirm.last_snapshot.borrow().on_ac_power != Some(true) {
                refs_confirm
                    .battery_calibration_state
                    .set_text("Адаптер отключён — калибровка не запущена");
                return;
            }
            run_setting(&refs_confirm, &["battery-calibration", "1"]);
        }
    });
    dialog.present();
}

fn update_labels(refs: &ViewState, snapshot: &Snapshot) {
    refs.monitor_temperature_unit
        .set_text(if refs.fahrenheit.get() {
            "Температура в графиках: °F"
        } else {
            "Температура в графиках: °C"
        });
    let gpu_mode_name = match snapshot.gpu_mode {
        Some(0) => Some("Optimus"),
        Some(1) => Some("NVIDIA GPU only"),
        Some(2) => Some("автоматический выбор прошивки"),
        _ => None,
    };
    if refs.shown_gpu_mode.replace(snapshot.gpu_mode) != snapshot.gpu_mode
        && let Some(mode @ (0 | 1)) = snapshot.gpu_mode
    {
        refs.gpu_mode_choice.set_selected(u32::from(mode));
    }
    if let Some(mode) = gpu_mode_name {
        if refs.gpu_mode_pending_reboot.get() {
            refs.gpu_mode_state
                .set_text(&format!("Записано для следующей загрузки: {mode}"));
        } else {
            refs.gpu_mode_state
                .set_text(&format!("Режим, сохранённый в прошивке: {mode}"));
        }
    } else if let Some(value) = snapshot.gpu_mode {
        refs.gpu_mode_state
            .set_text(&format!("Неизвестный режим GPU: {value}"));
    } else {
        refs.gpu_mode_state
            .set_text("GPU MUX недоступен · установи версию linuwu-sense с gpu_mode");
    }
    refs.gpu_mode_choice
        .set_sensitive(snapshot.gpu_mode.is_some());
    refs.gpu_mode_apply
        .set_sensitive(snapshot.gpu_mode.is_some());
    refs.current_profile
        .set_text(snapshot.profile.as_deref().unwrap_or("Недоступен"));
    refs.battery.set_text(
        &snapshot
            .battery_percent
            .map(|value| format!("{value}%"))
            .unwrap_or_else(|| "Недоступно".into()),
    );
    refs.battery_health.set_text(
        &snapshot
            .battery_health_percent
            .map(|health| format!("Остаточная ёмкость: около {health}% от заводской"))
            .unwrap_or_else(|| "Износ батареи: данные контроллера недоступны".into()),
    );
    refs.battery_calibration_state
        .set_text(match snapshot.battery_calibration {
            Some(true) => "Калибровка выполняется · оставь адаптер подключённым",
            Some(false) => "Калибровка не выполняется",
            None => "Калибровка доступна после установки Linuwu-Sense",
        });
    refs.battery_calibration_button
        .set_label(match snapshot.battery_calibration {
            Some(true) => "Остановить калибровку",
            Some(false) => "Начать калибровку…",
            None => "Калибровка · нужен драйвер",
        });
    refs.battery_calibration_button
        .set_sensitive(snapshot.battery_calibration.is_some());
    let battery_time = snapshot
        .battery_time_remaining_seconds
        .map(format_battery_time)
        .unwrap_or_else(|| "Недоступна".to_owned());
    refs.battery_time.set_text(&format!(
        "Оценка времени до изменения заряда: {battery_time}"
    ));
    let memory_text = snapshot
        .memory_percent
        .map(|value| format!("{value:.0}% используется"))
        .unwrap_or_else(|| "Недоступно".into());
    refs.memory.set_text(&memory_text);
    refs.checkup_memory.set_text(&memory_text);
    let storage_text = match (snapshot.root_used_percent, snapshot.root_free_bytes) {
        (Some(used), Some(free)) => format!("Занято {used}% · свободно {}", format_bytes(free)),
        _ => "Данные о свободном месте недоступны".to_owned(),
    };
    refs.checkup_storage.set_text(&storage_text);
    refs.gpu.set_text(
        snapshot
            .gpu_name
            .as_deref()
            .or(snapshot.amd_gpu_name.as_deref())
            .unwrap_or_else(|| {
                if snapshot.amd_gpu_load_percent.is_some() {
                    "Встроенная графика AMD"
                } else {
                    "Графика не обнаружена"
                }
            }),
    );
    let fahrenheit = refs.fahrenheit.get();
    let amd_gpu_temperature = temperature_for(snapshot, &["amdgpu"], fahrenheit);
    refs.gpu_temp.set_text(
        &snapshot
            .gpu_temperature
            .as_deref()
            .and_then(parse_number)
            .map(|value| format_temperature(value, fahrenheit))
            .or(amd_gpu_temperature.clone())
            .unwrap_or_else(|| "—".to_owned()),
    );
    refs.cpu_load.set_text(
        &snapshot
            .cpu_load_percent
            .map(|value| format!("{value:.0}%"))
            .unwrap_or_else(|| "—".into()),
    );
    let amd_gpu_load = snapshot
        .amd_gpu_load_percent
        .map(|value| format!("{value}%"));
    refs.gpu_load.set_text(
        snapshot
            .gpu_load
            .as_deref()
            .or(amd_gpu_load.as_deref())
            .unwrap_or("—"),
    );
    refs.cpu_load.set_tooltip_text(Some(
        &snapshot
            .cpu_clock_mhz
            .map(|value| format!("Частота: {value:.0} МГц"))
            .unwrap_or_else(|| "Частота CPU недоступна".into()),
    ));
    if snapshot.cpu_core_loads.is_empty() {
        refs.cpu_cores.set_text("Сбор данных…");
    } else {
        let rows: Vec<String> = snapshot
            .cpu_core_loads
            .iter()
            .map(|(name, load)| {
                let clock = snapshot
                    .cpu_core_clocks_mhz
                    .iter()
                    .find(|(core, _)| core == name)
                    .map(|(_, mhz)| format!(" · {:.0} МГц", mhz))
                    .unwrap_or_default();
                format!("{}: {:.0}%{clock}", name.trim_start_matches("cpu"), load)
            })
            .collect();
        let lines = rows
            .chunks(4)
            .map(|row| row.join("    "))
            .collect::<Vec<_>>()
            .join("\n");
        refs.cpu_cores.set_text(&lines);
    }
    let rate = |bytes: Option<u64>| bytes.map(format_rate).unwrap_or_else(|| "—".to_owned());
    refs.network_rates.set_text(&format!(
        "↓ {}    ↑ {}",
        rate(snapshot.network_rx_bytes_per_second),
        rate(snapshot.network_tx_bytes_per_second)
    ));
    refs.gpu_stats.set_text(&format!(
        "Загрузка: {}    Память: {}    Мощность: {}    Частота: {}",
        snapshot.gpu_load.as_deref().unwrap_or("—"),
        snapshot.gpu_memory.as_deref().unwrap_or("—"),
        snapshot.gpu_power.as_deref().unwrap_or("—"),
        snapshot.gpu_clock_mhz.as_deref().unwrap_or("—")
    ));
    refs.amd_gpu_stats.set_text(&format!(
        "Загрузка: {}    VRAM: {} / {}    Мощность: {}    Частота: {}    Температура: {}",
        snapshot
            .amd_gpu_load_percent
            .map(|value| format!("{value}%"))
            .unwrap_or_else(|| "—".to_owned()),
        snapshot
            .amd_gpu_memory_used_bytes
            .map(format_bytes)
            .unwrap_or_else(|| "—".to_owned()),
        snapshot
            .amd_gpu_memory_total_bytes
            .map(format_bytes)
            .unwrap_or_else(|| "—".to_owned()),
        snapshot
            .amd_gpu_power_watts
            .map(|value| format!("{value:.1} Вт"))
            .unwrap_or_else(|| "—".to_owned()),
        snapshot
            .amd_gpu_clock_mhz
            .map(|value| format!("{value:.0} МГц"))
            .unwrap_or_else(|| "—".to_owned()),
        temperature_for(snapshot, &["amdgpu"], fahrenheit).unwrap_or_else(|| "—".to_owned()),
    ));
    refs.cpu_temp.set_text(
        &temperature_for(snapshot, &["k10temp", "coretemp"], fahrenheit)
            .unwrap_or_else(|| "—".into()),
    );
    refs.nvme_temp
        .set_text(&temperature_for(snapshot, &["nvme"], fahrenheit).unwrap_or_else(|| "—".into()));
    let status = match (snapshot.battery_status.as_deref(), snapshot.on_ac_power) {
        (Some("Charging"), _) => "Заряжается".to_owned(),
        (Some("Discharging"), _) => "Работает от аккумулятора".to_owned(),
        (Some("Full"), Some(true)) => "Полностью заряжен · от сети".to_owned(),
        (Some(other), _) => other.to_owned(),
        (_, Some(true)) => "От сети".to_owned(),
        (_, Some(false)) => "От аккумулятора".to_owned(),
        _ => "Источник питания неизвестен".to_owned(),
    };
    let battery_tooltip = if snapshot.battery_time_remaining_seconds.is_some() {
        format!("{status} · осталось примерно {battery_time}")
    } else {
        status
    };
    refs.battery.set_tooltip_text(Some(&battery_tooltip));

    if let Some((cpu, gpu)) = snapshot.cpu_fan.zip(snapshot.gpu_fan) {
        let fan_text = format!("CPU: {cpu}% · GPU: {gpu}%");
        refs.fan_state.set_text(&fan_text);
        refs.home_fan_state.set_text(&fan_text);
        if refs.shown_fans.replace(Some((cpu, gpu))) != Some((cpu, gpu)) {
            refs.fan_cpu.set_value(cpu as f64);
            refs.fan_gpu.set_value(gpu as f64);
        }
    } else {
        refs.shown_fans.set(None);
        refs.fan_state
            .set_text("Параметры вентиляторов недоступны — работает режим Auto");
        refs.home_fan_state
            .set_text("Команда недоступна · управление оставлено прошивке");
    }
    let rpm_text = if snapshot.fan_speeds.is_empty() {
        "RPM: датчики hwmon не обнаружены".to_owned()
    } else {
        snapshot
            .fan_speeds
            .iter()
            .map(|fan| format!("{} {}: {} RPM", fan.device, fan.sensor, fan.rpm))
            .collect::<Vec<_>>()
            .join(" · ")
    };
    refs.fan_rpm_state.set_text(&rpm_text);
    refs.home_fan_rpm_state.set_text(&rpm_text);
    let driver_changed = refs.shown_driver.replace(Some(snapshot.driver_available))
        != Some(snapshot.driver_available);
    if snapshot.driver_available {
        refs.driver_state.set_text("linuwu-sense обнаружен");
        refs.driver_install_button
            .set_label("Linuwu-Sense установлен");
        refs.driver_install_button.set_sensitive(false);
        if driver_changed {
            refs.status.set_text("Системные функции доступны");
        }
    } else {
        refs.driver_state.set_text(
            snapshot
                .driver_setup_hint
                .as_deref()
                .unwrap_or("Драйвер управления не загружен"),
        );
        refs.driver_install_button
            .set_label(if snapshot.driver_install_ready {
                "Установить Linuwu-Sense…"
            } else {
                "Установка пока недоступна"
            });
        refs.driver_install_button
            .set_sensitive(snapshot.driver_install_ready);
        if driver_changed {
            refs.status
                .set_text("Мониторинг работает · аппаратный драйвер не найден");
        }
    }
    refs.limiter_button
        .set_label(if snapshot.battery_limiter == Some(true) {
            "Отключить лимит заряда"
        } else {
            "Включить лимит заряда 80%"
        });
    refs.lcd_overdrive_button
        .set_label(match snapshot.lcd_overdrive {
            Some(true) => "Отключить LCD Overdrive",
            Some(false) => "Включить LCD Overdrive",
            None => "LCD Overdrive · драйвер недоступен",
        });
    refs.boot_sound_button
        .set_label(match snapshot.boot_animation_sound {
            Some(true) => "Отключить звук/анимацию загрузки",
            Some(false) => "Включить звук/анимацию загрузки",
            None => "Эффект загрузки · драйвер недоступен",
        });
    refs.backlight_timeout_button
        .set_label(match snapshot.backlight_timeout {
            Some(true) => "Отключить таймер подсветки",
            Some(false) => "Включить таймер подсветки",
            None => "Таймер подсветки · драйвер недоступен",
        });
    let usb_label = match snapshot.usb_charging_limit {
        Some(0) => "USB Charging · выключено".to_owned(),
        Some(value) => format!("USB Charging · до {value}% заряда"),
        None => "USB Charging · драйвер недоступен".to_owned(),
    };
    refs.usb_charging_button.set_label(&usb_label);
    for (button, available) in [
        (&refs.limiter_button, snapshot.battery_limiter.is_some()),
        (&refs.lcd_overdrive_button, snapshot.lcd_overdrive.is_some()),
        (
            &refs.boot_sound_button,
            snapshot.boot_animation_sound.is_some(),
        ),
        (
            &refs.backlight_timeout_button,
            snapshot.backlight_timeout.is_some(),
        ),
        (
            &refs.usb_charging_button,
            snapshot.usb_charging_limit.is_some(),
        ),
    ] {
        button.set_sensitive(available);
    }

    while let Some(child) = refs.temperatures.first_child() {
        refs.temperatures.remove(&child);
    }
    for temp in &snapshot.temperatures {
        refs.temperatures.append(&temperature_row(temp, fahrenheit));
    }
    if snapshot.temperatures.is_empty() {
        refs.temperatures
            .append(&muted_label("Датчики температуры не найдены."));
    }
    add_profile_buttons(refs, snapshot);
}

/// Добавляет одну точку в графики. Вызывается только по таймеру.
fn record_history(refs: &ViewState, snapshot: &Snapshot) {
    let amd_gpu_load = snapshot
        .amd_gpu_load_percent
        .map(|value| format!("{value}%"));
    {
        let mut history = refs.history.borrow_mut();
        append_history(
            &mut history.cpu_temperature,
            temp_value(snapshot, &["k10temp", "coretemp"]),
        );
        append_history(
            &mut history.gpu_temperature,
            snapshot
                .gpu_temperature
                .as_deref()
                .and_then(parse_number)
                .or_else(|| temp_value(snapshot, &["amdgpu"])),
        );
        append_history(&mut history.cpu_load, snapshot.cpu_load_percent);
        append_history(
            &mut history.gpu_load,
            snapshot
                .gpu_load
                .as_deref()
                .or(amd_gpu_load.as_deref())
                .and_then(parse_number),
        );
    }
}

fn add_profile_buttons(refs: &ViewState, snapshot: &Snapshot) {
    let state = (
        snapshot.profiles.clone(),
        snapshot.profile.clone(),
        snapshot.driver_available,
        snapshot.on_ac_power,
    );
    if refs.shown_profiles.borrow().as_ref() == Some(&state) {
        return;
    }
    *refs.shown_profiles.borrow_mut() = Some(state);
    while let Some(child) = refs.profile_buttons.first_child() {
        refs.profile_buttons.remove(&child);
    }
    for profile in &snapshot.profiles {
        let button = Button::with_label(&human_profile(profile, snapshot.driver_available));
        let available = profile_available(profile, snapshot.driver_available, snapshot.on_ac_power);
        button.set_sensitive(available);
        if !available {
            button.set_tooltip_text(Some("Подключи адаптер питания для этого режима"));
        }
        if snapshot.profile.as_deref() == Some(profile.as_str()) {
            button.add_css_class("selected-profile");
        }
        let refs_click = refs.clone();
        let profile = profile.clone();
        button.connect_clicked(move |_| run_setting(&refs_click, &["profile", profile.as_str()]));
        refs.profile_buttons.append(&button);
    }
}

fn run_setting(refs: &ViewState, operation: &[&str]) {
    if let ["profile", requested] = operation {
        let snapshot = refs.last_snapshot.borrow();
        if !profile_available(requested, snapshot.driver_available, snapshot.on_ac_power) {
            refs.status
                .set_text("Этот режим доступен только при подключённом адаптере питания");
            return;
        }
    }
    let refs = refs.clone();
    let operation: Vec<String> = operation.iter().map(|part| (*part).to_owned()).collect();
    gtk::glib::spawn_future_local(async move {
        let operation: Vec<&str> = operation.iter().map(String::as_str).collect();
        if let Err(error) = try_setting_in_background(&operation).await {
            refs.status.set_text(&error);
            return;
        }
        let gpu_mode_requested = match operation.as_slice() {
            ["driver", "gpu_mode", value] => value.parse::<u8>().ok(),
            _ => None,
        };
        if let Some(requested) = gpu_mode_requested {
            refs.gpu_mode_pending_reboot
                .set(refs.gpu_mode_initial != Some(requested));
        }
        refresh_snapshot(&refs).await;
        refs.status.set_text(
            if gpu_mode_requested.is_some() && refs.gpu_mode_pending_reboot.get() {
                "Режим GPU записан · перезагрузи ноутбук для применения"
            } else {
                "Настройка применена"
            },
        );
    });
}

fn profile_available(profile: &str, driver_available: bool, on_ac_power: Option<bool>) -> bool {
    if !driver_available || on_ac_power != Some(false) {
        return true;
    }
    !matches!(profile, "quiet" | "balanced-performance" | "performance")
}

fn try_setting(operation: &[&str]) -> Result<(), String> {
    if operation.first().copied() == Some("rgb") {
        return match apply_rgb_arguments(operation) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                request_admin(operation)
            }
            Err(error) => Err(format!("Не удалось применить подсветку: {error}")),
        };
    }
    let path = match operation.first().copied() {
        Some("profile") => Path::new(PROFILE_FILE).to_path_buf(),
        Some("fan") => available_driver_file("fan_speed")
            .ok_or_else(|| "Управление вентиляторами требует драйвер linuwu-sense".to_owned())?,
        Some("battery-limiter") => available_driver_file("battery_limiter")
            .ok_or_else(|| "Ограничитель заряда требует драйвер linuwu-sense".to_owned())?,
        Some("battery-calibration") => available_driver_file("battery_calibration")
            .ok_or_else(|| "Калибровка батареи требует драйвер linuwu-sense".to_owned())?,
        Some("driver") if operation.len() == 3 => available_driver_file(operation[1])
            .ok_or_else(|| "Драйвер не предоставляет эту настройку".to_owned())?,
        _ => return Err("Неизвестная настройка".into()),
    };
    let content = match operation {
        ["profile", value] => value.to_string(),
        ["fan", cpu, gpu] if valid_fan_text(cpu) && valid_fan_text(gpu) => format!("{cpu},{gpu}"),
        ["fan", ..] => return Err("Вентиляторы: 0 (авто) или от 20 до 100%".into()),
        ["battery-limiter", value] => value.to_string(),
        ["battery-calibration", value] if ["0", "1"].contains(value) => value.to_string(),
        ["driver", name, value] => {
            validate_driver_setting(name, value)?;
            value.to_string()
        }
        _ => return Err("Некорректные параметры настройки".into()),
    };
    match write_value(&path, &content) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            request_admin(operation)
        }
        Err(error) => Err(format!("Ошибка доступа к системному интерфейсу: {error}")),
    }
}

fn validate_driver_setting(name: &str, value: &str) -> Result<(), String> {
    let valid = match name {
        "usb_charging" => ["0", "10", "20", "30"].contains(&value),
        "gpu_mode" => ["0", "1"].contains(&value),
        "lcd_override" | "boot_animation_sound" | "backlight_timeout" => {
            ["0", "1"].contains(&value)
        }
        _ => false,
    };
    if valid {
        Ok(())
    } else {
        Err("Недопустимое значение системной настройки".into())
    }
}

fn request_admin(operation: &[&str]) -> Result<(), String> {
    let executable = std::env::current_exe().map_err(|err| err.to_string())?;
    let result = Command::new("pkexec")
        .arg(executable)
        .arg("--admin")
        .args(operation)
        .status()
        .map_err(|err| format!("Не удалось запустить запрос прав: {err}"))?;
    if result.success() {
        Ok(())
    } else {
        Err("Изменение не выполнено: нужны права или настройка недоступна".into())
    }
}

async fn check_smart_health(refs: &ViewState) {
    let Ok(block_devices) = fs::read_dir("/sys/block") else {
        refs.checkup_smart
            .set_text("Не удалось найти накопители через sysfs");
        return;
    };
    let names: Vec<String> = block_devices
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let physical_device = entry.path().join("device").exists();
            physical_device.then_some(name)
        })
        .collect();
    if names.is_empty() {
        refs.checkup_smart
            .set_text("Физические накопители не обнаружены");
        return;
    }
    refs.checkup_smart
        .set_text("Проверяю SMART; может появиться запрос системных прав…");
    let Ok(executable) = std::env::current_exe() else {
        refs.checkup_smart
            .set_text("Не удалось определить файл Nitro Control");
        return;
    };
    let output = gtk::gio::spawn_blocking(move || {
        Command::new("pkexec")
            .arg(executable)
            .args(["--admin", "smart-health"])
            .args(&names)
            .output()
    })
    .await;
    let Ok(Ok(output)) = output else {
        refs.checkup_smart
            .set_text("Не удалось запустить запрос системных прав (pkexec)");
        return;
    };
    if !output.status.success() {
        let reason = String::from_utf8_lossy(&output.stderr);
        let reason = reason.trim();
        refs.checkup_smart.set_text(if reason.is_empty() {
            "SMART-проверка отменена или завершилась ошибкой"
        } else {
            reason
        });
        return;
    }
    let rows = String::from_utf8_lossy(&output.stdout);
    let summaries: Vec<String> = rows
        .lines()
        .filter_map(|line| {
            let (name, result) = line.split_once('|')?;
            let result = match result {
                "PASSED" => "исправен",
                "FAILED" => "сообщает об ошибке",
                _ => "результат не поддерживается",
            };
            Some(format!("{name}: {result}"))
        })
        .collect();
    if summaries.is_empty() {
        refs.checkup_smart
            .set_text("smartctl не вернул результат проверки");
    } else {
        refs.checkup_smart.set_text(&summaries.join(" · "));
    }
}

fn apply_lighting(refs: &ViewState) {
    let effects = [0x02, 0x04, 0x05, 0x07, 0x09, 0x0a, 0x0b];
    let effect_index = refs.rgb_effect.selected() as usize;
    let Some(effect) = effects.get(effect_index).copied() else {
        refs.status.set_text("Неизвестный эффект подсветки");
        return;
    };
    let direction = refs.rgb_direction.selected() as u8 + 1;
    let colors: [Rgb; 4] = std::array::from_fn(|index| {
        let color = refs.rgb_colors[index].rgba();
        Rgb {
            red: (color.red().clamp(0.0, 1.0) * 255.0).round() as u8,
            green: (color.green().clamp(0.0, 1.0) * 255.0).round() as u8,
            blue: (color.blue().clamp(0.0, 1.0) * 255.0).round() as u8,
        }
    });
    let values = [
        "rgb".to_owned(),
        effect.to_string(),
        (refs.rgb_brightness.value() as u8).to_string(),
        (refs.rgb_speed.value() as u8).to_string(),
        direction.to_string(),
        color_hex(colors[0]),
        color_hex(colors[1]),
        color_hex(colors[2]),
        color_hex(colors[3]),
    ];
    let arguments: Vec<&str> = values.iter().map(String::as_str).collect();
    run_setting(refs, &arguments);
}

fn apply_rgb_arguments(arguments: &[&str]) -> Result<(), std::io::Error> {
    let [
        "rgb",
        effect,
        brightness,
        speed,
        direction,
        red1,
        red2,
        red3,
        red4,
    ] = arguments
    else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "некорректные параметры подсветки",
        ));
    };
    let invalid = || {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "некорректное значение подсветки",
        )
    };
    let effect = effect.parse::<u8>().map_err(|_| invalid())?;
    let brightness = brightness.parse::<u8>().map_err(|_| invalid())?;
    let speed = speed.parse::<u8>().map_err(|_| invalid())?;
    let direction = direction.parse::<u8>().map_err(|_| invalid())?;
    let parse = |hex: &str| parse_color(hex).map_err(|_| invalid());
    let colors = [parse(red1)?, parse(red2)?, parse(red3)?, parse(red4)?];
    lighting::apply(effect, brightness, speed, direction, colors)
}

fn parse_color(hex: &str) -> Result<Rgb, String> {
    if hex.len() != 6 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("цвет должен быть задан шестью hex-цифрами".into());
    }
    let channel =
        |start| u8::from_str_radix(&hex[start..start + 2], 16).map_err(|error| error.to_string());
    Ok(Rgb {
        red: channel(0)?,
        green: channel(2)?,
        blue: channel(4)?,
    })
}

fn color_hex(color: Rgb) -> String {
    format!("{:02X}{:02X}{:02X}", color.red, color.green, color.blue)
}

/// 0 означает автоматический режим, вручную разрешено 20–100%.
fn valid_fan_value(value: u8) -> bool {
    value == 0 || (20..=100).contains(&value)
}

fn valid_fan_text(text: &str) -> bool {
    text.parse::<u8>().is_ok_and(valid_fan_value)
}

fn apply_fans(refs: &ViewState, cpu: u8, gpu: u8) {
    if !valid_fan_value(cpu) || !valid_fan_value(gpu) {
        refs.status
            .set_text("Выбери авто или значение от 20 до 100%");
        return;
    }
    run_setting(refs, &["fan", &cpu.to_string(), &gpu.to_string()]);
}

fn temperature_for(
    snapshot: &Snapshot,
    preferred_devices: &[&str],
    fahrenheit: bool,
) -> Option<String> {
    snapshot
        .temperatures
        .iter()
        .find(|item| preferred_devices.iter().any(|name| item.device == *name))
        .map(|item| format_temperature(item.celsius, fahrenheit))
}

fn format_temperature(celsius: f64, fahrenheit: bool) -> String {
    if fahrenheit {
        format!("{:.1} °F", celsius * 9.0 / 5.0 + 32.0)
    } else {
        format!("{celsius:.1} °C")
    }
}

fn format_rate(bytes_per_second: u64) -> String {
    const KIB: f64 = 1024.0;
    let rate = bytes_per_second as f64;
    if rate >= KIB * KIB {
        format!("{:.1} MiB/s", rate / (KIB * KIB))
    } else if rate >= KIB {
        format!("{:.0} KiB/s", rate / KIB)
    } else {
        format!("{bytes_per_second} B/s")
    }
}

fn format_battery_time(seconds: u64) -> String {
    let minutes = seconds.div_ceil(60);
    let hours = minutes / 60;
    let minutes = minutes % 60;
    if hours == 0 {
        format!("{minutes} мин")
    } else {
        format!("{hours} ч {minutes} мин")
    }
}

fn format_bytes(bytes: u64) -> String {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    if bytes as f64 >= GIB {
        format!("{:.1} GiB", bytes as f64 / GIB)
    } else {
        format!("{:.0} MiB", bytes as f64 / MIB)
    }
}

fn human_profile(profile: &str, driver_available: bool) -> String {
    match profile {
        "low-power" if driver_available => "Эко".into(),
        "low-power" => "Энергосбережение".into(),
        "balanced" => "Сбалансированный".into(),
        "balanced-performance" => "Производительность".into(),
        "performance" if driver_available => "Турбо".into(),
        "performance" => "Производительность".into(),
        "quiet" => "Тихий".into(),
        "turbo" => "Турбо".into(),
        "eco" => "Эко".into(),
        other => other.replace('-', " "),
    }
}

fn install_theme() {
    let provider = CssProvider::new();
    provider.load_from_data("\
        window { background: #111315; color: #eceff1; }\
        .app-root { background: #111315; }\
        .sidebar { background: #191c1f; border-right: 1px solid #292d31; }\
        .nav-button { background: transparent; color: #aeb4bb; border-radius: 10px; padding: 12px; }\
        .nav-button:hover { background: #282c30; color: #ffffff; }\
        .card { background: #1b1f22; border: 1px solid #2b3035; border-radius: 14px; padding: 18px; }\
        .metric-title { color: #aeb4bb; font-size: 12px; }\
        .big-value { font-size: 24px; font-weight: 700; color: #f5f6f7; }\
        .page-title { font-size: 28px; font-weight: 700; }\
        .section-title { font-size: 16px; font-weight: 700; }\
        .muted { color: #8d969e; }\
        .selected-profile { background: #ff6b2c; color: #17191b; font-weight: 700; }\
        .accent-button { background: #ff6b2c; color: #17191b; font-weight: 700; }\
        button { border-radius: 9px; padding: 9px 14px; }\
    ");
    if let Some(display) = gtk::gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}

fn page_column(title: &str, subtitle: &str) -> GtkBox {
    let page = GtkBox::new(Orientation::Vertical, 14);
    page.set_margin_top(8);
    page.set_margin_bottom(8);
    let heading = Label::new(Some(title));
    heading.set_halign(Align::Start);
    heading.add_css_class("page-title");
    page.append(&heading);
    let subheading = muted_label(subtitle);
    subheading.set_halign(Align::Start);
    page.append(&subheading);
    page
}

fn metric_card(title: &str, value: &Label, detail: &str) -> GtkBox {
    let card = card();
    card.set_size_request(180, 115);
    let heading = Label::new(Some(title));
    heading.set_halign(Align::Start);
    heading.add_css_class("metric-title");
    value.set_halign(Align::Start);
    card.append(&heading);
    card.append(value);
    let detail = muted_label(detail);
    detail.set_halign(Align::Start);
    card.append(&detail);
    card
}

fn card() -> GtkBox {
    let value = GtkBox::new(Orientation::Vertical, 10);
    value.add_css_class("card");
    value
}

fn section_title(text: &str) -> Label {
    let label = Label::new(Some(text));
    label.set_halign(Align::Start);
    label.add_css_class("section-title");
    label
}

fn muted_label(text: &str) -> Label {
    let label = Label::new(Some(text));
    label.set_wrap(true);
    label.add_css_class("muted");
    label
}

fn temperature_row(temp: &Temperature, fahrenheit: bool) -> GtkBox {
    let row = GtkBox::new(Orientation::Horizontal, 10);
    let name = Label::new(Some(&format!("{} · {}", temp.device, temp.sensor)));
    name.set_halign(Align::Start);
    name.set_hexpand(true);
    let value = Label::new(Some(&format_temperature(temp.celsius, fahrenheit)));
    value.set_halign(Align::End);
    row.append(&name);
    row.append(&value);
    row
}

fn chart_card(title: &str, chart: &DrawingArea) -> GtkBox {
    let container = card();
    container.append(&section_title(title));
    container.append(chart);
    container
}

fn chart_widget(
    history: Rc<RefCell<ChartHistory>>,
    kind: ChartKind,
    fahrenheit: Rc<Cell<bool>>,
) -> DrawingArea {
    let area = DrawingArea::new();
    area.set_content_height(150);
    area.set_content_width(300);
    area.set_hexpand(true);
    area.set_draw_func(move |_, context, width, height| {
        let width = f64::from(width);
        let height = f64::from(height);
        context.set_source_rgb(0.105, 0.12, 0.13);
        let _ = context.paint();
        let left = 30.0;
        let right = width - 8.0;
        let top = 8.0;
        let bottom = height - 22.0;
        context.set_line_width(1.0);
        context.set_source_rgb(0.22, 0.25, 0.27);
        for step in 0..=4 {
            let y = top + (bottom - top) * f64::from(step) / 4.0;
            context.move_to(left, y);
            context.line_to(right, y);
        }
        let _ = context.stroke();

        let data = {
            let history = history.borrow();
            match kind {
                ChartKind::CpuTemp => history.cpu_temperature.clone(),
                ChartKind::GpuTemp => history.gpu_temperature.clone(),
                ChartKind::CpuLoad => history.cpu_load.clone(),
                ChartKind::GpuLoad => history.gpu_load.clone(),
            }
        };
        if data.len() < 2 {
            return;
        }
        let (minimum, maximum) = match kind {
            ChartKind::CpuTemp | ChartKind::GpuTemp if fahrenheit.get() => (68.0, 212.0),
            ChartKind::CpuTemp | ChartKind::GpuTemp => (20.0, 100.0),
            ChartKind::CpuLoad | ChartKind::GpuLoad => (0.0, 100.0),
        };
        let (red, green, blue) = match kind {
            ChartKind::CpuTemp => (1.0, 0.42, 0.17),
            ChartKind::GpuTemp => (0.38, 0.68, 1.0),
            ChartKind::CpuLoad => (1.0, 0.63, 0.2),
            ChartKind::GpuLoad => (0.48, 0.81, 0.53),
        };
        context.set_source_rgb(red, green, blue);
        context.set_line_width(2.5);
        let count = data.len();
        for (index, value) in data.iter().enumerate() {
            let x = left + (right - left) * index as f64 / (count - 1) as f64;
            let display_value =
                if fahrenheit.get() && matches!(kind, ChartKind::CpuTemp | ChartKind::GpuTemp) {
                    value * 9.0 / 5.0 + 32.0
                } else {
                    *value
                };
            let normalized = ((display_value - minimum) / (maximum - minimum)).clamp(0.0, 1.0);
            let y = bottom - normalized * (bottom - top);
            if index == 0 {
                context.move_to(x, y);
            } else {
                context.line_to(x, y);
            }
        }
        let _ = context.stroke();
    });
    area
}

fn append_history(history: &mut Vec<f64>, value: Option<f64>) {
    if let Some(value) = value {
        history.push(value);
        if history.len() > 1800 {
            history.remove(0);
        }
    }
}

fn temp_value(snapshot: &Snapshot, preferred_devices: &[&str]) -> Option<f64> {
    snapshot
        .temperatures
        .iter()
        .find(|item| preferred_devices.iter().any(|name| item.device == *name))
        .map(|item| item.celsius)
}

fn parse_number(text: &str) -> Option<f64> {
    text.split_whitespace().next()?.parse().ok()
}

fn fan_scale() -> Scale {
    let scale = Scale::with_range(Orientation::Horizontal, 0.0, 100.0, 1.0);
    scale.set_draw_value(true);
    scale.set_value(50.0);
    scale.set_hexpand(true);
    scale
}

fn labeled_scale(name: &str, scale: &Scale) -> GtkBox {
    let row = GtkBox::new(Orientation::Vertical, 3);
    let label = Label::new(Some(name));
    label.set_halign(Align::Start);
    row.append(&label);
    row.append(scale);
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fan_values_allow_auto_or_safe_range() {
        for good in ["0", "20", "55", "100"] {
            assert!(valid_fan_text(good), "{good}");
        }
        for bad in ["1", "19", "101", "-1", "", "abc"] {
            assert!(!valid_fan_text(bad), "{bad}");
        }
    }

    #[test]
    fn loud_profiles_need_ac_power_with_driver() {
        assert!(!profile_available("performance", true, Some(false)));
        assert!(profile_available("balanced", true, Some(false)));
        assert!(profile_available("performance", true, Some(true)));
        assert!(profile_available("performance", false, Some(false)));
    }

    #[test]
    fn colors_round_trip_through_hex() {
        let color = parse_color("FF6B2C").unwrap();
        assert_eq!(color_hex(color), "FF6B2C");
        assert!(parse_color("FF6B2").is_err());
        assert!(parse_color("GGGGGG").is_err());
    }

    #[test]
    fn battery_time_is_rounded_up_to_minutes() {
        assert_eq!(format_battery_time(61), "2 мин");
        assert_eq!(format_battery_time(3600), "1 ч 0 мин");
    }
}
