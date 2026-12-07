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
    await api.addPair("fid", "/home/u/Work");
    await api.listDriveFolders("shared");
    await api.searchDriveFolders("inv");
    await api.togglePair("p1");
    await api.removePair("p1");
    await api.saveSettings({ device_name: "pc", recovery_path: "/r", retention_days: 1, interval_secs: 30 });
    await api.openPath("/home/u/Work");
    await api.getActivity(10);
    const byName = Object.fromEntries(calls.map(([c, a]) => [c, a]));
    expect(Object.keys(byName)).toEqual(
      expect.arrayContaining(["get_state", "add_pair", "list_drive_folders", "toggle_pair", "remove_pair", "save_settings", "open_path", "get_activity"]),
    );
    expect(byName.set_client).toBeUndefined();
    expect(byName.add_pair).toMatchObject({ remoteId: "fid", localPath: "/home/u/Work" });
    expect(byName.list_drive_folders).toMatchObject({ parent: "shared" });
    expect(byName.save_settings).toMatchObject({ input: { device_name: "pc", retention_days: 1 } });
    expect(byName.search_drive_folders).toMatchObject({ text: "inv" });
    expect(byName.get_activity).toMatchObject({ limit: 10 });
  });
});
