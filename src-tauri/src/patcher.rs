use crate::config::AppSettings;
use std::fs;
use std::path::Path;
use walkdir::WalkDir;

const STEAM_ID_64_BASE: u64 = 76561197960265728;

/// Builds the effective identity settings for a specific game, applying any per-game
/// SteamID64 / AccountId or UplayID override (useful for pre-Respawn encrypted saves).
pub fn effective_settings_for_game(
    base: &AppSettings,
    override_steam_id: Option<&str>,
    override_uplay_id: Option<&str>,
) -> AppSettings {
    let mut effective = base.clone();

    if let Some(raw) = override_steam_id.map(str::trim).filter(|s| !s.is_empty()) {
        if let Ok(num) = raw.parse::<u64>() {
            if num >= STEAM_ID_64_BASE {
                effective.steam_id_64 = num.to_string();
                effective.account_id = (num - STEAM_ID_64_BASE).to_string();
            } else {
                effective.account_id = num.to_string();
                effective.steam_id_64 = (STEAM_ID_64_BASE + num).to_string();
            }
        }
    }

    if let Some(raw_uplay) = override_uplay_id.map(str::trim).filter(|s| !s.is_empty()) {
        effective.uplay_id = raw_uplay.to_string();
    }

    effective
}

/// Forces the launcher's universal SteamID64 / AccountId / UplayID into the crack's config file
/// so saves remain compatible across different repacks, cracks, and emulators.
pub fn patch_steam_id(
    install_dir: &Path,
    emulator_type: &str,
    settings: &AppSettings,
) -> Result<String, String> {
    match emulator_type {
        "Goldberg" => patch_goldberg(install_dir, settings),
        "RUNE" => patch_ini_keys(
            install_dir,
            &["rune.ini"],
            &[("accountid", &settings.account_id)],
            true,
        ),
        "CODEX" => patch_ini_keys(
            install_dir,
            &["codex.ini"],
            &[("accountid", &settings.account_id)],
            true,
        ),
        "SteamEmu" => patch_ini_keys(
            install_dir,
            &["steam_emu.ini", "smartsteamemu.ini", "hlm.ini", "valve.ini"],
            &[
                ("accountid", &settings.account_id),
                ("manualsteamid", &settings.steam_id_64),
            ],
            true,
        ),
        "EMPRESS" => patch_ini_keys(
            install_dir,
            &["empress.ini"],
            &[("accountid", &settings.account_id)],
            false,
        ),
        "FLT" => patch_ini_keys(
            install_dir,
            &["flt.ini"],
            &[("accountid", &settings.account_id)],
            false,
        ),
        "CPY" => patch_ini_keys(
            install_dir,
            &["cpy.ini"],
            &[
                ("uplayid", &settings.uplay_id),
                ("accountid", &settings.account_id),
            ],
            false,
        ),
        "Ubisoft" => patch_ini_keys(
            install_dir,
            &[
                "uplay_r1_loader.ini",
                "uplay_r2.ini",
                "orbit_api.ini",
                "codex.ini",
                "cpy.ini",
                "ali213.ini",
                "3dmgame.ini",
            ],
            &[
                ("uplayid", &settings.uplay_id),
                ("userid", &settings.uplay_id),
                ("profileid", &settings.uplay_id),
            ],
            false,
        ),
        _ => Ok("No ID patch needed for this emulator.".to_string()),
    }
}

fn patch_goldberg(install_dir: &Path, settings: &AppSettings) -> Result<String, String> {
    for entry in WalkDir::new(install_dir)
        .max_depth(4)
        .into_iter()
        .filter_map(Result::ok)
    {
        if entry.path().is_dir()
            && entry
                .path()
                .file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.eq_ignore_ascii_case("steam_settings"))
                .unwrap_or(false)
        {
            let force_id_path = entry.path().join("force_steamid.txt");
            fs::write(&force_id_path, &settings.steam_id_64).map_err(|e| e.to_string())?;

            // Also support newer Goldberg (GSE) configs.user.ini if present
            let gse_user_ini = entry.path().join("configs.user.ini");
            if gse_user_ini.is_file() {
                let _ = update_ini_file(
                    &gse_user_ini,
                    &[("account_steamid", &settings.steam_id_64)],
                    false,
                );
            }

            return Ok(format!(
                "Patched Goldberg SteamID -> {}",
                settings.steam_id_64
            ));
        }
    }
    Ok("Goldberg steam_settings folder not found.".to_string())
}

fn patch_ini_keys(
    install_dir: &Path,
    target_filenames: &[&str],
    key_values: &[(&str, &str)],
    append_first_if_missing: bool,
) -> Result<String, String> {
    for entry in WalkDir::new(install_dir)
        .max_depth(4)
        .into_iter()
        .filter_map(Result::ok)
    {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if target_filenames
            .iter()
            .any(|t| fname.eq_ignore_ascii_case(t))
        {
            if update_ini_file(path, key_values, append_first_if_missing)? {
                return Ok(format!("Patched {} with universal identity.", fname));
            }
        }
    }
    Ok("No matching emulator INI found to patch.".to_string())
}

fn update_ini_file(
    path: &Path,
    key_values: &[(&str, &str)],
    append_first_if_missing: bool,
) -> Result<bool, String> {
    let content = fs::read_to_string(path).map_err(|e| e.to_string())?;
    let mut updated = false;
    let mut new_lines: Vec<String> = Vec::new();

    for line in content.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('#') && !trimmed.starts_with(';') {
            if let Some((k, _)) = trimmed.split_once('=') {
                let k_trimmed = k.trim();
                if let Some((_, val)) = key_values
                    .iter()
                    .find(|(target_k, _)| k_trimmed.eq_ignore_ascii_case(target_k))
                {
                    new_lines.push(format!("{}={}", k_trimmed, val));
                    updated = true;
                    continue;
                }
            }
        }
        new_lines.push(line.to_string());
    }

    if !updated && append_first_if_missing {
        if let Some((k, val)) = key_values.first() {
            let key_label = if *k == "accountid" { "AccountId" } else { k };
            new_lines.push(format!("{}={}", key_label, val));
            updated = true;
        }
    }

    if updated {
        fs::write(path, new_lines.join("\r\n")).map_err(|e| e.to_string())?;
    }

    Ok(updated)
}