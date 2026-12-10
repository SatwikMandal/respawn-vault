use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use walkdir::WalkDir;

const MAX_SAVE_FOLDER_BYTES: u64 = 500 * 1024 * 1024; // 500 MB safety cap
const MAX_SAVE_FILE_COUNT: usize = 5000;
const MIN_CONFIDENCE_SCORE: i32 = 20;

const IGNORED_DIRS: &[&str] = &[
    "microsoft",
    "windows",
    "google",
    "mozilla",
    "bravesoftware",
    "opera software",
    "vivaldi",
    "discord",
    "spotify",
    "slack",
    "telegram desktop",
    "whatsapp",
    "code",
    "vscode",
    "jetbrains",
    "adobe",
    "nvidia",
    "nvidia corporation",
    "amd",
    "intel",
    "temp",
    "tmp",
    "cache",
    "caches",
    "code cache",
    "gpucache",
    "shadercache",
    "d3dscache",
    "dxcache",
    "glcache",
    "crashdumps",
    "crashreportclient",
    "packages",
    "connecteddevicesplatform",
    "respawnvault",
    "steam",
    "epicgameslauncher",
    "unrealengine",
    "node_modules",
    ".git",
    "pip",
    "npm",
    "npm-cache",
    "cargo",
    "rustup",
    "nuget",
    "programs",
    "squirreltemp",
    "elevateddiagnostics",
    "fontconfig",
];

const IGNORED_EXTENSIONS: &[&str] = &[
    "log", "tmp", "temp", "lock", "lck", "dmp", "mdmp", "cache", "dxvk-cache", "shader", "exe",
    "dll", "pdb", "etl", "evtx", "lnk", "msi",
];

const SAVE_EXTENSIONS: &[&str] = &[
    "sav", "save", "dat", "bin", "slot", "sl2", "ess", "fos", "json", "xml", "ini", "cfg",
    "profile", "srm", "state", "sii", "es3", "rvdata2", "rpgsave", "sol", "world", "plr", "wld",
];

const SAVE_KEYWORDS: &[&str] = &[
    "save", "saves", "savedata", "savegame", "savegames", "profile", "profiles", "slot", "remote",
    "userdata",
];

const SUBFOLDER_ROLLUP_NAMES: &[&str] = &[
    "slot", "slot0", "slot1", "slot2", "slot3", "autosave", "quicksave", "remote", "profile",
    "profiles", "save0", "save1", "save2",
];

/// Scans standard Windows save roots (and `install_dir`) for files modified at or after
/// `session_start`, then scores candidate directories to find where the game wrote its saves.
pub fn discover_save_folder(
    game_name: &str,
    app_id: &str,
    install_dir: &Path,
    session_start: SystemTime,
) -> Option<PathBuf> {
    let roots = build_scan_roots(install_dir);
    let game_tokens = extract_tokens(game_name);
    let game_norm = normalize(game_name);
    let numeric_app_id = (!app_id.starts_with("custom_")).then_some(app_id);

    // Map candidate_dir -> (best_file_score, modified_file_count)
    let mut scores: HashMap<PathBuf, (i32, usize)> = HashMap::new();

    for (root, is_install_dir, root_bonus) in &roots {
        if !root.exists() {
            continue;
        }

        let max_depth = if *is_install_dir { 4 } else { 5 };

        for entry in WalkDir::new(root)
            .max_depth(max_depth)
            .into_iter()
            .filter_entry(|e| e.depth() == 0 || !is_ignored_dir(e.path()))
            .filter_map(Result::ok)
        {
            let path = entry.path();
            if !path.is_file() || is_ignored_file(path) {
                continue;
            }

            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let Ok(modified) = meta.modified() else {
                continue;
            };

            if modified < session_start {
                continue;
            }

            let Some(raw_parent) = path.parent() else {
                continue;
            };

            // Roll up slot/profile/SteamID subfolders without climbing onto the scan root itself
            let candidate = rollup_candidate_dir(raw_parent, root);
            if same_path(&candidate, root) || same_path(&candidate, install_dir) {
                continue;
            }

            let mut file_score = *root_bonus;

            if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                if SAVE_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()) {
                    file_score += 20;
                }
            }

            let candidate_str_lower = candidate.to_string_lossy().to_ascii_lowercase();
            let candidate_norm = normalize(&candidate_str_lower);

            if let Some(id) = numeric_app_id {
                if candidate_str_lower.contains(id) {
                    file_score += 60;
                }
            }
            if game_norm.len() >= 4 && candidate_norm.contains(&game_norm) {
                file_score += 55;
            } else if game_tokens.iter().any(|t| candidate_norm.contains(t)) {
                file_score += 35;
            }

            if SAVE_KEYWORDS.iter().any(|kw| candidate_str_lower.contains(kw)) {
                file_score += 30;
            } else if *is_install_dir {
                file_score -= 35;
            }

            let entry_score = scores.entry(candidate).or_insert((0, 0));
            if file_score > entry_score.0 {
                entry_score.0 = file_score;
            }
            entry_score.1 += 1;
        }
    }

    let mut ranked: Vec<(PathBuf, i32)> = scores
        .into_iter()
        .map(|(dir, (base_score, count))| {
            let count_bonus = (count.min(10) as i32) * 2;
            (dir, base_score + count_bonus)
        })
        .filter(|(_, score)| *score >= MIN_CONFIDENCE_SCORE)
        .collect();

    ranked.sort_by(|a, b| b.1.cmp(&a.1));

    for (dir, _score) in ranked {
        if is_safe_save_folder(&dir) {
            return Some(dir);
        }
    }

    None
}

