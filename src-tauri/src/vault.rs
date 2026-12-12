use crate::{config, db};
use chrono::{DateTime, Duration, Local, NaiveDateTime};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestoreOutcome {
    NoSnapshot,
    UpToDate,
    Restored,
    LocalNewerBackedUp,
}

#[derive(Debug, Clone, Serialize)]
pub struct DetectedLegacyIds {
    pub steam_id: Option<String>,
    pub uplay_id: Option<String>,
}

/// Extracts a legacy SteamID64 / AccountId or UplayID from either a crack config file
/// (e.g. `codex.ini`, `rune.ini`, `cpy.ini`, `force_steamid.txt`) or an old save folder.
pub fn extract_ids_from_path(path: &Path) -> DetectedLegacyIds {
    if path.is_file() {
        let (steam_id, uplay_id) = parse_ids_from_file(path);
        return DetectedLegacyIds { steam_id, uplay_id };
    }

    if path.is_dir() {
        let (mut steam_id, mut uplay_id) = detect_ids_in_folder(path);

        if steam_id.is_none() || uplay_id.is_none() {
            for entry in WalkDir::new(path)
                .max_depth(2)
                .into_iter()
                .filter_map(Result::ok)
            {
                let p = entry.path();
                if !p.is_file() {
                    continue;
                }
                let ext = p
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.to_ascii_lowercase())
                    .unwrap_or_default();
                if ext == "ini" || ext == "txt" {
                    let (fs_id, fu_id) = parse_ids_from_file(p);
                    if steam_id.is_none() {
                        steam_id = fs_id;
                    }
                    if uplay_id.is_none() {
                        uplay_id = fu_id;
                    }
                    if steam_id.is_some() && uplay_id.is_some() {
                        break;
                    }
                }
            }
        }

        return DetectedLegacyIds { steam_id, uplay_id };
    }

    DetectedLegacyIds {
        steam_id: None,
        uplay_id: None,
    }
}

fn parse_ids_from_file(path: &Path) -> (Option<String>, Option<String>) {
    let Ok(content) = fs::read_to_string(path) else {
        return (None, None);
    };

    let trimmed_all = content.trim();
    if !trimmed_all.is_empty()
        && !trimmed_all.contains('\n')
        && trimmed_all.chars().all(|c| c.is_ascii_digit())
    {
        return (Some(trimmed_all.to_string()), None);
    }

    let mut steam_id: Option<String> = None;
    let mut uplay_id: Option<String> = None;

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim();
            if val.is_empty() {
                continue;
            }
            if steam_id.is_none()
                && matches!(
                    key.as_str(),
                    "accountid" | "steamid" | "account_steamid" | "manualsteamid" | "steamid64"
                )
                && val.chars().all(|c| c.is_ascii_digit())
            {
                steam_id = Some(val.to_string());
            } else if uplay_id.is_none()
                && matches!(key.as_str(), "uplayid" | "userid" | "profileid")
            {
                uplay_id = Some(val.to_string());
            }
        }
    }

    (steam_id, uplay_id)
}

/// Scans an imported save folder (name + up to 2 subfolder levels) for an embedded
/// SteamID64 (`7656119...`, 17 digits) or Uplay UUID (`8-4-4-4-12` hex) so pre-Respawn
/// ID-protected saves can automatically match their original ID.
pub fn detect_ids_in_folder(dir: &Path) -> (Option<String>, Option<String>) {
    let mut found_steam: Option<String> = None;
    let mut found_uplay: Option<String> = None;

    for entry in WalkDir::new(dir)
        .max_depth(2)
        .into_iter()
        .filter_map(Result::ok)
    {
        if !entry.path().is_dir() {
            continue;
        }
        let Some(name) = entry.path().file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if found_steam.is_none()
            && name.len() == 17
            && name.starts_with("7656119")
            && name.chars().all(|c| c.is_ascii_digit())
        {
            found_steam = Some(name.to_string());
        }
        if found_uplay.is_none() && is_uuid_like(name) {
            found_uplay = Some(name.to_ascii_lowercase());
        }
    }

    (found_steam, found_uplay)
}

