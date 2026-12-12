use crate::{config, db};
use chrono::{DateTime, Duration, Local, NaiveDateTime};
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

/// Imports an existing save folder into the Vault (backing up current local saves first as a
/// safety net) and extracts it into `target_save_dir` if configured.
pub fn import_save_folder(
    app_id: &str,
    source_dir: &Path,
    target_save_dir: Option<&Path>,
) -> Result<bool, String> {
    if !dir_has_files(source_dir) {
        return Err("Selected folder contains no save files.".to_string());
    }

    if let Some(target) = target_save_dir {
        if dir_has_files(target) {
            let _ = backup_save(app_id, target);
        }
    }

    let _ = backup_save(app_id, source_dir)?;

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