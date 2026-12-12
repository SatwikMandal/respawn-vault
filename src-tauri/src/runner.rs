use crate::{config, db, detector, patcher, tracker, vault};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant, SystemTime};
use sysinfo::{Pid, ProcessesToUpdate, System};

/// Full launch lifecycle:
/// 1. Patch crack SteamID/UplayID (honoring any per-game override for pre-Respawn saves)
/// 2. Restore latest Vault save if missing/outdated (without clobbering newer local saves)
/// 3. Launch the game and watch the full process tree + install directory
/// 4. Auto-discover save folder on exit if missing/unused, then backup into the Vault
pub fn launch_and_sync(app_id: &str) -> Result<String, String> {
    let game = db::get_game(app_id)?
        .ok_or_else(|| format!("Game '{}' not found in library.", app_id))?;

    let base_settings = config::load_or_create_settings()?;
    let effective_settings = patcher::effective_settings_for_game(
        &base_settings,
        game.override_steam_id.as_deref(),
        game.override_uplay_id.as_deref(),
    );
    let install_dir = Path::new(&game.install_dir);

    // 1. Ensure universal (or per-game override) ID is patched before launch
    if let Ok(msg) = patcher::patch_steam_id(install_dir, &game.emulator_type, &effective_settings) {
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

    // Record session start right before launch for runtime save-folder discovery
    let session_start = SystemTime::now()
        .checked_sub(Duration::from_secs(2))
        .unwrap_or(SystemTime::UNIX_EPOCH);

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

    // 4. Post-exit runtime save discovery (if no save folder was set or expected folder was never created)
    let mut active_save_dir = save_dir;
    let mut auto_detected = false;

    let needs_discovery = match active_save_dir {
        None => true,
        Some(ref dir) => !dir.exists(),
    };

    if needs_discovery {
        if let Some(found_dir) =
            tracker::discover_save_folder(&game.name, &game.app_id, install_dir, session_start)
        {
            let found_str = found_dir.to_string_lossy().to_string();
            println!(
                "[RespawnVault] Runtime tracker discovered save folder: {}",
                found_str
            );
            let _ = db::update_game_meta(
                &game.app_id,
                &game.name,
                Some(found_str),
                game.override_steam_id.clone(),
                game.override_uplay_id.clone(),
            );
            active_save_dir = Some(found_dir);
            auto_detected = true;
        }
    }

    // 5. Post-exit backup
    if let Some(ref dir) = active_save_dir {
        match vault::backup_save(&game.app_id, dir)? {
            Some(zip_path) => {
                println!("[RespawnVault] Backed up save to {}", zip_path);
                if auto_detected {
                    return Ok(format!(
                        "Session ended. Auto-detected save folder and backed up saves for {}.",
                        game.name
                    ));
                }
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