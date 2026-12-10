use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use walkdir::WalkDir;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetectionResult {
    pub app_id: String,
    pub emulator_type: String,
    pub detected_save_path: Option<String>,
}

/// Walks up from exe.parent() skipping common binary subfolders (bin, retail, win64, etc.)
/// so "Guardians of the Galaxy\bin\retail\gotg.exe" resolves to "Guardians of the Galaxy".
pub fn resolve_game_root(exe_path: &Path) -> PathBuf {
    const IGNORED: &[&str] = &[
        "bin", "binaries", "win64", "win32", "x64", "x86", "retail",
        "shipping", "release", "game", "exe", "launcher", "system",
    ];

    let mut current = exe_path.parent().unwrap_or(exe_path);
    for _ in 0..4 {
        let name = current
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_lowercase();
        if IGNORED.contains(&name.as_str()) {
            if let Some(parent) = current.parent() {
                current = parent;
                continue;
            }
        }
        break;
    }
    current.to_path_buf()
}

/// Scans the game's installation directory (up to 4 levels deep) to detect
/// the launcher/emulator type, universal ID, and save folder.
pub fn detect_game(install_dir: &Path) -> DetectionResult {
    let mut app_id: Option<String> = None;
    let mut emulator_type = "Standard".to_string();

    let folder_name = install_dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("unknown_game");

    for entry in WalkDir::new(install_dir)
        .max_depth(4)
        .into_iter()
        .filter_map(Result::ok)
    {
        let path = entry.path();
        let file_name = match path.file_name().and_then(|n| n.to_str()) {
            Some(name) => name.to_lowercase(),
            None => continue,
        };

        // --- Steam Emulators ---
        if file_name == "steam_settings" && path.is_dir() {
            emulator_type = "Goldberg".to_string();
            if let Some(id) = read_trimmed_id(&path.join("steam_appid.txt")) {
                app_id = Some(id);
            }
        } else if file_name == "rune.ini" {
            emulator_type = "RUNE".to_string();
            if let Some(id) = extract_ini_value(path, "appid") {
                app_id = Some(id);
            }
        } else if file_name == "codex.ini" || file_name == "steam_emu.ini" {
            if emulator_type == "Standard" {
                emulator_type = if file_name == "codex.ini" {
                    "CODEX".to_string()
                } else {
                    "SteamEmu".to_string()
                };
            }
            if let Some(id) = extract_ini_value(path, "appid") {
                app_id = Some(id);
            }
        } else if file_name == "empress.ini" || file_name == "emp.dll" {
            emulator_type = "EMPRESS".to_string();
            if file_name == "empress.ini" {
                if let Some(id) = extract_ini_value(path, "appid") {
                    app_id = Some(id);
                }
            }
        } else if file_name == "flt.ini" {
            emulator_type = "FLT".to_string();
            if let Some(id) = extract_ini_value(path, "appid") {
                app_id = Some(id);
            }
        }
        // --- Epic Games / Nemirtingas Emulator ---
        else if file_name == "nepice_settings" && path.is_dir() {
            emulator_type = "Epic (Nemirtingas)".to_string();
        } else if file_name.starts_with("eossdk-") && emulator_type == "Standard" {
            emulator_type = "Epic Games".to_string();
        }
        // --- EA / Origin & CPY Cracks ---
        else if file_name == "cpy.ini" {
            emulator_type = "CPY".to_string();
            if let Some(id) = extract_ini_value(path, "appid") {
                app_id = Some(id);
            }
        } else if (file_name == "eaapp.dll" || file_name == "origin.dll" || file_name.contains("activation64.dll"))
            && emulator_type == "Standard"
        {
            emulator_type = "EA / Origin".to_string();
        }
        // --- GOG ---
        else if file_name.starts_with("goggame-") && file_name.ends_with(".info") {
            emulator_type = "GOG".to_string();
        }
        // --- Ubisoft ---
        else if (file_name.starts_with("uplay_r1") || file_name.starts_with("uplay_r2"))
            && emulator_type == "Standard"
        {
            emulator_type = "Ubisoft".to_string();
        }
        // --- Generic Steam AppID fallback ---
        else if file_name == "steam_appid.txt" && app_id.is_none() {
            if let Some(id) = read_trimmed_id(path) {
                app_id = Some(id);
            }
        }
    }

    let final_app_id = app_id.unwrap_or_else(|| {
        format!(
            "custom_{}",
            folder_name
                .to_lowercase()
                .replace(|c: char| !c.is_alphanumeric(), "_")
        )
    });

    // 1. Existing emulator-specific save folder on disk
    let mut detected_save_path = resolve_emulator_save_path(&emulator_type, &final_app_id)
        .filter(|p| p.exists());

    // 2. Fallback: smart scan Documents, OneDrive\Documents, Saved Games, AppData
    if detected_save_path.is_none() {
        detected_save_path = find_common_save_folder(folder_name);
    }

    // 3. Fallback for fresh installs: expected emulator save path even if not created yet
    if detected_save_path.is_none() {
        detected_save_path = resolve_emulator_save_path(&emulator_type, &final_app_id);
    }

    DetectionResult {
        app_id: final_app_id,
        emulator_type,
        detected_save_path: detected_save_path.map(|p| p.to_string_lossy().to_string()),
    }
}

