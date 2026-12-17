// Tauri isolation pattern hook: every IPC message from the UI passes through here,
// in a sandboxed iframe, before it reaches Rust. Unknown app commands are dropped.
// (Plugin permissions are enforced separately by capabilities/default.json.)
// Keep this list equal to the handlers in src-tauri/src/lib.rs: the test sec_014 checks it.
const ALLOWED = new Set([
  "get_state", "add_account", "disconnect_account", "remove_account", "open_legal", "list_drive_folders",
  "search_drive_folders", "resolve_drive_folder", "pick_folder", "add_pair", "toggle_pair", "pick_exclude",
  "add_exclude", "remove_exclude", "get_ignore_file", "save_ignore_file", "open_ignore_file", "remove_pair", "relocate_local", "relocate_drive", "get_conflicts",
  "resolve_conflict", "resolve_all_conflicts", "reveal_conflict_file", "get_ownership", "list_incoming",
  "start_transfer", "accept_transfer", "ownership_job_action", "get_left_out", "run_transfer_again", "set_paused", "get_account", "open_drive",
  "open_storage", "sync_now", "save_settings", "set_autostart", "get_activity", "open_path", "quit",
]);

window.__TAURI_ISOLATION_HOOK__ = (payload) => {
  const cmd = payload && payload.cmd;
  if (typeof cmd !== "string" || cmd.startsWith("plugin:") || ALLOWED.has(cmd)) {
    return payload;
  }
  console.warn("GD Sync blocked an unknown IPC command:", cmd);
  return null;
};
