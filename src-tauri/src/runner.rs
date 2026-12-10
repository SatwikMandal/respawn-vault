use crate::{config, db, detector, patcher, vault};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Full launch lifecycle:
/// 1. Patch crack SteamID
/// 2. Restore latest Vault save if missing/outdated (handles fresh reinstalls & new cracks)
/// 3. Launch the game and wait for it to close
/// 4. Backup new save progress into the Vault
pub fn launch_and_sync(app_id: &str) -> Result<String, String> {
    let game = db::get_game(app_id)?
        .ok_or_else(|| format!("Game '{}' not found in library.", app_id))?;

    let settings = config::load_or_create_settings()?;
    let install_dir = Path::new(&game.install_dir);

    // 1. Ensure universal SteamID is patched before launch
    if let Ok(msg) = patcher::patch_steam_id(install_dir, &game.emulator_type, &settings) {
        println!("[RespawnVault] {}", msg);
    }

    // Resolve where this install stores its saves
    let save_dir: Option<PathBuf> = game
        .custom_save_path
        .as_ref()
        .map(PathBuf::from)
        .or_else(|| detector::resolve_emulator_save_path(&game.emulator_type, &game.app_id));

    // 2. Pre-launch restore (if this is a fresh install / new crack)
    if let Some(ref dir) = save_dir {
        if vault::restore_latest_save(&game.app_id, dir)? {
            println!("[RespawnVault] Restored latest save into {:?}", dir);
        }
    }

    // 3. Launch the game executable
    println!("[RespawnVault] Launching: {}", game.exe_path);
    let mut child = Command::new(&game.exe_path)
        .current_dir(install_dir)
        .spawn()
        .map_err(|e| format!("Failed to launch game: {}", e))?;

    let _ = db::update_last_played(&game.app_id);

    // Wait for the game to exit
    let _ = child.wait().map_err(|e| e.to_string())?;
    println!("[RespawnVault] Game closed: {}", game.name);

    // 4. Post-exit backup
    if let Some(ref dir) = save_dir {
        match vault::backup_save(&game.app_id, dir)? {
            Some(zip_path) => {
                println!("[RespawnVault] Backed up save to {}", zip_path);
                return Ok(format!("Session ended. Save backed up for {}.", game.name));
            }
            None => {
                return Ok(format!("Session ended. No save changes detected for {}.", game.name));
            }
        }
    }

    Ok(format!(
        "Session ended for {} (no save folder configured yet).",
        game.name
    ))
}