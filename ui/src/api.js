// Thin wrappers around the Rust commands. Argument keys are camelCase; Tauri maps
// them to the snake_case Rust parameters.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export const getState = () => invoke("get_state");
export const login = () => invoke("login");
export const logout = () => invoke("logout");
export const listDriveFolders = (parent) => invoke("list_drive_folders", { parent });
export const searchDriveFolders = (text) => invoke("search_drive_folders", { text });
export const resolveDriveFolder = (query) => invoke("resolve_drive_folder", { query });
export const pickLocalFolder = () => invoke("pick_folder");
export const pickRecoveryFolder = () => invoke("pick_folder");
export const addPair = (remoteId, localPath) => invoke("add_pair", { remoteId, localPath });
export const togglePair = (id) => invoke("toggle_pair", { id });
export const removePair = (id) => invoke("remove_pair", { id });
export const relocateLocal = (id, localPath) => invoke("relocate_local", { id, localPath });
export const relocateDrive = (id, remoteId) => invoke("relocate_drive", { id, remoteId });
export const syncNow = () => invoke("sync_now");
export const saveSettings = (input) => invoke("save_settings", { input });
export const setAutostart = (on) => invoke("set_autostart", { on });
export const getActivity = (limit, offset = 0) => invoke("get_activity", { limit, offset });
export const openPath = (path) => invoke("open_path", { path });
export const quit = () => invoke("quit");
export const confirm = (message) => window.confirm(message);
export const onChanged = (cb) => listen("gds://changed", () => cb());
