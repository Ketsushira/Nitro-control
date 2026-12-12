use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

#[derive(Clone, Debug)]
pub struct Temperature {
    pub device: String,
    pub sensor: String,
    pub celsius: f64,
}

#[derive(Clone, Debug)]
pub struct FanSpeed {
    pub device: String,
    pub sensor: String,
    pub rpm: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub profile: Option<String>,
    pub profiles: Vec<String>,
    pub temperatures: Vec<Temperature>,
    pub fan_speeds: Vec<FanSpeed>,
    pub battery_percent: Option<u8>,
    pub battery_health_percent: Option<u8>,
    pub battery_time_remaining_seconds: Option<u64>,
    pub battery_status: Option<String>,
    pub on_ac_power: Option<bool>,
    pub memory_percent: Option<f64>,
    pub root_used_percent: Option<u8>,
    pub root_free_bytes: Option<u64>,
    pub cpu_load_percent: Option<f64>,
    pub cpu_clock_mhz: Option<f64>,
    pub cpu_core_loads: Vec<(String, f64)>,
    pub cpu_core_clocks_mhz: Vec<(String, f64)>,
    pub network_rx_bytes_per_second: Option<u64>,
    pub network_tx_bytes_per_second: Option<u64>,
    pub gpu_name: Option<String>,
    pub gpu_temperature: Option<String>,
    pub gpu_load: Option<String>,
    pub gpu_memory: Option<String>,
    pub gpu_power: Option<String>,
    pub gpu_clock_mhz: Option<String>,
    pub amd_gpu_name: Option<String>,
    pub amd_gpu_load_percent: Option<u8>,
    pub amd_gpu_memory_used_bytes: Option<u64>,
    pub amd_gpu_memory_total_bytes: Option<u64>,
    pub amd_gpu_power_watts: Option<f64>,
    pub amd_gpu_clock_mhz: Option<f64>,
    pub gpu_mode: Option<u8>,
    pub cpu_fan: Option<u8>,
    pub gpu_fan: Option<u8>,
    pub battery_limiter: Option<bool>,
    pub battery_calibration: Option<bool>,
    pub usb_charging_limit: Option<u8>,
    pub lcd_overdrive: Option<bool>,
    pub boot_animation_sound: Option<bool>,
    pub backlight_timeout: Option<bool>,
    pub driver_available: bool,
    pub driver_install_ready: bool,
    pub driver_setup_hint: Option<String>,
}

fn read_text(path: &Path) -> Option<String> {
    fs::read_to_string(path)
        .ok()
        .map(|text| text.trim().to_owned())
}

fn driver_file(name: &str) -> Option<PathBuf> {
    let roots = [
        "/sys/module/linuwu_sense/drivers/platform:acer-wmi/acer-wmi/nitro_sense",
        "/sys/module/linuwu_sense/drivers/platform:acer-wmi/acer-wmi/predator_sense",
    ];
    roots
        .iter()
        .map(|root| Path::new(root).join(name))
        .find(|path| path.exists())
}

pub fn collect_snapshot() -> Snapshot {
    let profile = read_text(Path::new("/sys/firmware/acpi/platform_profile"));
    let profiles = read_text(Path::new("/sys/firmware/acpi/platform_profile_choices"))
        .unwrap_or_default()
        .split_whitespace()
        .map(str::to_owned)
        .collect();

    let mut snapshot = Snapshot {
        profile,
        profiles,
        ..Snapshot::default()
    };

    collect_temperatures(&mut snapshot);
    collect_battery(&mut snapshot);
    collect_memory(&mut snapshot);
    collect_root_storage(&mut snapshot);
    collect_cpu(&mut snapshot);
    collect_network(&mut snapshot);
    collect_nvidia(&mut snapshot);
    collect_amdgpu(&mut snapshot);
    collect_driver_state(&mut snapshot);
    if !snapshot.driver_available {
        let (ready, hint) = driver_setup_status();
        snapshot.driver_install_ready = ready;
        snapshot.driver_setup_hint = Some(hint);
    }
    snapshot
}

