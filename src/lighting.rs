use std::fs;
use std::fs::OpenOptions;
use std::io;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};

const HIDIOCSFEATURE_11: libc::c_ulong = 0xC00B_4806;

#[derive(Clone, Copy, Debug)]
pub struct Rgb {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
}

pub fn controller_path() -> Option<PathBuf> {
    let devices = fs::read_dir("/sys/class/hidraw").ok()?;
    for entry in devices.flatten() {
        let device = entry.path().join("device/uevent");
        let Ok(info) = fs::read_to_string(device) else {
            continue;
        };
        if info
            .lines()
            .any(|line| line == "HID_NAME=ENEK5130:00 0CF2:5130")
        {
            return Some(Path::new("/dev").join(entry.file_name()));
        }
    }
    None
}

pub fn is_supported_effect(effect: u8) -> bool {
    matches!(effect, 0x02 | 0x04 | 0x05 | 0x07 | 0x09 | 0x0A | 0x0B)
}

pub fn apply(
    effect: u8,
    brightness: u8,
    speed: u8,
    direction: u8,
    colors: [Rgb; 4],
) -> io::Result<()> {
    if !is_supported_effect(effect) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "неподдерживаемый эффект RGB",
        ));
    }
    if brightness > 100 || speed > 10 || !(1..=2).contains(&direction) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "яркость, скорость или направление вне допустимого диапазона",
        ));
    }
    let path = controller_path().ok_or_else(|| {
        io::Error::new(io::ErrorKind::NotFound, "контроллер ENEK5130 не обнаружен")
    })?;
    let device = OpenOptions::new().read(true).write(true).open(path)?;

    // Для статического режима отправляем отдельный HID-отчёт на каждую зону.
    // Динамические эффекты запускаются одной командой на все зоны.
    if effect == 0x02 {
        for (index, color) in colors.into_iter().enumerate() {
            send_report(
                device.as_raw_fd(),
                effect,
                brightness,
                speed,
                direction,
                color,
                1 << index,
            )?;
        }
    } else {
        send_report(
            device.as_raw_fd(),
            effect,
            brightness,
            speed,
            direction,
            colors[0],
            0x0f,
        )?;
    }
    Ok(())
}

fn send_report(
    fd: std::os::fd::RawFd,
    effect: u8,
    brightness: u8,
    speed: u8,
    direction: u8,
    color: Rgb,
    zones: u8,
) -> io::Result<()> {
    let mut report = [
        0xa4,
        0x21,
        effect,
        brightness,
        speed,
        direction,
        color.red,
        color.green,
        color.blue,
        zones,
        0x00,
    ];
    // Linux hidraw exposes feature reports through ioctl; ordinary write() is unreliable on this HID device.
    let result = unsafe { libc::ioctl(fd, HIDIOCSFEATURE_11, report.as_mut_ptr()) };
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
