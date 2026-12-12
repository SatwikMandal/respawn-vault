use crate::config;
use chrono::Local;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::fs;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Game {
    pub app_id: String,
    pub name: String,
    pub exe_path: String,
    pub install_dir: String,
    pub emulator_type: String,
    pub custom_save_path: Option<String>,
    pub last_played: Option<String>,
    pub override_steam_id: Option<String>,
    pub override_uplay_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub id: i64,
    pub app_id: String,
    pub zip_path: String,
    pub save_hash: String,
    pub created_at: String,
}

fn get_conn() -> Result<Connection, String> {
    config::ensure_directories()?;
    Connection::open(config::db_path()).map_err(|e| e.to_string())
}

pub fn init_db() -> Result<(), String> {
    let conn = get_conn()?;
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS games (
            app_id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            exe_path TEXT NOT NULL,
            install_dir TEXT NOT NULL,
            emulator_type TEXT NOT NULL,
            custom_save_path TEXT,
            last_played TEXT,
            override_steam_id TEXT,
            override_uplay_id TEXT
        );
        CREATE TABLE IF NOT EXISTS snapshots (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            app_id TEXT NOT NULL,
            zip_path TEXT NOT NULL,
            save_hash TEXT NOT NULL,
            created_at TEXT NOT NULL
        );
        ",
    )
    .map_err(|e| e.to_string())?;

    // Safe migration for existing databases created before per-game ID overrides
    let _ = conn.execute("ALTER TABLE games ADD COLUMN override_steam_id TEXT", []);
    let _ = conn.execute("ALTER TABLE games ADD COLUMN override_uplay_id TEXT", []);

    Ok(())
}