fn driver_setup_status() -> (bool, String) {
    let running = Command::new("uname")
        .arg("-r")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|version| version.trim().to_owned());

    let mut kernels = fs::read_dir("/usr/lib/modules")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let version = entry.file_name().into_string().ok()?;
            entry
                .path()
                .join("build/Makefile")
                .is_file()
                .then_some(version)
        })
        .collect::<Vec<_>>();
    kernels.sort();

    match (running, kernels.last()) {
        (Some(running), Some(headers)) if &running != headers => (
            false,
            format!(
                "Для управления вентиляторами и MUX нужен Linuwu-Sense. Перезагрузи ноутбук: сейчас ядро {running}, заголовки установлены для {headers}. После перезагрузки установи драйвер кнопкой ниже."
            ),
        ),
        (Some(running), Some(_)) => (
            true,
            format!(
                "Linuwu-Sense не загружен. Заголовки ядра {running} найдены; установи драйвер кнопкой ниже."
            ),
        ),
        (Some(running), None) => (
            false,
            format!(
                "Linuwu-Sense не загружен. Установи linux-headers для ядра {running}, затем установи драйвер."
            ),
        ),
        _ => (
            false,
            "Linuwu-Sense не загружен; проверить ядро и его заголовки не удалось.".to_owned(),
        ),
    }
}

fn collect_cpu(snapshot: &mut Snapshot) {
    let Ok(contents) = fs::read_to_string("/proc/stat") else {
        return;
    };
    let Some(line) = contents.lines().next() else {
        return;
    };
    let values: Vec<u64> = line
        .split_whitespace()
        .skip(1)
        .filter_map(|value| value.parse().ok())
        .collect();
    if values.len() < 4 {
        return;
    }
    let total: u64 = values.iter().sum();
    let idle = values[3] + values.get(4).copied().unwrap_or(0);
    static PREVIOUS: OnceLock<Mutex<Option<(u64, u64)>>> = OnceLock::new();
    let state = PREVIOUS.get_or_init(|| Mutex::new(None));
    if let Ok(mut previous) = state.lock() {
        if let Some((old_total, old_idle)) = *previous {
            let elapsed = total.saturating_sub(old_total);
            let idle_elapsed = idle.saturating_sub(old_idle);
            if elapsed > 0 {
                snapshot.cpu_load_percent =
                    Some((elapsed - idle_elapsed) as f64 * 100.0 / elapsed as f64);
            }
        }
        *previous = Some((total, idle));
    }
    static CORES: OnceLock<Mutex<HashMap<String, (u64, u64)>>> = OnceLock::new();
    if let Ok(mut previous) = CORES.get_or_init(|| Mutex::new(HashMap::new())).lock() {
        for core in contents
            .lines()
            .filter(|line| line.starts_with("cpu") && !line.starts_with("cpu "))
        {
            let mut fields = core.split_whitespace();
            let Some(name) = fields.next() else { continue };
            let ticks: Vec<u64> = fields.filter_map(|field| field.parse().ok()).collect();
            if ticks.len() < 4 {
                continue;
            }
            let core_total: u64 = ticks.iter().sum();
            let core_idle = ticks[3] + ticks.get(4).copied().unwrap_or(0);
            if let Some((old_total, old_idle)) = previous.get(name) {
                let elapsed = core_total.saturating_sub(*old_total);
                let idle_elapsed = core_idle.saturating_sub(*old_idle);
                if elapsed > 0 {
                    snapshot.cpu_core_loads.push((
                        name.to_owned(),
                        elapsed.saturating_sub(idle_elapsed) as f64 * 100.0 / elapsed as f64,
                    ));
                }
            }
            previous.insert(name.to_owned(), (core_total, core_idle));
        }
    }
    if let Ok(processors) = fs::read_dir("/sys/devices/system/cpu") {
        for processor in processors.flatten() {
            let name = processor.file_name().to_string_lossy().into_owned();
            if !name.strip_prefix("cpu").is_some_and(|index| {
                !index.is_empty() && index.bytes().all(|byte| byte.is_ascii_digit())
            }) {
                continue;
            }
            if let Some(mhz) = read_text(&processor.path().join("cpufreq/scaling_cur_freq"))
                .and_then(|value| value.parse::<f64>().ok())
                .map(|khz| khz / 1000.0)
            {
                snapshot.cpu_core_clocks_mhz.push((name, mhz));
            }
        }
        snapshot
            .cpu_core_clocks_mhz
            .sort_by_key(|(name, _)| name.strip_prefix("cpu").and_then(|v| v.parse::<u32>().ok()));
    }
    snapshot.cpu_clock_mhz = read_text(Path::new(
        "/sys/devices/system/cpu/cpu0/cpufreq/scaling_cur_freq",
    ))
    .and_then(|value| value.parse::<f64>().ok())
    .map(|khz| khz / 1000.0);
}

