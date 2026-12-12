import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import {
  FolderOpen,
  Gamepad2,
  Play,
  Plus,
  Search,
  Settings,
  Sparkles,
  Trash2,
  Pencil,
  Save,
  CheckCircle2,
  AlertCircle,
  X,
  Upload,
} from "lucide-react";
import "./App.css";

interface AppSettings {
  username: string;
  account_id: string;
  steam_id_64: string;
  uplay_id?: string;
  data_dir: string;
}

interface Game {
  app_id: string;
  name: string;
  exe_path: string;
  install_dir: string;
  emulator_type: string;
  custom_save_path: string | null;
  last_played: string | null;
}

function App() {
  const [settings, setSettings] = useState<AppSettings | null>(null);
  const [games, setGames] = useState<Game[]>([]);
  const [icons, setIcons] = useState<Record<string, string>>({});
  const [search, setSearch] = useState("");
  const [runningAppId, setRunningAppId] = useState<string | null>(null);
  const [toast, setToast] = useState<string | null>(null);

  // Modals
  const [showSettings, setShowSettings] = useState(false);
  const [editingGame, setEditingGame] = useState<Game | null>(null);
  const [editName, setEditName] = useState("");
  const [editSavePath, setEditSavePath] = useState("");

  function showToast(msg: string) {
    setToast(msg);
    setTimeout(() => setToast((prev) => (prev === msg ? null : prev)), 4000);
  }

  async function loadAll() {
    try {
      const [cfg, list] = await Promise.all([
        invoke<AppSettings>("get_settings"),
        invoke<Game[]>("get_games"),
      ]);
      setSettings(cfg);
      setGames(list);

      const iconEntries = await Promise.all(
        list.map(async (g) => {
          const b64 = await invoke<string | null>("get_exe_icon", {
            exePath: g.exe_path,
          });
          return [g.app_id, b64] as const;
        })
      );

      const iconMap: Record<string, string> = {};
      for (const [id, b64] of iconEntries) {
        if (b64) iconMap[id] = b64;
      }
      setIcons(iconMap);
    } catch (err) {
      showToast(`Error: ${err}`);
    }
  }

  useEffect(() => {
    loadAll();
  }, []);

  async function handleChooseDataFolder() {
    const selected = await open({
      directory: true,
      multiple: false,
      title: "Select Respawn Vault Data Folder",
    });
    if (typeof selected === "string") {
      try {
        const updated = await invoke<AppSettings>("set_data_dir", {
          newDir: selected,
        });
        setSettings(updated);
        await loadAll();
        showToast("Vault folder updated.");
      } catch (err) {
        showToast(`Failed: ${err}`);
      }
    }
  }

  async function handleAddGame() {
    const exePath = await open({
      multiple: false,
      title: "Select Game Executable (.exe)",
      filters: [{ name: "Executable", extensions: ["exe"] }],
    });
    if (typeof exePath !== "string") return;

    try {
      const added = await invoke<Game>("add_game", {
        exePath,
        customName: null,
        customSavePath: null,
      });
      await loadAll();
      showToast(`Added "${added.name}" (${added.emulator_type})`);
    } catch (err) {
      showToast(`Failed to add game: ${err}`);
    }
  }

  async function handleLaunchGame(game: Game) {
    setRunningAppId(game.app_id);
    showToast(`Launching ${game.name}...`);
    try {
      const msg = await invoke<string>("launch_game", { appId: game.app_id });
      showToast(msg);
      await loadAll();
    } catch (err) {
      showToast(`Launch error: ${err}`);
    } finally {
      setRunningAppId(null);
    }
  }

  async function handleBackupNow(game: Game) {
    try {
      const msg = await invoke<string>("backup_now", { appId: game.app_id });
      showToast(msg);
    } catch (err) {
      showToast(`${err}`);
    }
  }

  async function handleImportSave(game: Game) {
    const sourceDir = await open({
      directory: true,
      multiple: false,
      title: `Select Existing Save Folder for ${game.name}`,
    });
    if (typeof sourceDir !== "string") return;

    try {
      const msg = await invoke<string>("import_save", {
        appId: game.app_id,
        sourceDir,
      });
      showToast(msg);
      await loadAll();
    } catch (err) {
      showToast(`Import failed: ${err}`);
    }
  }

  async function handleDeleteGame(game: Game) {
    try {
      await invoke("delete_game", { appId: game.app_id });
      await loadAll();
      showToast(`Removed "${game.name}" from library (Vault saves kept).`);
    } catch (err) {
      showToast(`Delete failed: ${err}`);
    }
  }

  function openEditModal(game: Game) {
    setEditingGame(game);
    setEditName(game.name);
    setEditSavePath(game.custom_save_path ?? "");
  }

  async function pickEditSaveFolder() {
    const selected = await open({
      directory: true,
      multiple: false,
      title: "Select Game Save Folder",
    });
    if (typeof selected === "string") {
      setEditSavePath(selected);
    }
  }

  async function handleSaveEdit() {
    if (!editingGame) return;
    try {
      await invoke("update_game", {
        appId: editingGame.app_id,
        name: editName.trim() || editingGame.name,
        customSavePath: editSavePath.trim() ? editSavePath.trim() : null,
      });
      setEditingGame(null);
      await loadAll();
      showToast("Game updated.");
    } catch (err) {
      showToast(`Update failed: ${err}`);
    }
  }

  const filteredGames = games.filter((g) =>
    g.name.toLowerCase().includes(search.toLowerCase())
  );

  return (
    <div className="container">
      <header className="topbar">
        <div className="brand">
          <div className="brand-icon">
            <Sparkles size={20} />
          </div>
          <h1>Respawn</h1>
        </div>

        <div className="topbar-actions">
          <div className="search-box">
            <Search size={15} className="icon-muted" />
            <input
              type="text"
              placeholder="Search library..."
              value={search}
              onChange={(e) => setSearch(e.target.value)}
            />
          </div>
          <button
            className="btn-icon"
            title="Vault Settings"
            onClick={() => setShowSettings(true)}
          >
            <Settings size={18} />
          </button>
          <button className="btn-primary" onClick={handleAddGame}>
            <Plus size={17} />
            Add Game
          </button>
        </div>
      </header>

      <main className="grid">
        {filteredGames.length === 0 ? (
          <div className="empty-state">
            <Gamepad2 size={38} className="empty-icon" />
            <p>{games.length === 0 ? "Your vault is empty." : "No matching games."}</p>
            <p className="hint">
              Click <strong>+ Add Game</strong> to protect your saves across reinstalls.
            </p>
          </div>
        ) : (
          filteredGames.map((game) => {
            const isRunning = runningAppId === game.app_id;
            const iconB64 = icons[game.app_id];
            const hasSave = Boolean(game.custom_save_path);

            return (
              <div key={game.app_id} className="card">
                <div className="card-header">
                  <div className="game-icon-box">
                    {iconB64 ? (
                      <img
                        src={`data:image/png;base64,${iconB64}`}
                        alt={game.name}
                        className="game-icon-img"
                      />
                    ) : (
                      <Gamepad2 size={22} className="icon-muted" />
                    )}
                  </div>

                  <div className="game-info">
                    <h3 title={game.name}>{game.name}</h3>
                    <div className="pills">
                      <span className="badge">{game.emulator_type}</span>
                      <button
                        className={`save-pill ${hasSave ? "ok" : "warn"}`}
                        onClick={() => openEditModal(game)}
                        title={
                          game.custom_save_path ??
                          "Click to set save folder manually"
                        }
                      >
                        {hasSave ? (
                          <>
                            <CheckCircle2 size={12} /> Protected
                          </>
                        ) : (
                          <>
                            <AlertCircle size={12} /> Set Save Folder
                          </>
                        )}
                      </button>
                    </div>
                  </div>
                </div>

                <div className="card-footer">
                  <button
                    className="btn-play"
                    disabled={runningAppId !== null}
                    onClick={() => handleLaunchGame(game)}
                  >
                    <Play size={15} fill="currentColor" />
                    {isRunning ? "Running..." : "Play"}
                  </button>

                  <div className="quick-actions">
                    <button
                      className="btn-mini"
                      title="Backup saves now"
                      onClick={() => handleBackupNow(game)}
                    >
                      <Save size={15} />
                    </button>
                    <button
                      className="btn-mini"
                      title="Import existing save folder"
                      onClick={() => handleImportSave(game)}
                    >
                      <Upload size={15} />
                    </button>
                    <button
                      className="btn-mini"
                      title="Edit name & save folder"
                      onClick={() => openEditModal(game)}
                    >
                      <Pencil size={15} />
                    </button>
                    <button
                      className="btn-mini danger"
                      title="Remove from library (keeps Vault backups)"
                      onClick={() => handleDeleteGame(game)}
                    >
                      <Trash2 size={15} />
                    </button>
                  </div>
                </div>
              </div>
            );
          })
        )}
      </main>

      {/* Settings Modal */}
      {showSettings && (
        <div className="modal-backdrop" onClick={() => setShowSettings(false)}>
          <div className="modal" onClick={(e) => e.stopPropagation()}>
            <div className="modal-head">
              <h2>Vault Settings</h2>
              <button className="btn-mini" onClick={() => setShowSettings(false)}>
                <X size={16} />
              </button>
            </div>
            <div className="field">
              <label>Vault &amp; Database Folder</label>
              <div className="field-row">
                <input type="text" readOnly value={settings?.data_dir ?? ""} />
                <button className="btn-secondary" onClick={handleChooseDataFolder}>
                  <FolderOpen size={15} /> Browse
                </button>
              </div>
            </div>
            <div className="field">
              <label>Universal SteamID64 (Cross-Crack Identity)</label>
              <input type="text" readOnly value={settings?.steam_id_64 ?? ""} />
            </div>
            <div className="field">
              <label>Universal UplayID (Ubisoft Cracks)</label>
              <input type="text" readOnly value={settings?.uplay_id ?? ""} />
            </div>
          </div>
        </div>
      )}

      {/* Edit Game Modal */}
      {editingGame && (
        <div className="modal-backdrop" onClick={() => setEditingGame(null)}>
          <div className="modal" onClick={(e) => e.stopPropagation()}>
            <div className="modal-head">
              <h2>Edit Game</h2>
              <button className="btn-mini" onClick={() => setEditingGame(null)}>
                <X size={16} />
              </button>
            </div>
            <div className="field">
              <label>Game Name</label>
              <input
                type="text"
                value={editName}
                onChange={(e) => setEditName(e.target.value)}
              />
            </div>
            <div className="field">
              <label>Save Folder Path</label>
              <div className="field-row">
                <input
                  type="text"
                  placeholder="Select folder where saves are stored..."
                  value={editSavePath}
                  onChange={(e) => setEditSavePath(e.target.value)}
                />
                <button className="btn-secondary" onClick={pickEditSaveFolder}>
                  <FolderOpen size={15} /> Browse
                </button>
              </div>
            </div>
            <div className="modal-actions">
              <button className="btn-secondary" onClick={() => setEditingGame(null)}>
                Cancel
              </button>
              <button className="btn-primary" onClick={handleSaveEdit}>
                Save Changes
              </button>
            </div>
          </div>
        </div>
      )}

      {toast && <div className="toast">{toast}</div>}
    </div>
  );
}

export default App;