/// Maps an emulator type + AppID to its standard Windows save directory.
pub fn resolve_emulator_save_path(emulator_type: &str, app_id: &str) -> Option<PathBuf> {
    if app_id.starts_with("custom_") {
        return None;
    }

    let roaming = dirs::config_dir()?; // %APPDATA%
    let docs = dirs::document_dir()?;  // %USERPROFILE%\Documents
    let public_docs = PathBuf::from(r"C:\Users\Public\Documents");

    match emulator_type {
        "Goldberg" => Some(roaming.join("Goldberg SteamEmu Saves").join(app_id)),
        "RUNE" => Some(public_docs.join("Steam").join("RUNE").join(app_id)),
        "CODEX" | "SteamEmu" => Some(public_docs.join("Steam").join("CODEX").join(app_id)),
        "EMPRESS" => Some(roaming.join("EMPRESS").join(app_id)),
        "FLT" => Some(roaming.join("FLT").join(app_id)),
        "CPY" => Some(docs.join("CPY_SAVES").join("CPY").join(app_id)),
        "Epic (Nemirtingas)" => Some(roaming.join("NemirtingasEpicEmu").join(app_id)),
        _ => None,
    }
}

/// Returns true if `path` matches the default save directory for `emulator_type` + `app_id`.
pub fn is_emulator_save_path(path: &str, emulator_type: &str, app_id: &str) -> bool {
    let Some(expected) = resolve_emulator_save_path(emulator_type, app_id) else {
        return false;
    };
    normalize_path_str(path) == normalize_path_str(&expected.to_string_lossy())
}

/// Returns true if `dir` exists and contains at least one file.
pub fn dir_has_files(dir: &Path) -> bool {
    newest_file_mtime(dir).is_some()
}

/// Scans all known emulator save directories for leftover saves matching `app_id`
/// from a different crack/emulator, returning the most recently modified match.
pub fn find_legacy_emulator_saves(app_id: &str, current_emulator: &str) -> Option<(String, PathBuf)> {
    if app_id.starts_with("custom_") {
        return None;
    }

    let roaming = dirs::config_dir();
    let docs = dirs::document_dir();
    let public_docs = PathBuf::from(r"C:\Users\Public\Documents");

    let mut candidates: Vec<(&str, PathBuf)> = vec![
        ("RUNE", public_docs.join("Steam").join("RUNE").join(app_id)),
        ("CODEX", public_docs.join("Steam").join("CODEX").join(app_id)),
        ("OnlineFix", public_docs.join("OnlineFix").join(app_id)),
    ];

    if let Some(ref r) = roaming {
        candidates.push(("Goldberg", r.join("Goldberg SteamEmu Saves").join(app_id)));
        candidates.push(("Goldberg (GSE)", r.join("GSE Saves").join(app_id)));
        candidates.push(("EMPRESS", r.join("EMPRESS").join(app_id)));
        candidates.push(("FLT", r.join("FLT").join(app_id)));
        candidates.push(("Epic (Nemirtingas)", r.join("NemirtingasEpicEmu").join(app_id)));
    }

    if let Some(ref d) = docs {
        candidates.push(("CPY", d.join("CPY_SAVES").join("CPY").join(app_id)));
    }

    let current_path = resolve_emulator_save_path(current_emulator, app_id)
        .map(|p| normalize_path_str(&p.to_string_lossy()));

    let mut best: Option<(SystemTime, String, PathBuf)> = None;

    for (emu_name, path) in candidates {
        if let Some(ref cur) = current_path {
            if normalize_path_str(&path.to_string_lossy()) == *cur {
                continue;
            }
        }

        if let Some(mtime) = newest_file_mtime(&path) {
            let is_newer = best.as_ref().map(|(prev, _, _)| mtime > *prev).unwrap_or(true);
            if is_newer {
                best = Some((mtime, emu_name.to_string(), path));
            }
        }
    }

    best.map(|(_, emu, path)| (emu, path))
}