fn collect_network(snapshot: &mut Snapshot) {
    let Ok(interfaces) = fs::read_dir("/sys/class/net") else {
        return;
    };
    let mut totals = (0u64, 0u64);
    for entry in interfaces.flatten() {
        let interface = entry.path();
        if entry.file_name() == "lo" || !interface.join("device").exists() {
            continue;
        }
        let rx = read_text(&interface.join("statistics/rx_bytes"))
            .and_then(|value| value.parse::<u64>().ok());
        let tx = read_text(&interface.join("statistics/tx_bytes"))
            .and_then(|value| value.parse::<u64>().ok());
        if let (Some(rx), Some(tx)) = (rx, tx) {
            totals.0 += rx;
            totals.1 += tx;
        }
    }
    static PREVIOUS: OnceLock<Mutex<Option<(u64, u64, Instant)>>> = OnceLock::new();
    if let Ok(mut previous) = PREVIOUS.get_or_init(|| Mutex::new(None)).lock() {
        let now = Instant::now();
        if let Some((old_rx, old_tx, old_time)) = *previous {
            let seconds = now.duration_since(old_time).as_secs_f64();
            if seconds > 0.0 {
                snapshot.network_rx_bytes_per_second =
                    Some((totals.0.saturating_sub(old_rx) as f64 / seconds) as u64);
                snapshot.network_tx_bytes_per_second =
                    Some((totals.1.saturating_sub(old_tx) as f64 / seconds) as u64);
            }
        }
        *previous = Some((totals.0, totals.1, now));
    }
}

fn collect_temperatures(snapshot: &mut Snapshot) {
    let Ok(devices) = fs::read_dir("/sys/class/hwmon") else {
        return;
    };

    for entry in devices.flatten() {
        let directory = entry.path();
        let device = read_text(&directory.join("name")).unwrap_or_else(|| "hwmon".into());
        let Ok(files) = fs::read_dir(&directory) else {
            continue;
        };

        for file in files.flatten() {
            let filename = file.file_name().to_string_lossy().into_owned();
            if !filename.starts_with("temp") || !filename.ends_with("_input") {
                continue;
            }
            let Some(value) = read_text(&file.path()).and_then(|text| text.parse::<i64>().ok())
            else {
                continue;
            };
            let label_file = filename.replace("_input", "_label");
            let sensor = read_text(&directory.join(label_file)).unwrap_or(filename);
            snapshot.temperatures.push(Temperature {
                device: device.clone(),
                sensor,
                celsius: value as f64 / 1000.0,
            });
        }

        let Ok(files) = fs::read_dir(&directory) else {
            continue;
        };
        for file in files.flatten() {
            let filename = file.file_name().to_string_lossy().into_owned();
            if !filename.starts_with("fan") || !filename.ends_with("_input") {
                continue;
            }
            let Some(rpm) = read_text(&file.path()).and_then(|text| text.parse::<u32>().ok())
            else {
                continue;
            };
            let label_file = filename.replace("_input", "_label");
            let sensor = read_text(&directory.join(label_file)).unwrap_or(filename);
            snapshot.fan_speeds.push(FanSpeed {
                device: device.clone(),
                sensor,
                rpm,
            });
        }
    }
}

fn collect_battery(snapshot: &mut Snapshot) {
    let root = Path::new("/sys/class/power_supply");
    let Ok(supplies) = fs::read_dir(root) else {
        return;
    };

    for supply in supplies.flatten() {
        let path = supply.path();
        let supply_type = read_text(&path.join("type")).unwrap_or_default();
        match supply_type.as_str() {
            "Battery" if snapshot.battery_percent.is_none() => {
                snapshot.battery_percent = read_text(&path.join("capacity"))
                    .and_then(|value| value.parse::<u8>().ok())
                    .map(|capacity| capacity.min(100));
                snapshot.battery_status = read_text(&path.join("status"));
                snapshot.battery_time_remaining_seconds =
                    battery_time_remaining(&path, snapshot.battery_status.as_deref());

                let charge = (path.join("charge_full"), path.join("charge_full_design"));
                let energy = (path.join("energy_full"), path.join("energy_full_design"));
                let (full_path, design_path) = if charge.0.exists() && charge.1.exists() {
                    (&charge.0, &charge.1)
                } else {
                    (&energy.0, &energy.1)
                };
                if let (Some(full), Some(design)) = (
                    read_text(full_path).and_then(|value| value.parse::<u64>().ok()),
                    read_text(design_path).and_then(|value| value.parse::<u64>().ok()),
                ) && design > 0
                {
                    snapshot.battery_health_percent =
                        Some((full.saturating_mul(100) / design).min(100) as u8);
                }
            }
            kind if kind == "Mains" || kind.starts_with("USB") => {
                if let Some(online) =
                    read_text(&path.join("online")).and_then(|value| value.parse::<u8>().ok())
                {
                    snapshot.on_ac_power =
                        Some(snapshot.on_ac_power.unwrap_or(false) || online == 1);
                }
            }
            _ => {}
        }
    }
}

