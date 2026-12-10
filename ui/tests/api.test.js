// Contract test: the JS API calls the Rust commands with the right names and argument keys.
import { describe, it, expect, afterEach } from "vitest";
import { mockIPC, clearMocks } from "@tauri-apps/api/mocks";
import * as api from "../src/api.js";

afterEach(() => clearMocks());

describe("IPC contract", () => {
  it("uses the documented command names and camelCase arguments", async () => {
    const calls = [];
    mockIPC((cmd, args) => {
      calls.push([cmd, args]);
      return cmd === "get_state" ? { ok: true } : null;
    });
    await api.getState();
    await api.addPair("a1", "fid", "/home/u/Work");
    await api.listDriveFolders("a1", "shared");
    await api.searchDriveFolders("a1", "inv");
    await api.togglePair("p1");
    await api.removePair("p1");
    await api.pickExclude("p1", "folder");
    await api.addExclude("p1", "extension", "tmp");
    await api.removeExclude("p1", "extension", "tmp");
    await api.saveSettings({ device_name: "pc", recovery_path: "/r", retention_days: 1, interval_secs: 30 });
    await api.openPath("/home/u/Work");
    await api.getActivity(10);
    const byName = Object.fromEntries(calls.map(([c, a]) => [c, a]));
    expect(Object.keys(byName)).toEqual(
      expect.arrayContaining(["get_state", "add_pair", "list_drive_folders", "toggle_pair", "remove_pair", "save_settings", "open_path", "get_activity"]),
    );
    expect(byName.pick_exclude).toMatchObject({ id: "p1", kind: "folder" });
    expect(byName.add_exclude).toMatchObject({ id: "p1", kind: "extension", value: "tmp" });
    expect(byName.remove_exclude).toMatchObject({ id: "p1", kind: "extension", value: "tmp" });
    expect(byName.set_client).toBeUndefined();
    expect(byName.add_pair).toMatchObject({ account: "a1", remoteId: "fid", localPath: "/home/u/Work" });
    expect(byName.list_drive_folders).toMatchObject({ parent: "shared" });
    expect(byName.save_settings).toMatchObject({ input: { device_name: "pc", retention_days: 1 } });
    expect(byName.search_drive_folders).toMatchObject({ text: "inv" });
    expect(byName.get_activity).toMatchObject({ limit: 10 });
  });

  it("passes the account id on account commands (0.3.0)", async () => {
    const calls = [];
    mockIPC((cmd, args) => {
      calls.push([cmd, args]);
      return null;
    });
    await api.login();
    await api.disconnectAccount("a1");
    await api.removeAccount("a2");
    await api.openLegal("privacy");
    await api.getAccount("a1");
    await api.openStorage("a1");
    await api.openDrive("fid", "a1");
    await api.startTransfer("a1", "fid", "bob@x.com", "everything");
    await api.acceptTransfer("a1", "off1", "folder_only", null);
    await api.listIncoming("a1");
    const by = Object.fromEntries(calls.map(([c, a]) => [c, a]));
    expect(by.disconnect_account).toMatchObject({ account: "a1" });
    expect(by.remove_account).toMatchObject({ account: "a2" });
    expect(by.open_legal).toMatchObject({ which: "privacy" });
    expect(by.get_account).toMatchObject({ account: "a1" });
    expect(by.open_storage).toMatchObject({ account: "a1" });
    expect(by.open_drive).toMatchObject({ folderId: "fid", account: "a1" });
    expect(by.start_transfer).toMatchObject({ account: "a1", folderId: "fid", email: "bob@x.com", scope: "everything" });
    expect(by.accept_transfer).toMatchObject({ account: "a1", folderId: "off1", scope: "folder_only" });
    expect(by.list_incoming).toMatchObject({ account: "a1" });
    expect(calls.map(([c]) => c)).toContain("add_account");
    expect(calls.map(([c]) => c)).not.toContain("logout");
  });
});