fn newest_file_mtime(dir: &Path) -> Option<SystemTime> {
    if !dir.exists() {
        return None;
    }
    let mut newest: Option<SystemTime> = None;
    for entry in WalkDir::new(dir).into_iter().filter_map(Result::ok) {
        if !entry.path().is_file() {
            continue;
        }
        if let Ok(meta) = entry.metadata() {
            if let Ok(modified) = meta.modified() {
                newest = Some(match newest {
                    Some(prev) if prev >= modified => prev,
                    _ => modified,
                });
            }
        }
    }
    newest
}

fn normalize_path_str(p: &str) -> String {
    p.trim()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

/// Searches standard Windows save directories for a folder matching the game's name.
fn find_common_save_folder(game_name: &str) -> Option<PathBuf> {
    let docs = dirs::document_dir();
    let home = dirs::home_dir();
    let local = dirs::data_local_dir();
    let roaming = dirs::config_dir();

    let mut search_roots: Vec<PathBuf> = Vec::new();
    if let Some(d) = docs {
        search_roots.push(d.clone());
        search_roots.push(d.join("My Games"));
    }
    if let Some(h) = home {
        // Check both local Documents and OneDrive\Documents explicitly
        search_roots.push(h.join("Documents"));
        search_roots.push(h.join("Documents").join("My Games"));
        search_roots.push(h.join("OneDrive").join("Documents"));
        search_roots.push(h.join("OneDrive").join("Documents").join("My Games"));
        search_roots.push(h.join("Saved Games"));
    }
    if let Some(l) = local {
        search_roots.push(l);
    }
    if let Some(r) = roaming {
        search_roots.push(r.clone());
        let epic_root = r.join("Epic");
        if epic_root.exists() {
            if let Ok(publishers) = fs::read_dir(&epic_root) {
                for pub_dir in publishers.filter_map(Result::ok) {
                    if pub_dir.path().is_dir() {
                        search_roots.push(pub_dir.path());
                    }
                }
            }
        }
    }

    let target_norm = normalize_name(game_name);

    for root in search_roots {
        if !root.exists() {
            continue;
        }
        if let Ok(entries) = fs::read_dir(&root) {
            for entry in entries.filter_map(Result::ok) {
                let path = entry.path();
                if !path.is_dir() {
                    continue;
                }
                if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                    let candidate_norm = normalize_name(name);
                    if candidate_norm.len() < 4 {
                        continue;
                    }
                    // Matches exact name OR repack names like "battlefield1fitgirl" containing "battlefield1"
                    if candidate_norm == target_norm
                        || target_norm.contains(&candidate_norm)
                        || (target_norm.len() >= 6 && candidate_norm.contains(&target_norm))
                    {
                        let settings_sub = path.join("settings");
                        if settings_sub.is_dir() {
                            return Some(settings_sub);
                        }
                        return Some(path);
                    }
                }
            }
        }
    }

    None
}

fn normalize_name(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn read_trimmed_id(path: &Path) -> Option<String> {
    let content = fs::read_to_string(path).ok()?;
    let trimmed = content.trim();
    if !trimmed.is_empty() && trimmed.chars().all(|c| c.is_ascii_digit()) {
        Some(trimmed.to_string())
    } else {
        None
    }
}

fn extract_ini_value(path: &Path, key_lower: &str) -> Option<String> {
    let content = fs::read_to_string(path).ok()?;
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            if k.trim().to_lowercase() == key_lower {
                let val = v.trim();
                if !val.is_empty() {
                    return Some(val.to_string());
                }
            }
        }
    }
    None
}