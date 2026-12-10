use rand::Rng;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

pub const MAX_SNAPSHOTS_PER_GAME: usize = 5;

fn default_data_dir_str() -> String {
    default_app_dir().to_string_lossy().to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    pub username: String,
    pub account_id: String,
    pub steam_id_64: String,
    #[serde(default = "default_data_dir_str")]
    pub data_dir: String,
}

/// Tiny pointer directory that always holds settings.json
pub fn default_app_dir() -> PathBuf {
    let base = dirs::data_local_dir().unwrap_or_else(|| PathBuf::from("."));
    base.join("RespawnVault")
}

pub fn config_file() -> PathBuf {
    default_app_dir().join("settings.json")
}

/// Returns the user-chosen data directory (e.g. D:\RespawnData)
pub fn active_data_dir() -> PathBuf {
    if let Ok(settings) = load_or_create_settings() {
        if !settings.data_dir.trim().is_empty() {
            return PathBuf::from(settings.data_dir);
        }
    }
    default_app_dir()
}

pub fn saves_dir() -> PathBuf {
    active_data_dir().join("Vault")
}

pub fn db_path() -> PathBuf {
    active_data_dir().join("launcher.db")
}

pub fn ensure_directories() -> Result<(), String> {
    fs::create_dir_all(default_app_dir()).map_err(|e| e.to_string())?;
    let data_dir = active_data_dir();
    fs::create_dir_all(&data_dir).map_err(|e| e.to_string())?;
    fs::create_dir_all(data_dir.join("Vault")).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn load_or_create_settings() -> Result<AppSettings, String> {
    fs::create_dir_all(default_app_dir()).map_err(|e| e.to_string())?;
    let path = config_file();

    if path.exists() {
        let content = fs::read_to_string(&path).map_err(|e| e.to_string())?;
        let settings: AppSettings = serde_json::from_str(&content).map_err(|e| e.to_string())?;
        return Ok(settings);
    }

    let mut rng = rand::thread_rng();
    let account_id: u64 = rng.gen_range(10_000_000..999_999_999);
    let steam_id_64: u64 = 76561197960265728 + account_id;

    let settings = AppSettings {
        username: "Player".to_string(),
        account_id: account_id.to_string(),
        steam_id_64: steam_id_64.to_string(),
        data_dir: default_data_dir_str(),
    };

    save_settings(&settings)?;
    Ok(settings)
}

pub fn save_settings(settings: &AppSettings) -> Result<(), String> {
    fs::create_dir_all(default_app_dir()).map_err(|e| e.to_string())?;
    let json = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    fs::write(config_file(), json).map_err(|e| e.to_string())?;
    Ok(())
}

/// Switches the active data directory, creates Vault/, and copies launcher.db if needed.
pub fn update_data_dir(new_dir: &str) -> Result<AppSettings, String> {
    let old_db = db_path();
    let new_path = Path::new(new_dir);

    fs::create_dir_all(new_path).map_err(|e| e.to_string())?;
    fs::create_dir_all(new_path.join("Vault")).map_err(|e| e.to_string())?;

    let new_db = new_path.join("launcher.db");
    if old_db.exists() && !new_db.exists() {
        let _ = fs::copy(&old_db, &new_db);
    }

    let mut settings = load_or_create_settings()?;
    settings.data_dir = new_dir.to_string();
    save_settings(&settings)?;

    Ok(settings)
}