fn is_uuid_like(s: &str) -> bool {
    let parts: Vec<&str> = s.split('-').collect();
    if parts.len() != 5 {
        return false;
    }
    let expected_lens = [8, 4, 4, 4, 12];
    parts
        .iter()
        .zip(expected_lens.iter())
        .all(|(p, &len)| p.len() == len && p.chars().all(|c| c.is_ascii_hexdigit()))
}

/// Returns true if `dir` exists and contains at least one file.
fn dir_has_files(dir: &Path) -> bool {
    if !dir.exists() {
        return false;
    }
    WalkDir::new(dir)
        .into_iter()
        .filter_map(Result::ok)
        .any(|e| e.path().is_file())
}

/// Returns the most recent file modification timestamp inside `dir` as local NaiveDateTime.
fn latest_file_mtime_local(dir: &Path) -> Option<NaiveDateTime> {
    let mut newest: Option<NaiveDateTime> = None;
    for entry in WalkDir::new(dir).into_iter().filter_map(Result::ok) {
        if !entry.path().is_file() {
            continue;
        }
        if let Ok(meta) = entry.metadata() {
            if let Ok(modified) = meta.modified() {
                let dt: DateTime<Local> = modified.into();
                let naive = dt.naive_local();
                newest = Some(match newest {
                    Some(prev) if prev >= naive => prev,
                    _ => naive,
                });
            }
        }
    }
    newest
}

/// Computes a deterministic SHA-256 hash of all files inside a save directory.
pub fn hash_directory(dir: &Path) -> Result<String, String> {
    let mut files: Vec<PathBuf> = WalkDir::new(dir)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.path().is_file())
        .map(|e| e.path().to_path_buf())
        .collect();

    files.sort();

    let mut hasher = Sha256::new();
    for file_path in files {
        let rel = file_path
            .strip_prefix(dir)
            .unwrap_or(&file_path)
            .to_string_lossy()
            .replace('\\', "/");
        hasher.update(rel.as_bytes());

        let mut f = File::open(&file_path).map_err(|e| e.to_string())?;
        io::copy(&mut f, &mut hasher).map_err(|e| e.to_string())?;
    }

    Ok(hex::encode(hasher.finalize()))
}

fn extract_zip_to_dir(zip_path: &Path, target_save_dir: &Path) -> Result<(), String> {
    fs::create_dir_all(target_save_dir).map_err(|e| e.to_string())?;

    let zip_file = File::open(zip_path).map_err(|e| e.to_string())?;
    let mut archive = ZipArchive::new(zip_file).map_err(|e| e.to_string())?;

    for i in 0..archive.len() {
        let mut file = archive.by_index(i).map_err(|e| e.to_string())?;
        let out_rel = match file.enclosed_name() {
            Some(path) => path.to_owned(),
            None => continue,
        };
        let out_path = target_save_dir.join(out_rel);

        if file.is_dir() {
            fs::create_dir_all(&out_path).map_err(|e| e.to_string())?;
        } else {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let mut out_file = File::create(&out_path).map_err(|e| e.to_string())?;
            io::copy(&mut file, &mut out_file).map_err(|e| e.to_string())?;
        }
    }

    Ok(())
}

