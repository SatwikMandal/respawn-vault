use rand::Rng;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

pub const MAX_SNAPSHOTS_PER_GAME: usize = 5;

fn default_data_dir_str() -> String {
    default_app_dir().to_string_lossy().to_string()
}

fn generate_uplay_id() -> String {
    let mut rng = rand::thread_rng();
    let a: u32 = rng.gen_range(0..=u32::MAX);
    let b: u16 = rng.gen_range(0..=u16::MAX);
    let c: u16 = (rng.gen_range(0..=u16::MAX) & 0x0fff) | 0x4000;
    let d: u16 = (rng.gen_range(0..=u16::MAX) & 0x3fff) | 0x8000;
    let e1: u16 = rng.gen_range(0..=u16::MAX);
    let e2: u32 = rng.gen_range(0..=u32::MAX);
    format!("{:08x}-{:04x}-{:04x}-{:04x}-{:04x}{:08x}", a, b, c, d, e1, e2)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    pub username: String,
    pub account_id: String,
    pub steam_id_64: String,
    #[serde(default = "generate_uplay_id")]
    pub uplay_id: String,
    #[serde(default = "default_data_dir_str")]
    pub data_dir: String,
}

/// Portable identity stored inside `<data_dir>/vault_identity.json` so your universal IDs
/// survive a full Windows reinstall when you reconnect your Vault folder.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct VaultIdentity {
    username: String,
    account_id: String,
    steam_id_64: String,
    #[serde(default = "generate_uplay_id")]
    uplay_id: String,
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

fn identity_file_in(dir: &Path) -> PathBuf {
    dir.join("vault_identity.json")
}

fn write_vault_identity(dir: &Path, settings: &AppSettings) {
    let id = VaultIdentity {
        username: settings.username.clone(),
        account_id: settings.account_id.clone(),
        steam_id_64: settings.steam_id_64.clone(),
        uplay_id: settings.uplay_id.clone(),
    };
    if let Ok(json) = serde_json::to_string_pretty(&id) {
        let _ = fs::write(identity_file_in(dir), json);
    }
}

/// Resolves a stored snapshot `zip_path` (either portable relative path like
/// "12345/20260401_120000.zip" or a legacy absolute path) against the active Vault directory.
pub fn resolve_snapshot_path(stored_path: &str) -> PathBuf {
    let p = Path::new(stored_path);
    if p.is_absolute() {
        if p.exists() {
            return p.to_path_buf();
        }
        // Fallback for legacy absolute paths after moving the Vault folder
        if let (Some(file_name), Some(parent_name)) = (
            p.file_name(),
            p.parent().and_then(|parent| parent.file_name()),
        ) {
            let migrated = saves_dir().join(parent_name).join(file_name);
            if migrated.exists() {
                return migrated;
            }
        }
        return p.to_path_buf();
    }
    saves_dir().join(p)
}

pub fn ensure_directories() -> Result<(), String> {
    fs::create_dir_all(default_app_dir()).map_err(|e| e.to_string())?;
    let data_dir = active_data_dir();
    fs::create_dir_all(&data_dir).map_err(|e| e.to_string())?;
    fs::create_dir_all(data_dir.join("Vault")).map_err(|e| e.to_string())?;
    if !identity_file_in(&data_dir).exists() {
        if let Ok(settings) = load_or_create_settings() {
            write_vault_identity(&data_dir, &settings);
        }
    }
    Ok(())
}

pub fn load_or_create_settings() -> Result<AppSettings, String> {
    fs::create_dir_all(default_app_dir()).map_err(|e| e.to_string())?;
    let path = config_file();

    if path.exists() {
        let content = fs::read_to_string(&path).map_err(|e| e.to_string())?;
        let settings: AppSettings = serde_json::from_str(&content).map_err(|e| e.to_string())?;
        if !content.contains("uplay_id") {
            let _ = save_settings(&settings);
        }
        return Ok(settings);
    }

    let mut rng = rand::thread_rng();
    let account_id: u64 = rng.gen_range(10_000_000..999_999_999);
    let steam_id_64: u64 = 76561197960265728 + account_id;

    let settings = AppSettings {
        username: "Player".to_string(),
        account_id: account_id.to_string(),
        steam_id_64: steam_id_64.to_string(),
        uplay_id: generate_uplay_id(),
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

fn copy_dir_missing(src: &Path, dst: &Path) -> Result<(), String> {
    if !src.exists() {
        return Ok(());
    }
    fs::create_dir_all(dst).map_err(|e| e.to_string())?;
    for entry in fs::read_dir(src).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        if src_path.is_dir() {
            copy_dir_missing(&src_path, &dst_path)?;
        } else if src_path.is_file() && !dst_path.exists() {
            fs::copy(&src_path, &dst_path).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn same_dir(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| {
        p.to_string_lossy()
            .trim()
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_ascii_lowercase()
    };
    norm(a) == norm(b)
}

/// Switches the active data directory, creates Vault/, migrates launcher.db + Vault snapshots,
/// and adopts an existing `vault_identity.json` if connecting to a Vault from a previous OS install.
pub fn update_data_dir(new_dir: &str) -> Result<AppSettings, String> {
    let old_data_dir = active_data_dir();
    let old_db = db_path();
    let old_vault = saves_dir();
    let new_path = Path::new(new_dir);
    let new_vault = new_path.join("Vault");

    fs::create_dir_all(new_path).map_err(|e| e.to_string())?;
    fs::create_dir_all(&new_vault).map_err(|e| e.to_string())?;

    if !same_dir(&old_data_dir, new_path) {
        let new_db = new_path.join("launcher.db");
        if old_db.exists() && !new_db.exists() {
            fs::copy(&old_db, &new_db).map_err(|e| e.to_string())?;
        }
        copy_dir_missing(&old_vault, &new_vault)?;
    }

    let mut settings = load_or_create_settings()?;
    settings.data_dir = new_dir.to_string();

    // If the target Vault already has a vault_identity.json (e.g. after a Windows reinstall),
    // adopt those original IDs so all existing encrypted saves keep working!
    let target_identity = identity_file_in(new_path);
    if target_identity.exists() {
        if let Ok(content) = fs::read_to_string(&target_identity) {
            if let Ok(existing_id) = serde_json::from_str::<VaultIdentity>(&content) {
                settings.username = existing_id.username;
                settings.account_id = existing_id.account_id;
                settings.steam_id_64 = existing_id.steam_id_64;
                settings.uplay_id = existing_id.uplay_id;
            }
        }
    } else {
        write_vault_identity(new_path, &settings);
    }

    save_settings(&settings)?;
    Ok(settings)
}