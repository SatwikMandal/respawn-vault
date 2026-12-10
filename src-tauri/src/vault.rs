use crate::{config, db};
use chrono::Local;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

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
    if !save_dir.exists() {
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

    let timestamp = Local::now().format("%Y%m%d_%H%M%S").to_string();
    let zip_path = game_vault_dir.join(format!("{}.zip", timestamp));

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

    let zip_path_str = zip_path.to_string_lossy().to_string();
    db::add_snapshot(app_id, &zip_path_str, &current_hash)?;
    db::prune_old_snapshots(app_id, config::MAX_SNAPSHOTS_PER_GAME)?;

    Ok(Some(zip_path_str))
}

/// Restores the latest Vault snapshot into the target emulator's save directory.
/// Returns Ok(true) if restored, Ok(false) if no snapshot exists or already up to date.
pub fn restore_latest_save(app_id: &str, target_save_dir: &Path) -> Result<bool, String> {
    let latest = match db::get_latest_snapshot(app_id)? {
        Some(s) => s,
        None => return Ok(false),
    };

    let zip_path = Path::new(&latest.zip_path);
    if !zip_path.exists() {
        return Ok(false);
    }

    // Skip restore if local save folder already matches the latest snapshot
    if target_save_dir.exists() {
        if let Ok(local_hash) = hash_directory(target_save_dir) {
            if local_hash == latest.save_hash {
                return Ok(false);
            }
        }
    }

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

    Ok(true)
}