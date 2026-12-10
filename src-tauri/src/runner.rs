use crate::{config, db, detector, patcher, vault};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};
use sysinfo::{Pid, ProcessesToUpdate, System};

/// Full launch lifecycle:
/// 1. Patch crack SteamID
/// 2. Restore latest Vault save if missing/outdated (without clobbering newer local saves)
/// 3. Launch the game and watch the full process tree + install directory
/// 4. Backup new save progress into the Vault once all game processes exit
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

    // 2. Pre-launch restore (handles fresh reinstalls & new cracks safely)
    if let Some(ref dir) = save_dir {
        match vault::restore_latest_save(&game.app_id, dir)? {
            vault::RestoreOutcome::Restored => {
                println!("[RespawnVault] Restored latest save into {:?}", dir);
            }
            vault::RestoreOutcome::LocalNewerBackedUp => {
                println!(
                    "[RespawnVault] Local save in {:?} is newer than Vault; backed up local save instead of overwriting.",
                    dir
                );
            }
            vault::RestoreOutcome::UpToDate | vault::RestoreOutcome::NoSnapshot => {}
        }
    }

    // 3. Launch the game executable
    println!("[RespawnVault] Launching: {}", game.exe_path);
    let mut child = Command::new(&game.exe_path)
        .current_dir(install_dir)
        .spawn()
        .map_err(|e| format!("Failed to launch game: {}", e))?;

    let initial_pid = Pid::from_u32(child.id());
    let _ = db::update_last_played(&game.app_id);

    // Wait for the entire process tree & any launcher-restarted game process to exit
    wait_for_game_exit(&mut child, initial_pid, install_dir)?;
    println!("[RespawnVault] Game closed: {}", game.name);

    // 4. Post-exit backup
    if let Some(ref dir) = save_dir {
        match vault::backup_save(&game.app_id, dir)? {
            Some(zip_path) => {
                println!("[RespawnVault] Backed up save to {}", zip_path);
                return Ok(format!("Session ended. Save backed up for {}.", game.name));
            }
            None => {
                return Ok(format!(
                    "Session ended. No save changes detected for {}.",
                    game.name
                ));
            }
        }
    }

    Ok(format!(
        "Session ended for {} (no save folder configured yet).",
        game.name
    ))
}

/// Polls running processes until both:
/// - The spawned process tree (children & grandchildren) has exited, AND
/// - No executable inside `install_dir` is still running (catches Epic/EA/Ubisoft handoffs).
fn wait_for_game_exit(
    child: &mut std::process::Child,
    initial_pid: Pid,
    install_dir: &Path,
) -> Result<(), String> {
    let mut sys = System::new().map_err(|e| format!("Process monitor error: {:?}", e))?;
    let mut tracked_pids: HashSet<Pid> = HashSet::new();
    tracked_pids.insert(initial_pid);

    let install_dir_lower = install_dir
        .to_string_lossy()
        .to_lowercase()
        .trim_end_matches('\\')
        .to_string();

    let poll_interval = Duration::from_millis(1500);
    let session_start = Instant::now();
    let mut empty_ticks: u32 = 0;

    loop {
        // Reap the initial child handle if it has exited (non-blocking)
        let _ = child.try_wait();

        sys.refresh_processes(ProcessesToUpdate::All, true);

        // Expand tracked PIDs to include any children/grandchildren or processes inside install_dir
        let mut added_new = true;
        while added_new {
            added_new = false;
            for (&pid, process) in sys.processes() {
                if tracked_pids.contains(&pid) {
                    continue;
                }

                let is_child = process
                    .parent()
                    .map(|p| tracked_pids.contains(&p))
                    .unwrap_or(false);

                let is_in_install_dir = process
                    .exe()
                    .and_then(|p| p.to_str())
                    .map(|exe_str| exe_str.to_lowercase().starts_with(&install_dir_lower))
                    .unwrap_or(false);

                if is_child || is_in_install_dir {
                    tracked_pids.insert(pid);
                    added_new = true;
                }
            }
        }

        // Check if at least one tracked process is still alive
        let any_alive = tracked_pids.iter().any(|pid| sys.process(*pid).is_some());

        if any_alive {
            empty_ticks = 0;
        } else {
            empty_ticks += 1;

            // During the first 20s, allow a 15s grace window (10 ticks) for Epic/EA handoffs.
            // After 20s of gameplay, exit within 3s (2 ticks) once the game closes.
            let required_empty_ticks = if session_start.elapsed() < Duration::from_secs(20) {
                10
            } else {
                2
            };

            if empty_ticks >= required_empty_ticks {
                break;
            }
        }

        thread::sleep(poll_interval);
    }

    Ok(())
}