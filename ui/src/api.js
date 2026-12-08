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
export const getConflicts = () => invoke("get_conflicts");
export const resolveConflict = (id, choice) => invoke("resolve_conflict", { id, choice });
export const resolveAllConflicts = (choice) => invoke("resolve_all_conflicts", { choice });
export const revealConflictFile = (id, which) => invoke("reveal_conflict_file", { id, which });
export const getOwnership = () => invoke("get_ownership");
export const listIncoming = () => invoke("list_incoming");
export const startTransfer = (folderId, email, scope) => invoke("start_transfer", { folderId, email, scope });
export const acceptTransfer = (folderId, scope, from) => invoke("accept_transfer", { folderId, scope, from });
export const ownershipJobAction = (id, action) => invoke("ownership_job_action", { id, action });
export const setPaused = (paused) => invoke("set_paused", { paused });
export const getAccount = () => invoke("get_account");
export const openDrive = (folderId = null) => invoke("open_drive", { folderId });
export const openStorage = () => invoke("open_storage");
