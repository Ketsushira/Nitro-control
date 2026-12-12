use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Scenario {
    pub name: String,
    #[serde(default)]
    pub linked_apps: Vec<String>,
    #[serde(default)]
    pub audio_preset: String,
    pub ac_profile: String,
    pub battery_profile: String,
    pub cpu_fan: u8,
    pub gpu_fan: u8,
    pub rgb_effect: u8,
    pub rgb_brightness: u8,
    pub rgb_speed: u8,
    pub rgb_direction: u8,
    pub rgb_colors: [[u8; 3]; 4],
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ScenarioStore {
    pub scenarios: Vec<Scenario>,
}

impl ScenarioStore {
    pub fn load() -> Self {
        let Ok(contents) = fs::read_to_string(settings_path()) else {
            return Self::default();
        };
        serde_json::from_str(&contents).unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        let path = settings_path();
        let parent = path
            .parent()
            .ok_or_else(|| "не удалось найти каталог настроек".to_owned())?;
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        let contents = serde_json::to_vec_pretty(self).map_err(|error| error.to_string())?;
        let temporary = parent.join("scenarios.json.tmp");
        fs::write(&temporary, contents).map_err(|error| error.to_string())?;
        fs::rename(&temporary, &path).map_err(|error| error.to_string())
    }
}

fn settings_path() -> PathBuf {
    if let Some(config_home) = std::env::var_os("XDG_CONFIG_HOME") {
        return PathBuf::from(config_home)
            .join("nitro-control")
            .join("scenarios.json");
    }
    let home = std::env::var_os("HOME").unwrap_or_else(|| ".".into());
    PathBuf::from(home)
        .join(".config")
        .join("nitro-control")
        .join("scenarios.json")
}