fn battery_time_remaining(battery: &Path, status: Option<&str>) -> Option<u64> {
    let direct_attribute = match status? {
        "Discharging" => ["time_to_empty_avg", "time_to_empty_now"],
        "Charging" => ["time_to_full_avg", "time_to_full_now"],
        _ => return None,
    };
    for attribute in direct_attribute {
        if let Some(seconds) = read_text(&battery.join(attribute))
            .and_then(|value| value.parse::<u64>().ok())
            .filter(|seconds| *seconds > 0)
        {
            return Some(seconds);
        }
    }

    let remaining = |now: u64, full: Option<u64>| {
        if status == Some("Discharging") {
            Some(now)
        } else {
            full.map(|full| full.saturating_sub(now))
        }
    };
    let estimate = |remaining: u64, rate: u64| {
        (remaining > 0 && rate > 0)
            .then(|| (remaining as f64 / rate as f64 * 3600.0).round() as u64)
    };

    if let (Some(now), Some(current)) = (
        read_text(&battery.join("charge_now")).and_then(|value| value.parse::<u64>().ok()),
        read_text(&battery.join("current_now"))
            .and_then(|value| value.parse::<i64>().ok())
            .map(i64::unsigned_abs),
    ) {
        let full = read_text(&battery.join("charge_full")).and_then(|value| value.parse().ok());
        if let Some(seconds) = remaining(now, full).and_then(|amount| estimate(amount, current)) {
            return (seconds <= 48 * 60 * 60).then_some(seconds);
        }
    }

    let energy_now = read_text(&battery.join("energy_now"))?
        .parse::<u64>()
        .ok()?;
    let power = read_text(&battery.join("power_now"))?
        .parse::<i64>()
        .ok()?
        .unsigned_abs();
    let energy_full = read_text(&battery.join("energy_full")).and_then(|value| value.parse().ok());
    let seconds = estimate(remaining(energy_now, energy_full)?, power)?;
    (seconds <= 48 * 60 * 60).then_some(seconds)
}

fn collect_root_storage(snapshot: &mut Snapshot) {
    let Ok(output) = Command::new("df")
        .args(["-B1", "--output=used,avail,pcent", "--", "/"])
        .output()
    else {
        return;
    };
    if !output.status.success() {
        return;
    }
    let Ok(text) = String::from_utf8(output.stdout) else {
        return;
    };
    let Some(row) = text.lines().nth(1) else {
        return;
    };
    let fields: Vec<_> = row.split_whitespace().collect();
    if fields.len() < 3 {
        return;
    }
    snapshot.root_used_percent = fields[2].trim_end_matches('%').parse().ok();
    snapshot.root_free_bytes = fields[1].parse().ok();
}

fn collect_memory(snapshot: &mut Snapshot) {
    let Ok(contents) = fs::read_to_string("/proc/meminfo") else {
        return;
    };
    let value = |name: &str| -> Option<f64> {
        contents.lines().find_map(|line| {
            let (key, rest) = line.split_once(':')?;
            if key != name {
                return None;
            }
            rest.split_whitespace().next()?.parse::<f64>().ok()
        })
    };
    if let (Some(total), Some(available)) = (value("MemTotal"), value("MemAvailable")) {
        snapshot.memory_percent = Some((total - available) * 100.0 / total);
    }
}

