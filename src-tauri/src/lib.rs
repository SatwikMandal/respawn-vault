mod config;
mod db;
mod detector;
mod patcher;
mod runner;
mod tracker;
mod vault;

use std::path::{Path, PathBuf};

#[tauri::command]
fn get_settings() -> Result<config::AppSettings, String> {
    config::load_or_create_settings()
}

#[tauri::command]
fn set_data_dir(new_dir: String) -> Result<config::AppSettings, String> {
    let settings = config::update_data_dir(&new_dir)?;
    db::init_db()?;
    Ok(settings)
}

#[tauri::command]
fn get_games() -> Result<Vec<db::Game>, String> {
    let mut games = db::list_games()?;
    for game in &mut games {
        if game.custom_save_path.is_none() {
            game.custom_save_path =
                detector::resolve_emulator_save_path(&game.emulator_type, &game.app_id)
                    .map(|p| p.to_string_lossy().to_string());
        }
    }
    Ok(games)
}

#[tauri::command]
fn add_game(
    exe_path: String,
    custom_name: Option<String>,
    custom_save_path: Option<String>,
) -> Result<db::Game, String> {
    let exe = Path::new(&exe_path);
    let install_dir = detector::resolve_game_root(exe);

    let detected = detector::detect_game(&install_dir);
    let settings = config::load_or_create_settings()?;

    if let Ok(msg) = patcher::patch_steam_id(&install_dir, &detected.emulator_type, &settings) {
        println!("[RespawnVault] {}", msg);
    }

    let existing = db::get_game(&detected.app_id)?;

    let resolved_save_path = if custom_save_path.is_some() {
        custom_save_path
    } else if let Some(ref old) = existing {
        let emulator_changed = old.emulator_type != detected.emulator_type;
        let old_was_emulator_path = old
            .custom_save_path
            .as_deref()
            .map(|p| detector::is_emulator_save_path(p, &old.emulator_type, &old.app_id))
            .unwrap_or(false);

        if emulator_changed && old_was_emulator_path {
            detected.detected_save_path
        } else {
            old.custom_save_path.clone().or(detected.detected_save_path)
        }
    } else {
        detected.detected_save_path
    };

    let name = custom_name.unwrap_or_else(|| {
        install_dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("Untitled Game")
            .to_string()
    });

    let install_dir_str = install_dir.to_string_lossy().to_string();

    let game = db::Game {
        app_id: detected.app_id,
        name,
        exe_path,
        install_dir: install_dir_str,
        emulator_type: detected.emulator_type,
        custom_save_path: resolved_save_path,
        last_played: None,
    };

    db::upsert_game(&game)?;

    // Legacy Save Hunter: if Vault has no snapshots yet and the current save folder is empty,
    // check other emulator folders for leftover saves from an older crack and import them.
    let has_snapshot = db::get_latest_snapshot(&game.app_id)?.is_some();
    let current_has_files = game
        .custom_save_path
        .as_deref()
        .map(|p| detector::dir_has_files(Path::new(p)))
        .unwrap_or(false);

    if !has_snapshot && !current_has_files {
        if let Some((legacy_emu, legacy_dir)) =
            detector::find_legacy_emulator_saves(&game.app_id, &game.emulator_type)
        {
            if let Ok(Some(_)) = vault::backup_save(&game.app_id, &legacy_dir) {
                println!(
                    "[RespawnVault] Imported legacy {} saves from {:?} into Vault!",
                    legacy_emu, legacy_dir
                );
                if let Some(ref target_str) = game.custom_save_path {
                    let _ = vault::restore_latest_save(&game.app_id, Path::new(target_str));
                }
            }
        }
    }

    Ok(game)
}

#[tauri::command]
fn update_game(
    app_id: String,
    name: String,
    custom_save_path: Option<String>,
) -> Result<(), String> {
    db::update_game_meta(&app_id, &name, custom_save_path)
}

#[tauri::command]
fn delete_game(app_id: String) -> Result<(), String> {
    db::delete_game(&app_id)
}

#[tauri::command]
async fn backup_now(app_id: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let game = db::get_game(&app_id)?
            .ok_or_else(|| "Game not found.".to_string())?;
        let save_dir = game
            .custom_save_path
            .as_ref()
            .map(PathBuf::from)
            .or_else(|| detector::resolve_emulator_save_path(&game.emulator_type, &game.app_id))
            .ok_or_else(|| "No save folder set for this game.".to_string())?;

        match vault::backup_save(&game.app_id, &save_dir)? {
            Some(_) => Ok(format!("Backed up saves for {}.", game.name)),
            None => Ok(format!("{} saves are already up to date.", game.name)),
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn import_save(app_id: String, source_dir: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let game = db::get_game(&app_id)?
            .ok_or_else(|| "Game not found.".to_string())?;

        let target_dir = game
            .custom_save_path
            .as_ref()
            .map(PathBuf::from)
            .or_else(|| detector::resolve_emulator_save_path(&game.emulator_type, &game.app_id));

        let restored = vault::import_save_folder(
            &game.app_id,
            Path::new(&source_dir),
            target_dir.as_deref(),
        )?;

        if restored {
            Ok(format!(
                "Imported and restored saves for {}. Ready to play!",
                game.name
            ))
        } else {
            Ok(format!(
                "Imported saves into Vault for {}. Launch once or set the save folder to restore.",
                game.name
            ))
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn launch_game(app_id: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || runner::launch_and_sync(&app_id))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn get_exe_icon(exe_path: String) -> Option<String> {
    windows_icons::get_icon_base64_by_path(&exe_path).ok()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = config::load_or_create_settings();
    let _ = db::init_db();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            get_settings,
            set_data_dir,
            get_games,
            add_game,
            update_game,
            delete_game,
            backup_now,
            import_save,
            launch_game,
            get_exe_icon
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}