fn build_scan_roots(install_dir: &Path) -> Vec<(PathBuf, bool, i32)> {
    let mut roots = Vec::new();

    if let Some(docs) = dirs::document_dir() {
        roots.push((docs.join("My Games"), false, 15));
        roots.push((docs, false, 10));
    }
    if let Some(home) = dirs::home_dir() {
        roots.push((home.join("Saved Games"), false, 15));
        roots.push((home.join("OneDrive").join("Documents").join("My Games"), false, 15));
        roots.push((home.join("OneDrive").join("Documents"), false, 10));
        roots.push((home.join("AppData").join("LocalLow"), false, 12));
    }
    if let Some(roaming) = dirs::config_dir() {
        roots.push((roaming, false, 8));
    }
    if let Some(local) = dirs::data_local_dir() {
        roots.push((local, false, 5));
    }

    roots.push((PathBuf::from(r"C:\Users\Public\Documents"), false, 12));
    roots.push((PathBuf::from(r"C:\ProgramData"), false, 4));
    roots.push((install_dir.to_path_buf(), true, 0));

    roots
}

fn rollup_candidate_dir(dir: &Path, root: &Path) -> PathBuf {
    let mut current = dir.to_path_buf();
    if let Some(name) = current.file_name().and_then(|n| n.to_str()) {
        let lower = name.to_ascii_lowercase();
        let is_numeric_id = name.len() >= 6 && name.chars().all(|c| c.is_ascii_digit());
        let is_slot_dir = SUBFOLDER_ROLLUP_NAMES.contains(&lower.as_str())
            || lower.starts_with("slot")
            || lower.starts_with("save_");

        if is_numeric_id || is_slot_dir {
            if let Some(parent) = current.parent() {
                if !same_path(parent, root) && parent.starts_with(root) {
                    current = parent.to_path_buf();
                }
            }
        }
    }
    current
}

fn is_ignored_dir(path: &Path) -> bool {
    if !path.is_dir() {
        return false;
    }
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let lower = name.to_ascii_lowercase();

    // Exception: allow Public\Documents\Steam (used by RUNE/CODEX/OnlineFix)
    if lower == "steam" {
        let full = path.to_string_lossy().to_ascii_lowercase();
        if full.contains("public\\documents\\steam") || full.contains("public/documents/steam") {
            return false;
        }
    }

    IGNORED_DIRS.contains(&lower.as_str())
}

fn is_ignored_file(path: &Path) -> bool {
    let name_lower = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    if name_lower.contains("crash")
        || name_lower.contains("shader")
        || name_lower.contains("telemetry")
        || name_lower.contains("analytics")
        || name_lower.contains("debug")
    {
        return true;
    }

    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        if IGNORED_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()) {
            return true;
        }
    }

    false
}

fn is_safe_save_folder(dir: &Path) -> bool {
    let mut total_bytes: u64 = 0;
    let mut file_count: usize = 0;

    for entry in WalkDir::new(dir).into_iter().filter_map(Result::ok) {
        if !entry.path().is_file() {
            continue;
        }
        file_count += 1;
        if file_count > MAX_SAVE_FILE_COUNT {
            return false;
        }
        if let Ok(meta) = entry.metadata() {
            total_bytes = total_bytes.saturating_add(meta.len());
            if total_bytes > MAX_SAVE_FOLDER_BYTES {
                return false;
            }
        }
    }

    file_count > 0
}

fn normalize(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn extract_tokens(game_name: &str) -> Vec<String> {
    game_name
        .split(|c: char| !c.is_alphanumeric())
        .map(|w| w.to_ascii_lowercase())
        .filter(|w| w.len() >= 4)
        .collect()
}

fn same_path(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| {
        p.to_string_lossy()
            .trim()
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_ascii_lowercase()
    };
    norm(a) == norm(b)
}