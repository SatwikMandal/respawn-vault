mod config;
mod db;
mod detector;
mod patcher;
mod runner;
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
    db::list_games()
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
        custom_save_path: custom_save_path.or(detected.detected_save_path),
        last_played: None,
    };

    db::upsert_game(&game)?;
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
            launch_game,
            get_exe_icon
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}