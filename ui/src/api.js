// Thin wrappers around the Rust commands. Argument keys are camelCase; Tauri maps
// them to the snake_case Rust parameters.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export const getState = () => invoke("get_state");
// Accounts (v0.3.0): "Add account" signs in another Google account (the first sign-in
// is the same call); Disconnect takes one account off this computer.
export const login = () => invoke("add_account");
export const addAccount = login;
export const disconnectAccount = (account) => invoke("disconnect_account", { account });
export const removeAccount = (account) => invoke("remove_account", { account });
export const openLegal = (which) => invoke("open_legal", { which });
export const listDriveFolders = (account, parent) => invoke("list_drive_folders", { account, parent });
export const searchDriveFolders = (account, text) => invoke("search_drive_folders", { account, text });
export const resolveDriveFolder = (account, query) => invoke("resolve_drive_folder", { account, query });
export const pickLocalFolder = () => invoke("pick_folder");
export const pickRecoveryFolder = () => invoke("pick_folder");
export const addPair = (account, remoteId, localPath) => invoke("add_pair", { account, remoteId, localPath });
export const togglePair = (id) => invoke("toggle_pair", { id });
export const removePair = (id) => invoke("remove_pair", { id });
export const pickExclude = (id, kind) => invoke("pick_exclude", { id, kind });
export const addExclude = (id, kind, value) => invoke("add_exclude", { id, kind, value });
export const removeExclude = (id, kind, value) => invoke("remove_exclude", { id, kind, value });
// The folder's .gdsignore patterns file (IGN-006).
export const getIgnoreFile = (id) => invoke("get_ignore_file", { id });
export const saveIgnoreFile = (id, text) => invoke("save_ignore_file", { id, text });
export const openIgnoreFile = (id) => invoke("open_ignore_file", { id });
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
export const listIncoming = (account) => invoke("list_incoming", { account });
export const startTransfer = (account, folderId, email, scope) => invoke("start_transfer", { account, folderId, email, scope });
export const acceptTransfer = (account, folderId, scope, from) => invoke("accept_transfer", { account, folderId, scope, from });
export const ownershipJobAction = (id, action) => invoke("ownership_job_action", { id, action });
export const getLeftOut = (id) => invoke("get_left_out", { id });
export const runTransferAgain = (id) => invoke("run_transfer_again", { id });
export const setPaused = (paused) => invoke("set_paused", { paused });
export const getAccount = (account) => invoke("get_account", { account });
export const openDrive = (folderId = null, account = null) => invoke("open_drive", { folderId, account });
// Opens one Drive file or folder by ID (OWN-017).
export const openDriveItem = (fileId, account = null) => invoke("open_drive", { folderId: null, account, fileId });
export const openStorage = (account = null) => invoke("open_storage", { account });