pub fn upsert_game(game: &Game) -> Result<(), String> {
    let conn = get_conn()?;
    conn.execute(
        "
        INSERT INTO games (
            app_id, name, exe_path, install_dir, emulator_type, custom_save_path,
            override_steam_id, override_uplay_id
        )
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
        ON CONFLICT(app_id) DO UPDATE SET
            name = excluded.name,
            exe_path = excluded.exe_path,
            install_dir = excluded.install_dir,
            emulator_type = excluded.emulator_type,
            custom_save_path = excluded.custom_save_path,
            override_steam_id = COALESCE(excluded.override_steam_id, games.override_steam_id),
            override_uplay_id = COALESCE(excluded.override_uplay_id, games.override_uplay_id)
        ",
        params![
            game.app_id,
            game.name,
            game.exe_path,
            game.install_dir,
            game.emulator_type,
            game.custom_save_path,
            game.override_steam_id,
            game.override_uplay_id
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn list_games() -> Result<Vec<Game>, String> {
    let conn = get_conn()?;
    let mut stmt = conn
        .prepare(
            "SELECT app_id, name, exe_path, install_dir, emulator_type, custom_save_path,
                    last_played, override_steam_id, override_uplay_id
             FROM games ORDER BY name ASC",
        )
        .map_err(|e| e.to_string())?;

    let rows = stmt
        .query_map([], |row| {
            Ok(Game {
                app_id: row.get(0)?,
                name: row.get(1)?,
                exe_path: row.get(2)?,
                install_dir: row.get(3)?,
                emulator_type: row.get(4)?,
                custom_save_path: row.get(5)?,
                last_played: row.get(6)?,
                override_steam_id: row.get(7)?,
                override_uplay_id: row.get(8)?,
            })
        })
        .map_err(|e| e.to_string())?;

    let mut games = Vec::new();
    for g in rows {
        games.push(g.map_err(|e| e.to_string())?);
    }
    Ok(games)
}

pub fn add_snapshot(app_id: &str, zip_path: &str, save_hash: &str) -> Result<(), String> {
    let conn = get_conn()?;
    let now = Local::now().format("%Y-%m-%dT%H:%M:%S").to_string();
    conn.execute(
        "INSERT INTO snapshots (app_id, zip_path, save_hash, created_at) VALUES (?1, ?2, ?3, ?4)",
        params![app_id, zip_path, save_hash, now],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn prune_old_snapshots(app_id: &str, keep: usize) -> Result<(), String> {
    let conn = get_conn()?;
    let mut stmt = conn
        .prepare("SELECT id, zip_path FROM snapshots WHERE app_id = ?1 ORDER BY id DESC")
        .map_err(|e| e.to_string())?;

    let rows: Vec<(i64, String)> = stmt
        .query_map(params![app_id], |row| Ok((row.get(0)?, row.get(1)?)))
        .map_err(|e| e.to_string())?
        .filter_map(Result::ok)
        .collect();

    for (id, zip_path) in rows.into_iter().skip(keep) {
        let resolved = config::resolve_snapshot_path(&zip_path);
        if resolved.exists() {
            let _ = fs::remove_file(&resolved);
        }
        conn.execute("DELETE FROM snapshots WHERE id = ?1", params![id])
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn get_game(app_id: &str) -> Result<Option<Game>, String> {
    let conn = get_conn()?;
    let mut stmt = conn
        .prepare(
            "SELECT app_id, name, exe_path, install_dir, emulator_type, custom_save_path,
                    last_played, override_steam_id, override_uplay_id
             FROM games WHERE app_id = ?1",
        )
        .map_err(|e| e.to_string())?;

    let mut rows = stmt
        .query_map(params![app_id], |row| {
            Ok(Game {
                app_id: row.get(0)?,
                name: row.get(1)?,
                exe_path: row.get(2)?,
                install_dir: row.get(3)?,
                emulator_type: row.get(4)?,
                custom_save_path: row.get(5)?,
                last_played: row.get(6)?,
                override_steam_id: row.get(7)?,
                override_uplay_id: row.get(8)?,
            })
        })
        .map_err(|e| e.to_string())?;

    match rows.next() {
        Some(Ok(game)) => Ok(Some(game)),
        Some(Err(e)) => Err(e.to_string()),
        None => Ok(None),
    }
}

pub fn update_last_played(app_id: &str) -> Result<(), String> {
    let conn = get_conn()?;
    let now = Local::now().format("%Y-%m-%dT%H:%M:%S").to_string();
    conn.execute(
        "UPDATE games SET last_played = ?1 WHERE app_id = ?2",
        params![now, app_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn get_latest_snapshot(app_id: &str) -> Result<Option<Snapshot>, String> {
    let conn = get_conn()?;
    let mut stmt = conn
        .prepare(
            "SELECT id, app_id, zip_path, save_hash, created_at
             FROM snapshots WHERE app_id = ?1 ORDER BY id DESC LIMIT 1",
        )
        .map_err(|e| e.to_string())?;

    let mut rows = stmt
        .query_map(params![app_id], |row| {
            Ok(Snapshot {
                id: row.get(0)?,
                app_id: row.get(1)?,
                zip_path: row.get(2)?,
                save_hash: row.get(3)?,
                created_at: row.get(4)?,
            })
        })
        .map_err(|e| e.to_string())?;

    match rows.next() {
        Some(Ok(snap)) => Ok(Some(snap)),
        Some(Err(e)) => Err(e.to_string()),
        None => Ok(None),
    }
}

pub fn delete_game(app_id: &str) -> Result<(), String> {
    let conn = get_conn()?;
    conn.execute("PRAGMA foreign_keys = OFF;", [])
        .map_err(|e| e.to_string())?;
    conn.execute("DELETE FROM games WHERE app_id = ?1", params![app_id])
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn update_game_meta(
    app_id: &str,
    name: &str,
    custom_save_path: Option<String>,
    override_steam_id: Option<String>,
    override_uplay_id: Option<String>,
) -> Result<(), String> {
    let conn = get_conn()?;
    conn.execute(
        "UPDATE games SET name = ?1, custom_save_path = ?2, override_steam_id = ?3, override_uplay_id = ?4 WHERE app_id = ?5",
        params![name, custom_save_path, override_steam_id, override_uplay_id, app_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}