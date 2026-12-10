use crate::config::AppSettings;
use std::fs;
use std::path::Path;
use walkdir::WalkDir;

/// Forces the launcher's universal SteamID64 into the crack's config file
/// so saves remain compatible across different repacks and emulators.
pub fn patch_steam_id(
    install_dir: &Path,
    emulator_type: &str,
    settings: &AppSettings,
) -> Result<String, String> {
    match emulator_type {
        "Goldberg" => patch_goldberg(install_dir, settings),
        "RUNE" => patch_ini_file(install_dir, "rune.ini", &settings.account_id),
        "CODEX" => patch_ini_file(install_dir, "codex.ini", &settings.account_id),
        "SteamEmu" => patch_ini_file(install_dir, "steam_emu.ini", &settings.account_id),
        _ => Ok("No SteamID patch needed for this emulator.".to_string()),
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
            return Ok(format!(
                "Patched Goldberg force_steamid.txt -> {}",
                settings.steam_id_64
            ));
        }
    }
    Ok("Goldberg steam_settings folder not found.".to_string())
}

fn patch_ini_file(
    install_dir: &Path,
    target_filename: &str,
    account_id: &str,
) -> Result<String, String> {
    for entry in WalkDir::new(install_dir)
        .max_depth(4)
        .into_iter()
        .filter_map(Result::ok)
    {
        let path = entry.path();
        if path.is_file()
            && path
                .file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.eq_ignore_ascii_case(target_filename))
                .unwrap_or(false)
        {
            let content = fs::read_to_string(path).map_err(|e| e.to_string())?;
            let mut updated = false;
            let mut new_lines: Vec<String> = Vec::new();

            for line in content.lines() {
                let lower = line.trim().to_lowercase();
                if lower.starts_with("accountid=") || lower.starts_with("accountid =") {
                    new_lines.push(format!("AccountId={}", account_id));
                    updated = true;
                } else {
                    new_lines.push(line.to_string());
                }
            }

            if !updated {
                new_lines.push(format!("AccountId={}", account_id));
            }

            fs::write(path, new_lines.join("\r\n")).map_err(|e| e.to_string())?;
            return Ok(format!("Patched {} AccountId -> {}", target_filename, account_id));
        }
    }
    Ok(format!("{} not found to patch.", target_filename))
}