/// Zips the game's save folder into the independent Vault if anything changed.
/// Returns Ok(Some(zip_path)) if a new snapshot was created, or Ok(None) if skipped.
pub fn backup_save(app_id: &str, save_dir: &Path) -> Result<Option<String>, String> {
    if !dir_has_files(save_dir) {
        return Ok(None);
    }

    let current_hash = hash_directory(save_dir)?;

    if let Some(latest) = db::get_latest_snapshot(app_id)? {
        if latest.save_hash == current_hash {
            return Ok(None); // No changes since last session
        }
    }

    let game_vault_dir = config::saves_dir().join(app_id);
    fs::create_dir_all(&game_vault_dir).map_err(|e| e.to_string())?;

    let timestamp = Local::now().format("%Y%m%d_%H%M%S_%3f").to_string();
    let rel_zip_path = format!("{}/{}.zip", app_id, timestamp);
    let zip_path = config::saves_dir().join(&rel_zip_path);

    let zip_file = File::create(&zip_path).map_err(|e| e.to_string())?;
    let mut writer = ZipWriter::new(zip_file);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    for entry in WalkDir::new(save_dir).into_iter().filter_map(Result::ok) {
        let path = entry.path();
        if path.is_file() {
            let rel_path = path
                .strip_prefix(save_dir)
                .map_err(|e| e.to_string())?
                .to_string_lossy()
                .replace('\\', "/");

            writer
                .start_file(rel_path, options)
                .map_err(|e| e.to_string())?;
            let mut f = File::open(path).map_err(|e| e.to_string())?;
            io::copy(&mut f, &mut writer).map_err(|e| e.to_string())?;
        }
    }

    writer.finish().map_err(|e| e.to_string())?;

    db::add_snapshot(app_id, &rel_zip_path, &current_hash)?;
    db::prune_old_snapshots(app_id, config::MAX_SNAPSHOTS_PER_GAME)?;

    Ok(Some(zip_path.to_string_lossy().to_string()))
}

/// Imports an existing save folder from anywhere on disk into the Vault and (if a target save
/// directory is known) extracts it straight into the active save folder.
/// Returns Ok(true) if restored to the active save folder, Ok(false) if vaulted only.
pub fn import_save_folder(
    app_id: &str,
    source_dir: &Path,
    target_save_dir: Option<&Path>,
) -> Result<bool, String> {
    if !dir_has_files(source_dir) {
        return Err("Selected folder contains no save files.".to_string());
    }

    // Safety net: back up any existing local saves before overwriting them
    if let Some(target) = target_save_dir {
        if dir_has_files(target) {
            let _ = backup_save(app_id, target);
        }
    }

    // Snapshot the imported folder into the Vault
    let _ = backup_save(app_id, source_dir)?;

    // Extract into the active save folder if configured
    if let Some(target) = target_save_dir {
        if let Some(latest) = db::get_latest_snapshot(app_id)? {
            let zip_path = config::resolve_snapshot_path(&latest.zip_path);
            if zip_path.exists() {
                extract_zip_to_dir(&zip_path, target)?;
                return Ok(true);
            }
        }
    }

    Ok(false)
}

/// Restores the latest Vault snapshot into the target save directory unless local files are
/// already up to date or strictly newer than the latest snapshot (in which case the newer local
/// save is backed up instead of overwritten).
pub fn restore_latest_save(app_id: &str, target_save_dir: &Path) -> Result<RestoreOutcome, String> {
    let latest = match db::get_latest_snapshot(app_id)? {
        Some(s) => s,
        None => return Ok(RestoreOutcome::NoSnapshot),
    };

    let zip_path = config::resolve_snapshot_path(&latest.zip_path);
    if !zip_path.exists() {
        return Ok(RestoreOutcome::NoSnapshot);
    }

    if dir_has_files(target_save_dir) {
        // 1. Skip restore if local save folder already matches the latest snapshot
        if let Ok(local_hash) = hash_directory(target_save_dir) {
            if local_hash == latest.save_hash {
                return Ok(RestoreOutcome::UpToDate);
            }
        }

        // 2. Protect newer local saves (e.g. played outside Respawn) from being overwritten
        if let (Ok(snapshot_dt), Some(local_dt)) = (
            NaiveDateTime::parse_from_str(&latest.created_at, "%Y-%m-%dT%H:%M:%S"),
            latest_file_mtime_local(target_save_dir),
        ) {
            if local_dt > snapshot_dt + Duration::seconds(2) {
                let _ = backup_save(app_id, target_save_dir)?;
                return Ok(RestoreOutcome::LocalNewerBackedUp);
            }
        }
    }

    extract_zip_to_dir(&zip_path, target_save_dir)?;
    Ok(RestoreOutcome::Restored)
}