fn collect_nvidia(snapshot: &mut Snapshot) {
    let output = Command::new("nvidia-smi")
        .args([
            "--query-gpu=name,temperature.gpu,utilization.gpu,memory.used,memory.total,power.draw,clocks.gr",
            "--format=csv,noheader,nounits",
        ])
        .output();
    let Ok(output) = output else { return };
    if !output.status.success() {
        return;
    }
    let Ok(stdout) = String::from_utf8(output.stdout) else {
        return;
    };
    let Some(line) = stdout.lines().next() else {
        return;
    };
    let fields: Vec<_> = line.split(',').map(str::trim).collect();
    if fields.len() >= 7 {
        snapshot.gpu_name = Some(fields[0].to_owned());
        snapshot.gpu_temperature = Some(format!("{} °C", fields[1]));
        snapshot.gpu_load = Some(format!("{} %", fields[2]));
        snapshot.gpu_memory = Some(format!("{} / {} MiB", fields[3], fields[4]));
        snapshot.gpu_power = Some(format!("{} W", fields[5]));
        snapshot.gpu_clock_mhz = Some(format!("{} MHz", fields[6]));
    }
}

fn collect_amdgpu(snapshot: &mut Snapshot) {
    let Ok(cards) = fs::read_dir("/sys/class/drm") else {
        return;
    };
    let Some(device) = cards.flatten().find_map(|card| {
        let name = card.file_name().to_string_lossy().into_owned();
        if !name.starts_with("card") || !name[4..].bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let device = card.path().join("device");
        let driver = fs::read_link(device.join("driver")).ok()?;
        (driver.file_name().and_then(|name| name.to_str()) == Some("amdgpu")).then_some(device)
    }) else {
        return;
    };
    snapshot.amd_gpu_name = read_text(&device.join("product_name"));
    snapshot.amd_gpu_load_percent =
        read_text(&device.join("gpu_busy_percent")).and_then(|value| value.parse::<u8>().ok());
    snapshot.amd_gpu_memory_used_bytes =
        read_text(&device.join("mem_info_vram_used")).and_then(|value| value.parse().ok());
    snapshot.amd_gpu_memory_total_bytes =
        read_text(&device.join("mem_info_vram_total")).and_then(|value| value.parse().ok());

    if let Ok(hwmons) = fs::read_dir("/sys/class/hwmon") {
        if let Some(hwmon) = hwmons
            .flatten()
            .find(|entry| read_text(&entry.path().join("name")).as_deref() == Some("amdgpu"))
        {
            let path = hwmon.path();
            snapshot.amd_gpu_clock_mhz = read_text(&path.join("freq1_input"))
                .and_then(|value| value.parse::<f64>().ok())
                .map(|hz| hz / 1_000_000.0);
            snapshot.amd_gpu_power_watts = read_text(&path.join("power1_average"))
                .and_then(|value| value.parse::<f64>().ok())
                .map(|microwatts| microwatts / 1_000_000.0);
        }
    }
}

fn collect_driver_state(snapshot: &mut Snapshot) {
    snapshot.driver_available = Path::new("/sys/module/linuwu_sense").exists();
    if let Some(path) = driver_file("gpu_mode") {
        snapshot.driver_available = true;
        snapshot.gpu_mode = read_text(&path).and_then(|value| value.parse().ok());
    }
    if let Some(path) = driver_file("fan_speed") {
        snapshot.driver_available = true;
        if let Some(value) = read_text(&path) {
            let mut fields = value
                .split(',')
                .filter_map(|field| field.trim().parse::<u8>().ok());
            snapshot.cpu_fan = fields.next();
            snapshot.gpu_fan = fields.next();
        }
    }
    if let Some(path) = driver_file("battery_limiter") {
        snapshot.driver_available = true;
        snapshot.battery_limiter = read_text(&path).map(|value| value == "1");
    }
    if let Some(path) = driver_file("battery_calibration") {
        snapshot.driver_available = true;
        snapshot.battery_calibration = read_text(&path).map(|value| value == "1");
    }
    if let Some(path) = driver_file("usb_charging") {
        snapshot.driver_available = true;
        snapshot.usb_charging_limit = read_text(&path).and_then(|value| value.parse().ok());
    }
    if let Some(path) = driver_file("lcd_override") {
        snapshot.driver_available = true;
        snapshot.lcd_overdrive = read_text(&path).map(|value| value == "1");
    }
    if let Some(path) = driver_file("boot_animation_sound") {
        snapshot.driver_available = true;
        snapshot.boot_animation_sound = read_text(&path).map(|value| value == "1");
    }
    if let Some(path) = driver_file("backlight_timeout") {
        snapshot.driver_available = true;
        snapshot.backlight_timeout = read_text(&path).map(|value| value == "1");
    }
}

pub fn available_driver_file(name: &str) -> Option<PathBuf> {
    driver_file(name)
}

pub fn write_value(path: &Path, value: &str) -> std::io::Result<()> {
    fs::write(path, format!("{value}\n"))
}
