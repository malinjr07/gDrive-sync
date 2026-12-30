// UI tests. IDs refer to docs/test-catalogue.md.
import { describe, it, expect, vi, beforeEach, afterEach, onTestFinished } from "vitest";
import { createApp, progressText, fmtBytes, etaText } from "../src/app.js";

const flush = () => new Promise((r) => setTimeout(r, 0));

const A1 = { id: "a1", email: "me@gmail.com", name: "Mozadik Trueman", signed_in: true, disconnected: false, folders: 0 };
const A2 = { id: "a2", email: "work@example.com", name: "Work", signed_in: true, disconnected: false, folders: 0 };

function baseState(over = {}) {
  return {
    version: "0.1.0",
    has_client: true,
    signed_in: true,
    email: "me@gmail.com",
    device: { id: "abc", name: "ubuntu-pc" },
    settings: { recovery_path: "/home/u/.local/share/gd-sync/Recovery", retention_days: 30, interval_secs: 30, parallel_files: 30, parallel_mb: 100, autostart: false },
    accounts: [A1],
    pairs: [],
    devices: [{ name: "ubuntu-pc", files: 0, last_sync_ms: null, this: true }],
    ...over,
  };
}

function fakeApi(state) {
  return {
    getState: vi.fn(async () => state()),
    login: vi.fn(async () => "a1"),
    addAccount: vi.fn(async () => "a1"),
    disconnectAccount: vi.fn(async () => {}),
    removeAccount: vi.fn(async () => {}),
    openLegal: vi.fn(async () => {}),
    listDriveFolders: vi.fn(async () => []),
    searchDriveFolders: vi.fn(async () => []),
    resolveDriveFolder: vi.fn(async () => null),
    pickLocalFolder: vi.fn(async () => "/home/u/Work"),
    pickRecoveryFolder: vi.fn(async () => "/home/u/Rec"),
    addPair: vi.fn(async () => ({})),
    togglePair: vi.fn(async () => {}),
    removePair: vi.fn(async () => {}),
    addExclude: vi.fn(async () => {}),
    removeExclude: vi.fn(async () => {}),
    getIgnoreFile: vi.fn(async () => ({ path: "/home/u/Work/.gdsignore", exists: false, text: "", patterns: 0, template: "# starter\n.DS_Store\n" })),
    saveIgnoreFile: vi.fn(async (id, text) => ({ path: "/home/u/Work/.gdsignore", exists: !!text.trim(), text, patterns: text.split("\n").filter((l) => l.trim() && !l.startsWith("#")).length, template: "# starter\n.DS_Store\n" })),
    openIgnoreFile: vi.fn(async () => {}),
    syncNow: vi.fn(async () => {}),
    saveSettings: vi.fn(async () => {}),
    setAutostart: vi.fn(async () => {}),
    getActivity: vi.fn(async () => []),
    openPath: vi.fn(async () => {}),
    quit: vi.fn(async () => {}),
    getConflicts: vi.fn(async () => []),
    setPaused: vi.fn(async () => {}),
    getAccount: vi.fn(async () => ({ name: "Mozadik Trueman", email: "me@gmail.com", device: "ubuntu-pc", storage: { usage: 440 * 1024 ** 3, limit: 5 * 1024 ** 4 } })),
    openDrive: vi.fn(async () => {}),
    openStorage: vi.fn(async () => {}),
    getOwnership: vi.fn(async () => ({ jobs: [], batch: 1000, wait_min: 10 })),
    listIncoming: vi.fn(async () => []),
    startTransfer: vi.fn(async () => {}),
    acceptTransfer: vi.fn(async () => {}),
    ownershipJobAction: vi.fn(async () => {}),
    getLeftOut: vi.fn(async () => []),
    runTransferAgain: vi.fn(async () => {}),
    openDriveItem: vi.fn(async () => {}),
    resolveConflict: vi.fn(async () => {}),
    resolveAllConflicts: vi.fn(async () => 0),
    revealConflictFile: vi.fn(async () => {}),
    relocateLocal: vi.fn(async () => {}),
    relocateDrive: vi.fn(async () => {}),
    confirm: vi.fn(() => true),
  };
}

let root;
let app;
beforeEach(() => {
  document.body.innerHTML = "";
  root = document.createElement("div");
  document.body.append(root);
});
afterEach(() => app?.destroy());

const $ = (sel) => root.querySelector(sel);
const visible = (sel) => !!$(sel) && !$(sel).hidden;
const click = async (sel) => {
  $(sel).click();
  await flush();
  await flush();
};
const type = (sel, value) => {
  const el = $(sel);
  el.value = value;
  el.dispatchEvent(new Event("input", { bubbles: true }));
};

describe("UI-030 several accounts (0.3.0)", () => {
  const two = (over = {}) => baseState({ accounts: [A1, A2], ...over });

  it("lists the other accounts in the menu and switches the working account", async () => {
    const api = fakeApi(() => two());
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    await click("#avatar");
    expect(root.querySelectorAll("#other-accounts .acct-row").length).toBe(1);
    expect($("#other-accounts").textContent).toContain("work@example.com");
    await click('#other-accounts [data-action="switch"]');
    expect(api.getAccount).toHaveBeenLastCalledWith("a2");
    await click("#manage-storage");
    expect(api.openStorage).toHaveBeenLastCalledWith("a2");
  });

  it("Add account calls login from the menu and keeps the app open", async () => {
    const api = fakeApi(() => two());
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    await click("#avatar");
    await click("#add-account-btn");
    expect(api.login).toHaveBeenCalledTimes(1);
    expect(visible("#app")).toBe(true);
  });

  it("Disconnect asks first, then disconnects only the working account", async () => {
    const api = fakeApi(() => two());
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    await click("#avatar");
    api.confirm.mockReturnValueOnce(false);
    await click("#disconnect");
    expect(api.disconnectAccount).not.toHaveBeenCalled();
    await click("#avatar");
    await click("#disconnect");
    expect(api.disconnectAccount).toHaveBeenCalledWith("a1");
  });

  it("Privacy policy and Terms open through Rust", async () => {
    const api = fakeApi(() => baseState());
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    await click("#avatar");
    await click("#legal-privacy");
    expect(api.openLegal).toHaveBeenLastCalledWith("privacy");
    await click("#legal-terms");
    expect(api.openLegal).toHaveBeenLastCalledWith("terms");
  });

  it("shows which account each folder uses only when there are several", async () => {
    const mk = (n) => baseState({ accounts: n === 1 ? [A1] : [A1, { ...A2, signed_in: false }], pairs: [pair({ account_id: "a2" })] });
    let api = fakeApi(() => mk(2));
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    expect(root.querySelector(".pair .acct-chip").textContent).toBe("work@example.com");
    expect(root.querySelector(".pair .acct-chip").classList.contains("off")).toBe(true);
    app.destroy?.();
    root.innerHTML = "";
    api = fakeApi(() => mk(1));
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    expect(root.querySelector(".pair .acct-chip")).toBeNull();
  });

  it("Quit is in Settings", async () => {
    const api = fakeApi(() => baseState());
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    await click("#open-settings");
    await click("#quit");
    expect(api.quit).toHaveBeenCalled();
  });
});

describe("UI-040 sync exceptions (0.4.0)", () => {
  const withRules = (rules) => baseState({ pairs: [pair({ excludes: rules })] });

  it("shows the rules of a folder; file types are typed and added", async () => {
    let s = withRules([{ kind: "name", value: "node_modules" }]);
    const api = fakeApi(() => s);
    api.addExclude.mockImplementation(async (id, kind, value) => {
      s = withRules([{ kind: "name", value: "node_modules" }, { kind, value }]);
    });
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    expect($('.pair [data-action="exceptions"]').textContent).toBe("Exceptions (1)");
    await click('.pair [data-action="exceptions"]');
    expect(visible("#ex-dialog")).toBe(true);
    expect($("#ex-list").textContent).toContain("node_modules");
    $("#ex-kind").value = "extension";
    $("#ex-kind").dispatchEvent(new Event("change"));
    expect(visible("#ex-value")).toBe(true);
    expect(visible("#ex-pick")).toBe(false);
    type("#ex-value", "tmp");
    await click("#ex-add");
    expect(api.addExclude).toHaveBeenCalledWith("p1", "extension", "tmp");
    expect(root.querySelectorAll("#ex-list .ex-row").length).toBe(2);
    expect($("#ex-value").value).toBe("");
  });

  it("folders and files are picked, not typed", async () => {
    let s = withRules([]);
    const api = fakeApi(() => s);
    api.pickExclude = vi.fn(async (id, kind) => (kind === "folder" ? "Work/Drafts" : "Work/notes.txt"));
    api.addExclude.mockImplementation(async (id, kind, value) => {
      s = withRules([{ kind, value }]);
    });
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    await click('.pair [data-action="exceptions"]');
    // The first kind is "A folder": a Choose button, no text box.
    expect(visible("#ex-pick")).toBe(true);
    expect($("#ex-pick").textContent).toBe("Choose folder…");
    expect(visible("#ex-value")).toBe(false);
    expect(visible("#ex-add")).toBe(false);
    await click("#ex-pick");
    expect(api.pickExclude).toHaveBeenLastCalledWith("p1", "folder");
    expect(api.addExclude).toHaveBeenLastCalledWith("p1", "folder", "Work/Drafts");
    expect($("#ex-list").textContent).toContain("Work/Drafts");
    $("#ex-kind").value = "file";
    $("#ex-kind").dispatchEvent(new Event("change"));
    expect($("#ex-pick").textContent).toBe("Choose file…");
    await click("#ex-pick");
    expect(api.pickExclude).toHaveBeenLastCalledWith("p1", "file");
    expect(api.addExclude).toHaveBeenLastCalledWith("p1", "file", "Work/notes.txt");
  });

  it("cancelling the picker changes nothing", async () => {
    const api = fakeApi(() => withRules([]));
    api.pickExclude = vi.fn(async () => null);
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    await click('.pair [data-action="exceptions"]');
    await click("#ex-pick");
    expect(api.addExclude).not.toHaveBeenCalled();
    expect($("#ex-error").textContent).toBe("");
  });

  it("alerts when the picked item is outside the mirrored folder, and adds nothing", async () => {
    const api = fakeApi(() => withRules([]));
    api.pickExclude = vi.fn(async () => {
      throw new Error("That is outside the mirrored folder. Pick something inside /home/u/Clients.");
    });
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    await click('.pair [data-action="exceptions"]');
    await click("#ex-pick");
    expect($("#ex-error").getAttribute("role")).toBe("alert");
    expect($("#ex-error").textContent).toContain("outside the mirrored folder");
    expect(api.addExclude).not.toHaveBeenCalled();
    expect(visible("#ex-dialog")).toBe(true);
    expect($("#ex-pick").disabled).toBe(false); // the user can try again
  });

  it("removes a rule", async () => {
    let s = withRules([{ kind: "name", value: "node_modules" }]);
    const api = fakeApi(() => s);
    api.removeExclude.mockImplementation(async () => {
      s = withRules([]);
    });
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    await click('.pair [data-action="exceptions"]');
    await click('#ex-list [data-action="ex-remove"]');
    expect(api.removeExclude).toHaveBeenCalledWith("p1", "name", "node_modules");
    expect($("#ex-list").textContent).toContain("Nothing is left out yet.");
  });

  it("shows the server's message when a typed rule is refused, and Done closes", async () => {
    const api = fakeApi(() => withRules([]));
    api.addExclude.mockRejectedValueOnce(new Error("An extension is only letters and digits."));
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    await click('.pair [data-action="exceptions"]');
    $("#ex-kind").value = "extension";
    $("#ex-kind").dispatchEvent(new Event("change"));
    type("#ex-value", "a/b");
    await click("#ex-add");
    expect($("#ex-error").textContent).toContain("only letters and digits");
    expect(visible("#ex-dialog")).toBe(true);
    await click("#ex-close");
    expect(visible("#ex-dialog")).toBe(false);
  });
});

describe("UI-001 sign-in flow", () => {
  it("shows only 'Sign in with Google' and moves to the main screens after sign-in", async () => {
    let s = baseState({ signed_in: false });
    const api = fakeApi(() => s);
    api.login.mockImplementation(async () => {
      s = baseState(); // Rust returns once Google's redirect has been handled
    });
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    expect(visible("#signin")).toBe(true);
    expect(visible("#app")).toBe(false);
    expect(root.querySelector("#client-id")).toBeNull(); // no credentials form, ever
    expect($("#login").disabled).toBe(false);
    expect(visible("#no-client")).toBe(false);

    await click("#login");
    expect(api.login).toHaveBeenCalledTimes(1);
    expect(visible("#signin")).toBe(false);
    expect(visible("#app")).toBe(true);
    expect($("#account").textContent).toContain("me@gmail.com");
  });

  it("shows the sign-in error and stays on the sign-in screen", async () => {
    const api = fakeApi(() => baseState({ signed_in: false }));
    api.login.mockRejectedValueOnce(new Error("Google sign-in was cancelled or refused (access_denied)."));
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    await click("#login");
    expect($("#login-msg").textContent).toContain("cancelled");
    expect(visible("#signin")).toBe(true);
    expect($("#login").disabled).toBe(false);
  });

  it("explains a build without an OAuth client instead of asking for keys", async () => {
    const api = fakeApi(() => baseState({ has_client: false, signed_in: false }));
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    expect(visible("#no-client")).toBe(true);
    expect($("#no-client").textContent).toContain(".env");
    expect($("#login").disabled).toBe(true);
    expect(root.querySelector("input#client-id")).toBeNull();
  });
});

const pair = (over = {}) => ({
  id: "p1",
  remote_name: "Client Projects",
  remote_owner: "alice@gmail.com",
  local_path: "/home/u/Clients",
  enabled: true,
  status: { state: "error", last_sync_ms: 1_796_472_000_000, last_error: "Safety stop: the local folder is empty", last: { files: 12, uploaded: 1, downloaded: 2, conflicts: 0, skipped: 0 } },
  ...over,
});

describe("UI-002 folder list", () => {
  it("shows name, owner, path, status and error", async () => {
    const api = fakeApi(() => baseState({ pairs: [pair()] }));
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    const card = $("[data-pair='p1']");
    expect(card.textContent).toContain("Client Projects");
    expect(card.textContent).toContain("shared by alice@gmail.com");
    expect(card.textContent).toContain("/home/u/Clients");
    expect(card.querySelector(".badge").textContent).toBe("Needs attention");
    expect(card.textContent).toContain("Safety stop");
    expect(card.textContent).toContain("12 files");
  });

  it("pause, open and stop-mirroring buttons call the API", async () => {
    const api = fakeApi(() => baseState({ pairs: [pair()] }));
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    await click("[data-pair='p1'] [data-action='toggle']");
    expect(api.togglePair).toHaveBeenCalledWith("p1");
    await click("[data-pair='p1'] [data-action='open']");
    expect(api.openPath).toHaveBeenCalledWith("/home/u/Clients");
    await click("[data-pair='p1'] [data-action='remove']");
    expect(api.confirm).toHaveBeenCalled();
    expect(api.removePair).toHaveBeenCalledWith("p1");
  });
});

describe("PAIR-012 / PAIR-013 where each folder is mirrored", () => {
  it("shows the full Drive path and the local path", async () => {
    const api = fakeApi(() => baseState({ pairs: [pair({ remote_path: ["Shared drives", "Team", "Client Projects"] }), pair({ id: "p2", remote_name: "Old" })] }));
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    expect($("[data-pair='p1'] [data-where='drive']").textContent).toContain("Shared drives › Team › Client Projects");
    expect($("[data-pair='p1'] [data-where='local']").textContent).toContain("/home/u/Clients");
    // Before the path is known, the folder name is shown.
    expect($("[data-pair='p2'] [data-where='drive']").textContent).toContain("Old");
  });

  it("changes the local folder of an active pair", async () => {
    const api = fakeApi(() => baseState({ pairs: [pair()] }));
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    await click("[data-pair='p1'] [data-action='change-local']");
    expect(api.confirm).toHaveBeenCalled();
    expect(api.relocateLocal).toHaveBeenCalledWith("p1", "/home/u/Work");
  });

  it("does nothing when the change is not confirmed", async () => {
    const api = fakeApi(() => baseState({ pairs: [pair()] }));
    api.confirm.mockReturnValue(false);
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    await click("[data-pair='p1'] [data-action='change-local']");
    await click("[data-pair='p1'] [data-action='change-drive']");
    expect(api.pickLocalFolder).not.toHaveBeenCalled();
    expect(api.relocateLocal).not.toHaveBeenCalled();
    expect(visible("#add-dialog")).toBe(false);
  });

  it("opens the Drive picker to change the Drive folder", async () => {
    const api = fakeApi(() => baseState({ pairs: [pair()] }));
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    await click("[data-pair='p1'] [data-action='change-drive']");
    expect(visible("#add-dialog")).toBe(true);
    expect($("#add-title").textContent).toContain("Choose a new Drive folder for /home/u/Clients");
  });
});

describe("UI-003 / UI-004 add-folder flow", () => {
  it("greys out view-only folders and adds an editable one", async () => {
    const api = fakeApi(() => baseState());
    api.listDriveFolders.mockResolvedValue([
      { id: "ro", name: "Read Only", owner: "bob@gmail.com", can_edit: false },
      { id: "fid", name: "Work", owner: "me", can_edit: true },
    ]);
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    await click("#add-pair");
    expect(visible("#add-dialog")).toBe(true);
    // All locations: the four places, like Drive's own dialog
    const places = [...root.querySelectorAll("#remote-list [data-place]")].map((li) => li.dataset.folder);
    expect(places).toEqual(["root", "drives", "computers", "shared"]);
    await click("#remote-list [data-folder='root']");
    expect(api.listDriveFolders).toHaveBeenCalledWith("a1", "root");
    expect($("#current-location").textContent).toContain("My Drive");

    const items = root.querySelectorAll("#remote-list [data-folder]");
    const ro = [...items].find((li) => li.dataset.folder === "ro");
    expect(ro.getAttribute("aria-disabled")).toBe("true");
    ro.click();
    await flush();
    expect($("#add-next").textContent).not.toContain("Read Only"); // UI-003: view-only rows cannot be picked

    [...items].find((li) => li.dataset.folder === "fid").click();
    await flush();
    expect($("#add-next").disabled).toBe(false);
    await click("#add-next");
    await click("#pick-local");
    expect($("#local-path").value).toBe("/home/u/Work");
    await click("#add-next");
    expect(api.addPair).toHaveBeenCalledWith("a1", "fid", "/home/u/Work"); // UI-004
    expect(visible("#add-dialog")).toBe(false);
  });

  it("shared-with-me tab queries shared folders and errors are shown", async () => {
    const api = fakeApi(() => baseState());
    api.listDriveFolders.mockResolvedValue([{ id: "fid", name: "Work", owner: "me", can_edit: true }]);
    api.addPair.mockRejectedValueOnce(new Error("This overlaps the folder already mirrored at /x"));
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    await click("#add-pair");
    await click("#remote-list [data-folder='shared']");
    expect(api.listDriveFolders).toHaveBeenLastCalledWith("a1", "shared");
    root.querySelector("#remote-list [data-folder='fid']").click();
    await flush();
    await click("#add-next");
    type("#local-path", "/x/y");
    await click("#add-next");
    expect($("#add-error").textContent).toContain("overlaps");
    expect(visible("#add-dialog")).toBe(true);
  });
});

describe("UI-009b picker places, tabs and search", () => {
  it("lists shared drives and computers, opens folders, and selects the folder being viewed", async () => {
    const api = fakeApi(() => baseState());
    api.listDriveFolders.mockImplementation(async (p) =>
      p === "drives"
        ? [{ id: "d1", name: "Team Drive", owner: "Shared drive", can_edit: true }]
        : p === "computers"
          ? [{ id: "c1", name: "My Laptop", owner: "me", can_edit: true }]
          : [{ id: "sub", name: "Rimarufzu-Download", owner: "me", can_edit: true }],
    );
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    await click("#add-pair");
    await click("#remote-list [data-folder='drives']");
    expect(api.listDriveFolders).toHaveBeenLastCalledWith("a1", "drives");
    expect($("#remote-list").textContent).toContain("Team Drive");
    await click("#current-location .crumb"); // back to All locations
    await click("#remote-list [data-folder='computers']");
    expect(api.listDriveFolders).toHaveBeenLastCalledWith("a1", "computers");
    root.querySelector("#remote-list [data-folder='c1']").dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    await flush();
    await flush();
    expect(api.listDriveFolders).toHaveBeenLastCalledWith("a1", "c1");
    expect($("#current-location").textContent).toContain("My Laptop");
    expect($("#add-next").disabled).toBe(false); // the open folder itself can be chosen
    expect($("#add-next").textContent).toContain("My Laptop");
  });

  it("Suggested and Starred tabs, and search", async () => {
    const api = fakeApi(() => baseState());
    api.searchDriveFolders = vi.fn(async () => [{ id: "s1", name: "Invoices 2026", owner: "me", can_edit: true }]);
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    await click("#add-pair");
    await click("[data-source='suggested']");
    expect(api.listDriveFolders).toHaveBeenLastCalledWith("a1", "recent");
    await click("[data-source='starred']");
    expect(api.listDriveFolders).toHaveBeenLastCalledWith("a1", "starred");
    await click("#folder-search-toggle");
    type("#folder-search", "2026");
    $("#folder-search").dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await flush();
    await flush();
    expect(api.searchDriveFolders).toHaveBeenCalledWith("a1", "2026");
    expect($("#remote-list").textContent).toContain("Invoices 2026");
  });
});

describe("UI-005 settings", () => {
  it("sends values and shows server-side errors", async () => {
    const api = fakeApi(() => baseState());
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    await click("[data-tab='settings']");
    type("#s-device", "laptop");
    type("#s-retention", "0");
    type("#s-interval", "60");
    await click("#save-settings");
    expect(api.saveSettings).toHaveBeenCalledWith({
      device_name: "laptop",
      recovery_path: "/home/u/.local/share/gd-sync/Recovery",
      retention_days: 0,
      interval_secs: 60,
      parallel_files: 30,
      parallel_mb: 100,
      ownership_batch: 1000,
      ownership_wait_min: 10,
    });
    api.saveSettings.mockRejectedValueOnce(new Error("check interval must be 10 to 3600 seconds"));
    type("#s-interval", "5");
    await click("#save-settings");
    expect($("#settings-msg").textContent).toContain("10 to 3600");
  });

  it("autostart toggle calls the API only when changed", async () => {
    const api = fakeApi(() => baseState());
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    await click("[data-tab='settings']");
    $("#s-autostart").checked = true;
    await click("#save-settings");
    expect(api.setAutostart).toHaveBeenCalledWith(true);
  });
});

describe("UI-006 / UI-007 activity and devices", () => {
  it("renders activity rows and marks this computer", async () => {
    const api = fakeApi(() =>
      baseState({ devices: [{ name: "ubuntu-pc", files: 3, last_sync_ms: null, this: true }, { name: "windows-pc", files: 9, last_sync_ms: 1_796_472_000_000, this: false }] }),
    );
    api.getActivity.mockResolvedValue([
      { time_ms: 1_796_472_000_000, pair: "Work", action: "download", path: "a/b.pdf", device: "windows-pc", detail: null },
      { time_ms: 1_796_472_000_000, pair: "Work", action: "conflict", path: "n.md", device: "ubuntu-pc", detail: "kept the newer version" },
    ]);
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    await click("[data-tab='activity']");
    const rows = root.querySelectorAll("#events tr");
    expect(rows.length).toBe(2);
    expect(rows[0].textContent).toContain("Downloaded");
    expect(rows[0].textContent).toContain("windows-pc");
    expect(rows[1].className).toContain("act-conflict");
    await click("[data-tab='devices']");
    expect($("#devices").textContent).toContain("ubuntu-pc (this computer)");
    expect($("#devices").textContent).toContain("windows-pc");
  });
});

describe("UI-013 activity pagination", () => {
  const evs = (n, from) => Array.from({ length: n }, (_, i) => ({ time_ms: 0, pair: "W", action: "upload", path: `f${from - i}`, device: "pc", detail: null }));

  it("pages with 50 / 100 / 300 per page and remembers the choice", async () => {
    window.localStorage.clear();
    const api = fakeApi(() => baseState());
    const TOTAL = 420;
    api.getActivity.mockImplementation(async (limit, offset) => ({ events: evs(Math.max(0, Math.min(limit, TOTAL - offset)), TOTAL - 1 - offset), total: TOTAL }));
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    await click("[data-tab='activity']");

    const sizes = [...root.querySelectorAll("#act-size option")].map((o) => o.value);
    expect(sizes).toEqual(["50", "100", "300"]);
    expect(api.getActivity).toHaveBeenLastCalledWith(50, 0);
    expect(root.querySelectorAll("#events tr").length).toBe(50);
    expect($("#act-info").textContent).toContain("1–50 of 420");
    expect($("#act-info").textContent).toContain("page 1 of 9");
    expect($("#act-prev").disabled).toBe(true);

    await click("#act-next");
    expect(api.getActivity).toHaveBeenLastCalledWith(50, 50);
    expect($("#events tr td.path").textContent).toBe("f369");
    expect($("#act-prev").disabled).toBe(false);

    $("#act-size").value = "300";
    $("#act-size").dispatchEvent(new Event("change"));
    await flush();
    await flush();
    expect(api.getActivity).toHaveBeenLastCalledWith(300, 0);
    expect(root.querySelectorAll("#events tr").length).toBe(300);
    await click("#act-next");
    expect(api.getActivity).toHaveBeenLastCalledWith(300, 300);
    expect(root.querySelectorAll("#events tr").length).toBe(120);
    expect($("#act-next").disabled).toBe(true);
    expect(window.localStorage.getItem("gds.activityPageSize")).toBe("300");

    // A new window starts with the saved size.
    app.destroy();
    root.replaceChildren();
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    await click("[data-tab='activity']");
    expect($("#act-size").value).toBe("300");
    expect(api.getActivity).toHaveBeenLastCalledWith(300, 0);
  });
});

describe("UI-014 live sync progress", () => {
  it("describes each stage", () => {
    expect(progressText({ stage: "folders", done: 45, total: 300 })).toBe("Creating folders on Drive (45 of 300)");
    expect(progressText({ stage: "listing", done: 3, total: 10 })).toContain("Reading the Drive folder");
    const t = progressText({ stage: "transferring", done: 12, total: 340, bytes_done: 0, bytes_total: 3.2 * 1024 ** 3, active: 30 });
    expect(t).toContain("Transferring 12 of 340 files");
    expect(t).toContain("3.2 GB left");
    expect(t).toContain("30 running");
    expect(fmtBytes(0)).toBe("0 B");
    expect(fmtBytes(1536)).toBe("1.5 KB");
  });

  it("shows a status line and bar on a syncing folder only", async () => {
    const progress = { stage: "transferring", done: 5, total: 10, bytes_done: 50, bytes_total: 100, active: 3 };
    const api = fakeApi(() => baseState({ pairs: [pair({ status: { state: "syncing", last: {}, progress } }), pair({ id: "p2", status: { state: "idle", last: {}, progress: null } })] }));
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    const blocks = root.querySelectorAll(".pair-progress");
    expect(blocks.length).toBe(1);
    expect(blocks[0].textContent).toContain("Transferring 5 of 10 files");
    expect(blocks[0].querySelector("progress").getAttribute("value")).toBe("500");
  });
});

describe("PAIR-009 missing folder alert", () => {
  const missing = (side) => pair({ missing: { side, since_ms: 1_796_472_000_000, message: "gone" }, status: { state: "missing", last_error: "gone", last: {} } });

  it("pauses with a banner and offers Locate / Remove for a local folder", async () => {
    const api = fakeApi(() => baseState({ pairs: [missing("local"), pair({ id: "p2" })] }));
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    expect(visible("#attention")).toBe(true);
    expect($("#attention").textContent).toContain("1 mirrored folder is missing");
    const card = $("[data-pair='p1']");
    expect(card.querySelector("[data-missing='local']").textContent).toContain("doesn't exist anymore");
    expect(card.querySelector("[data-action='toggle']")).toBeNull(); // no plain Pause/Resume while missing
    expect($("[data-pair='p2'] [data-missing]")).toBeNull();

    await click("[data-pair='p1'] [data-action='locate']");
    expect(api.pickLocalFolder).toHaveBeenCalled();
    expect(api.relocateLocal).toHaveBeenCalledWith("p1", "/home/u/Work");

    await click("[data-pair='p1'] [data-action='remove']");
    expect(api.removePair).toHaveBeenCalledWith("p1");
  });

  it("locates a Drive folder through the Drive picker", async () => {
    const api = fakeApi(() => baseState({ pairs: [missing("drive")] }));
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    expect($("[data-missing='drive']").textContent).toContain("Google Drive folder");
    await click("[data-action='locate']");
    expect(visible("#add-dialog")).toBe(true);
    expect($("#add-title").textContent).toContain("Locate the Drive folder");
    expect(api.relocateLocal).not.toHaveBeenCalled();
  });

  it("hides the banner when nothing is missing", async () => {
    const api = fakeApi(() => baseState({ pairs: [pair()] }));
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    expect(visible("#attention")).toBe(false);
  });
});

describe("SEC-007 untrusted text is never HTML", () => {
  it("renders hostile names as text", async () => {
    const evil = '<img src=x onerror="window.__pwned=1">';
    const api = fakeApi(() => baseState({ email: evil, pairs: [pair({ remote_name: evil, remote_owner: evil, local_path: evil, status: { state: "error", last_error: evil, last: {} } })], devices: [{ name: evil, files: 1, last_sync_ms: null, this: false }] }));
    api.getActivity.mockResolvedValue([{ time_ms: 0, pair: evil, action: "error", path: evil, device: evil, detail: evil }]);
    api.listDriveFolders.mockResolvedValue([{ id: "x", name: evil, owner: evil, can_edit: true }]);
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    await click("[data-tab='activity']");
    await click("[data-tab='devices']");
    await click("[data-tab='folders']");
    await click("#add-pair");
    expect(root.querySelector("img")).toBeNull();
    expect(window.__pwned).toBeUndefined();
    expect(root.textContent).toContain("<img src=x");
  });
});

describe("UI-008 accessibility basics", () => {
  it("labels every input, names every button, and exposes tabs", async () => {
    const api = fakeApi(() => baseState({ pairs: [pair()] }));
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    for (const input of root.querySelectorAll("input")) {
      const labelled = input.labels?.length > 0 || input.getAttribute("aria-label");
      expect(labelled, `input #${input.id} needs a label`).toBeTruthy();
    }
    for (const b of root.querySelectorAll("button")) {
      expect((b.textContent || b.getAttribute("aria-label") || "").trim().length, b.outerHTML).toBeGreaterThan(0);
    }
    const tabs = root.querySelectorAll("[role='tab']");
    expect(tabs.length).toBe(7); // Home, Sync activity, Folders, Ownership, Conflicts, Devices, Settings
    expect($("[data-tab='home']").getAttribute("aria-selected")).toBe("true"); // opens on Home, like Drive
    await click("[data-tab='devices']");
    expect($("[data-tab='devices']").getAttribute("aria-selected")).toBe("true");
    expect($("[data-tab='folders']").getAttribute("aria-selected")).toBe("false");
    expect($("[role='dialog']").getAttribute("aria-modal")).toBe("true");
  });
});

describe("UI-017 the isolation frame is never visible", () => {
  it("our stylesheet hides Tauri's isolation iframe", async () => {
    const fs = await import("node:fs");
    const css = fs.readFileSync(new URL("../src/style.css", import.meta.url), "utf8");
    expect(css).toMatch(/#__tauri_isolation__\s*\{\s*display:\s*none\s*!important/);
  });
});

describe("UI-018 files transferring now", () => {
  const files = [
    { path: "Reels/2026/clip-01.mp4", upload: true, done: 31 * 1024 * 1024, total: 100 * 1024 * 1024 },
    { path: "cover.png", upload: false, done: 0, total: 2048 },
    ...Array.from({ length: 9 }, (_, i) => ({ path: `bulk/f${i}.jpg`, upload: true, done: 1, total: 10 })),
  ];
  const syncing = (progress) => pair({ status: { state: "syncing", last: {}, progress } });

  it("lists each file with direction, folder, bytes and its own bar", async () => {
    const progress = { stage: "transferring", done: 3, total: 40, bytes_done: 1, bytes_total: 2, active: 11, files };
    const api = fakeApi(() => baseState({ pairs: [syncing(progress)] }));
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    const rows = root.querySelectorAll(".xfer-list .xfer");
    expect(rows.length).toBe(8); // capped
    const clip = $("[data-file='Reels/2026/clip-01.mp4']");
    expect(clip.classList.contains("up")).toBe(true);
    expect(clip.querySelector(".xfer-name").textContent).toBe("clip-01.mp4");
    expect(clip.querySelector(".xfer-folder").textContent).toBe("Reels/2026");
    expect(clip.querySelector(".xfer-bytes").textContent).toBe("31 MB of 100 MB · 31%");
    expect(clip.querySelector("progress").getAttribute("value")).toBe("31");
    const cover = $("[data-file='cover.png']");
    expect(cover.classList.contains("down")).toBe(true);
    expect(cover.querySelector(".xfer-dir").getAttribute("aria-label")).toBe("Downloading");
    expect(cover.querySelector(".xfer-folder")).toBeNull();
    expect($(".xfer-more").textContent).toBe("+ 3 more files transferring");
  });

  it("shows no file list outside the transfer stage", async () => {
    const progress = { stage: "listing", done: 3, total: 10, bytes_done: 0, bytes_total: 0, active: 0, files: [] };
    const api = fakeApi(() => baseState({ pairs: [syncing(progress)] }));
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    expect(root.querySelector(".xfer-list")).toBeNull();
  });
});

describe("UI-019 conflict review", () => {
  const conflict = (over = {}) => ({
    id: "c1",
    time_ms: Date.now() - 60_000,
    pair: "Media-Assets",
    path: "Reels/2026/clip.mp4",
    kept_from: "ACER-ASPIRE-15",
    other_from: "My Mac",
    current: { size: 2 * 1024 * 1024, modified_ms: 1_796_740_000_000 },
    other: { size: 1024 * 1024, modified_ms: 1_796_730_000_000 },
    ...over,
  });

  it("shows a count on the Conflicts tab only when there are some", async () => {
    let n = 26;
    const api = fakeApi(() => baseState({ conflicts: n }));
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    expect(visible("#conflict-badge")).toBe(true);
    expect($("#conflict-badge").textContent).toBe("26");
    n = 0;
    await app.refresh();
    expect(visible("#conflict-badge")).toBe(false);
  });

  it("lists both versions and resolves with the chosen action", async () => {
    const api = fakeApi(() => baseState({ conflicts: 2 }));
    api.getConflicts.mockResolvedValue([conflict(), conflict({ id: "c2", path: "a.txt", current: null })]);
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    await click("[data-tab='conflicts']");
    const card = $("[data-conflict='c1']");
    expect(card.querySelector(".conflict-name").textContent).toBe("clip.mp4");
    expect(card.textContent).toContain("Media-Assets › Reels › 2026");
    expect(card.querySelector(".version.newer").textContent).toContain("From ACER-ASPIRE-15");
    expect(card.querySelector(".version.newer").textContent).toContain("2.0 MB");
    expect(card.querySelector(".version.older").textContent).toContain("From My Mac");
    expect($("[data-conflict='c2'] .version.newer").textContent).toContain("Not there anymore");

    await click("[data-conflict='c1'] [data-action='reveal-older']");
    expect(api.revealConflictFile).toHaveBeenCalledWith("c1", "older");
    await click("[data-conflict='c1'] [data-action='keep_newer']");
    expect(api.resolveConflict).toHaveBeenLastCalledWith("c1", "keep_newer");
    await click("[data-conflict='c1'] [data-action='keep_both']");
    expect(api.resolveConflict).toHaveBeenLastCalledWith("c1", "keep_both");
    await click("[data-conflict='c1'] [data-action='keep_older']");
    expect(api.confirm).toHaveBeenCalled();
    expect(api.resolveConflict).toHaveBeenLastCalledWith("c1", "keep_older");
  });

  it("asks before putting an older version back", async () => {
    const api = fakeApi(() => baseState({ conflicts: 1 }));
    api.getConflicts.mockResolvedValue([conflict()]);
    api.confirm.mockReturnValue(false);
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    await click("[data-tab='conflicts']");
    await click("[data-conflict='c1'] [data-action='keep_older']");
    await click("#keep-all-newer");
    expect(api.resolveConflict).not.toHaveBeenCalled();
    expect(api.resolveAllConflicts).not.toHaveBeenCalled();
  });

  it("keeps the newer version of all at once", async () => {
    const api = fakeApi(() => baseState({ conflicts: 1 }));
    api.getConflicts.mockResolvedValue([conflict()]);
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    await click("[data-tab='conflicts']");
    await click("#keep-all-newer");
    expect(api.resolveAllConflicts).toHaveBeenCalledWith("keep_newer");
  });

  it("says when there is nothing to review", async () => {
    const api = fakeApi(() => baseState());
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    await click("[data-tab='conflicts']");
    expect($("#conflicts").textContent).toContain("No conflicts to review");
    expect($("#keep-all-newer").disabled).toBe(true);
  });
});

describe("OWN-015 ownership tab", () => {
  const job = (over = {}) => ({
    id: "j1",
    direction: "send",
    scope: "everything",
    root_id: "fid",
    root_name: "Clients",
    email: "bob@gmail.com",
    created_ms: 1,
    status: "waiting",
    next_at_ms: Date.now() + 9 * 60_000,
    found: 2600,
    left: 600,
    done: 2000,
    skipped: 3,
    failed: 0,
    failures: [],
    batches: 2,
    last_error: null,
    ...over,
  });

  it("gives a folder away: owned folders only, email and scope confirmed", async () => {
    const api = fakeApi(() => baseState());
    api.listDriveFolders.mockResolvedValue([
      { id: "theirs", name: "Theirs", owner: "carol@gmail.com", can_edit: true },
      { id: "fid", name: "Clients", owner: "me", can_edit: true },
    ]);
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    await click("[data-tab='ownership']");
    await click("#own-give");
    expect($("#add-title").textContent).toBe("Choose a folder you own to give away");
    await click("#remote-list [data-folder='root']");
    root.querySelector("#remote-list [data-folder='theirs']").click();
    await flush();
    await click("#add-next");
    expect($("#add-error").textContent).toContain("don't own");
    expect(visible("#choice-dialog")).toBe(false);

    root.querySelector("#remote-list [data-folder='fid']").click();
    await flush();
    await click("#add-next");
    expect(visible("#add-dialog")).toBe(false);
    expect(visible("#choice-dialog")).toBe(true);
    expect($("#choice-title").textContent).toBe('Give "Clients" to someone');
    expect($("#choice-body").textContent).toContain("folder only, or of the folder and all its subfolders and files");
    expect($("#choice-body").textContent).toContain("batches of 1000");
    // The server checks the email; its error shows in the dialog, which stays open.
    api.startTransfer.mockRejectedValueOnce(new Error("Enter the new owner's Google email address."));
    await click("[data-choice='everything']");
    expect($("#choice-error").textContent).toContain("email");
    expect(visible("#choice-dialog")).toBe(true);
    type("#own-email", "bob@gmail.com");
    await click("[data-choice='everything']");
    expect(api.startTransfer).toHaveBeenLastCalledWith("a1", "fid", "bob@gmail.com", "everything");
    expect(visible("#choice-dialog")).toBe(false);
  });

  it("accepts an offer for the folder only, or cancels", async () => {
    const api = fakeApi(() => baseState());
    api.listIncoming.mockResolvedValue([{ id: "off1", name: "Photos", from: "alice@gmail.com", folder_pending: true }]);
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    await click("[data-tab='ownership']");
    expect($("[data-offer='off1']").textContent).toContain("From alice@gmail.com");
    await click("[data-offer='off1'] [data-action='accept']");
    expect($("#choice-title").textContent).toBe('Accept "Photos" from alice@gmail.com');
    expect($("#choice-body").textContent).toContain("this folder only, or of the folder and all its subfolders and files");
    await click("[data-choice='cancel']");
    expect(api.acceptTransfer).not.toHaveBeenCalled();
    await click("[data-offer='off1'] [data-action='accept']");
    await click("[data-choice='folder_only']");
    expect(api.acceptTransfer).toHaveBeenCalledWith("a1", "off1", "folder_only", "alice@gmail.com");
  });

  it("shows each transfer's progress, next batch and controls", async () => {
    const api = fakeApi(() => baseState());
    api.getOwnership.mockResolvedValue({
      batch: 1000,
      wait_min: 10,
      jobs: [
        job(),
        job({ id: "j2", direction: "accept", email: "alice@gmail.com", status: "done", left: 0, done: 40, failed: 2, failures: [{ name: "x.pdf", reason: "permission denied" }] }),
        job({ id: "j3", status: "paused", last_error: "Sign in to Google again to continue" }),
      ],
    });
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    await click("[data-tab='ownership']");
    const w = $("[data-job='j1']");
    expect(w.textContent).toContain('Giving "Clients" to bob@gmail.com');
    expect(w.textContent).toContain("2,000 of 2,600 requests sent");
    expect(w.textContent).toContain("next batch at");
    expect(w.querySelector("progress").getAttribute("value")).toBe("2000");
    expect($("[data-job='j2']").textContent).toContain('Accepting "Clients" from alice@gmail.com');
    expect($("[data-job='j2'] details").textContent).toContain("x.pdf: permission denied");
    expect($("[data-job='j3']").textContent).toContain("Sign in to Google again");

    await click("[data-job='j1'] [data-action='pause']");
    expect(api.ownershipJobAction).toHaveBeenLastCalledWith("j1", "pause");
    await click("[data-job='j3'] [data-action='resume']");
    expect(api.ownershipJobAction).toHaveBeenLastCalledWith("j3", "resume");
    await click("[data-job='j2'] [data-action='remove']");
    expect(api.ownershipJobAction).toHaveBeenLastCalledWith("j2", "remove");
    expect($("[data-job='j2'] [data-action='cancel']")).toBeNull();
    expect($("#own-intro").textContent).toContain("one file at a time");
  });
});

describe("UI-020 Google Drive-style layout", () => {
  const MB = 1024 * 1024;
  const transferring = (over = {}) => ({
    stage: "transferring",
    done: 100,
    total: 2213,
    bytes_done: 600 * MB,
    bytes_total: 4000 * MB,
    active: 3,
    files: [
      { path: "Shoot/A30A1703.jpg", upload: true, done: 1.2 * MB, total: 5.5 * MB },
      { path: "Shoot/A30A1970.jpg", upload: true, done: 1.7 * MB, total: 4.6 * MB },
      { path: "Shoot/A30A1840.jpg", upload: false, done: 1.5 * MB, total: 7.6 * MB },
      { path: "Shoot/A30A1846.jpg", upload: true, done: 2 * MB, total: 3.2 * MB },
    ],
    queued: Array.from({ length: 40 }, (_, i) => ({ path: `Later/IMG_${i}.jpg`, upload: true, done: 0, total: 4 * MB })),
    ...over,
  });
  const syncingPair = (progress, over = {}) => pair({ status: { state: "syncing", last: {}, last_sync_ms: null, last_error: null, progress }, ...over });

  it("Home shows the sync status, the top three files and what needs attention", async () => {
    const api = fakeApi(() => baseState({ pairs: [syncingPair(transferring())] }));
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    expect(visible("#tab-home")).toBe(true);
    expect($("#tab-home .status-title").textContent).toBe("Syncing…");
    expect($("#tab-home .status-sub").textContent).toContain("2,113 files");
    const rows = root.querySelectorAll("#home-files [data-xfer]");
    expect(rows.length).toBe(3);
    expect(rows[0].textContent).toContain("A30A1703.jpg");
    expect(rows[0].textContent).toMatch(/5\.5 MB, 2\d% uploaded/);
    expect(rows[2].textContent).toContain("downloaded");
    expect(rows[0].querySelector("svg.ring").getAttribute("aria-label")).toMatch(/% uploaded/);
    expect($("#home-attention").textContent).toContain("You're all caught up!");
    await click("#home-view-all");
    expect(visible("#tab-activity")).toBe(true);
  });

  it("shows errors like Drive's yellow banner and lists them under attention", async () => {
    const api = fakeApi(() => baseState({ conflicts: 2, pairs: [pair()] })); // pair() is in error
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    expect($("#tab-home [data-action='view-errors']").textContent).toContain("1 error");
    expect($("#home-attention").textContent).toContain("2 conflicts to review");
    expect($("#home-attention").textContent).toContain("Safety stop");
    await click("#tab-home [data-action='view-errors']");
    expect(visible("#tab-folders")).toBe(true);
  });

  it("estimates time left from the transfer speed", async () => {
    expect(etaText(600 * MB, 1 * MB)).toBe("10 minutes left");
    expect(etaText(10 * MB, 1 * MB)).toBe("less than a minute left");
    expect(etaText(7200 * MB, 1 * MB)).toBe("about 2 hours left");
    expect(etaText(100, 0)).toBe("");
  });

  it("Sync activity lists moving and waiting files with Drive-style paging", async () => {
    const api = fakeApi(() => baseState({ pairs: [syncingPair(transferring())] }));
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    await click("[data-tab='activity']");
    let rows = root.querySelectorAll("#sa-rows tr");
    expect(rows.length).toBe(25);
    expect($("#sa-info").textContent).toBe("1–25 of 44");
    expect(rows[0].textContent).toContain("A30A1703.jpg");
    expect(rows[0].querySelector(".num").textContent).toBe("5.5 MB");
    expect(rows[4].textContent).toContain("Upload will begin shortly");
    expect(rows[4].querySelector("svg.ring.waiting")).not.toBeNull();
    expect($("#sa-prev").disabled).toBe(true);
    await click("#sa-next");
    expect($("#sa-info").textContent).toBe("26–44 of 44");
    expect($("#sa-next").disabled).toBe(true);
    $("#sa-size").value = "50";
    $("#sa-size").dispatchEvent(new Event("change"));
    rows = root.querySelectorAll("#sa-rows tr");
    expect(rows.length).toBe(44);
    // The history table is still below.
    expect($("#events")).not.toBeNull();
  });

  it("pauses and resumes all syncing from the top bar", async () => {
    let paused = false;
    const api = fakeApi(() => baseState({ paused }));
    api.setPaused.mockImplementation(async (p) => {
      paused = p;
    });
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    expect($("#pause-all").getAttribute("aria-label")).toBe("Pause syncing");
    await click("#pause-all");
    expect(api.setPaused).toHaveBeenLastCalledWith(true);
    expect($("#pause-all").getAttribute("aria-label")).toBe("Resume syncing");
    expect($("#tab-home .status-title").textContent).toBe("Paused");
    await click("#pause-all");
    expect(api.setPaused).toHaveBeenLastCalledWith(false);
  });

  it("account menu shows the name, storage, add account, disconnect and legal links", async () => {
    const api = fakeApi(() => baseState());
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    expect($("#avatar").textContent).toBe("M");
    expect(visible("#account-menu")).toBe(false);
    await click("#avatar");
    expect(visible("#account-menu")).toBe(true);
    expect($("#menu-hello").textContent).toBe("Hi, Mozadik Trueman!");
    expect($("#storage-text").textContent).toBe("9% of 5.0 TB used");
    await click("#manage-storage");
    expect(api.openStorage).toHaveBeenCalledWith("a1");
    expect($("#account-menu #add-account-btn")).not.toBeNull();
    expect($("#account-menu #disconnect")).not.toBeNull();
    expect($("#account-menu #legal-privacy")).not.toBeNull();
    expect($("#account-menu #legal-terms")).not.toBeNull();
    // Quit and Sync now are no longer in the popup (Quit lives in Settings).
    expect($("#account-menu #quit")).toBeNull();
    expect($("#account-menu #logout")).toBeNull();
    expect($("#sync-now")).toBeNull();
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    expect(visible("#account-menu")).toBe(false);
  });

  it("searches folders and files from the top bar", async () => {
    const api = fakeApi(() => baseState({ pairs: [syncingPair(transferring()), pair({ id: "p2", remote_name: "Taxes", local_path: "/home/u/Taxes" })] }));
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    type("#global-search", "a30a19");
    $("#global-search").dispatchEvent(new Event("input"));
    await flush();
    expect(visible("#tab-activity")).toBe(true);
    expect(root.querySelectorAll("#sa-rows tr").length).toBe(1);
    expect($("#sa-rows").textContent).toContain("A30A1970.jpg");
    type("#global-search", "taxes");
    $("#global-search").dispatchEvent(new Event("input"));
    expect(root.querySelectorAll("#pairs [data-pair]").length).toBe(1);
    expect($("#pairs [data-pair]").dataset.pair).toBe("p2");
  });

  it("quick links and the sidebar's Add folder button", async () => {
    const api = fakeApi(() => baseState());
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    await click("#ql-drive");
    expect(api.openDrive).toHaveBeenCalledWith(null, "a1");
    await click("#ql-give");
    expect(visible("#tab-ownership")).toBe(true);
    await click("#add-pair");
    expect(visible("#add-dialog")).toBe(true);
  });
});

describe("UI-021 Home status icon and no stray 'null'", () => {
  const listing = { stage: "listing", done: 2043, total: 2044, bytes_done: 0, bytes_total: 0, active: 0, files: [], queued: [] };
  const syncing = (over = {}) => pair({ status: { state: "syncing", last: {}, last_sync_ms: null, last_error: null, progress: listing }, ...over });
  const upToDate = () => pair({ status: { state: "idle", last: {}, last_sync_ms: 1_796_472_000_000, last_error: null } });
  const tone = () => $("#tab-home .status-line").dataset.tone;

  it("never prints 'null' in the status card or the conflicts list", async () => {
    const api = fakeApi(() => baseState({ pairs: [syncing()] }));
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    expect($("#tab-home .status-sub").textContent).toContain("2,043 of 2,044 folders");
    expect($("#tab-home").textContent).not.toContain("null");
    await click("[data-tab='conflicts']");
    expect($("#tab-conflicts").textContent).not.toContain("null");
  });

  it("is blue when idle, green while syncing, red while conflicts wait", async () => {
    let s = baseState({ pairs: [upToDate()] });
    const api = fakeApi(() => s);
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    expect(tone()).toBe("idle");
    expect($("#tab-home .status-ico.spin")).toBeNull();

    s = baseState({ pairs: [syncing()] });
    await app.refresh();
    expect(tone()).toBe("syncing");
    expect($("#tab-home .status-ico.spin")).not.toBeNull();

    s = baseState({ conflicts: 3, pairs: [syncing()] });
    await app.refresh();
    expect(tone()).toBe("conflict");
    expect($("#tab-home .status-ico.spin")).not.toBeNull(); // still turning while it syncs
    expect($("#tab-home .status-sub").textContent).toContain("3 conflicts to resolve");

    s = baseState({ conflicts: 1, pairs: [upToDate()] });
    await app.refresh();
    expect(tone()).toBe("conflict");
    expect($("#tab-home .status-sub").textContent).toContain("1 conflict to resolve");

    s = baseState({ conflicts: 1, paused: true, pairs: [upToDate()] });
    await app.refresh();
    expect(tone()).toBe("pause");
  });
});

describe("OWN-017 / OWN-018 left-out items and Send again", () => {
  const done = (over = {}) => ({
    id: "j1",
    account_id: "a1",
    direction: "send",
    scope: "everything",
    root_id: "fid",
    root_name: "Transfer-Files",
    email: "alimaruf029@gmail.com",
    created_ms: 1,
    status: "done",
    next_at_ms: null,
    found: 7209,
    left: 0,
    done: 6017,
    skipped: 1192,
    left_out_listed: 1192,
    already_offered: 0,
    failed: 0,
    failures: [],
    batches: 7,
    last_error: null,
    ...over,
  });
  const items = (count) =>
    Array.from({ length: count }, (_, i) => ({
      id: `id${i}`,
      name: `file${i}.jpg`,
      is_folder: i === 0,
      owner: i % 2 ? "alimaruf029@gmail.com" : "carol@gmail.com",
      reason: i % 2 ? "already_theirs" : "not_yours",
    }));

  async function openTab(api) {
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    await click("[data-tab='ownership']");
  }

  it("lists the left-out items with their owner and why, 100 at a time, kept open across refreshes", async () => {
    const api = fakeApi(() => baseState());
    api.getOwnership.mockResolvedValue({ batch: 1000, wait_min: 10, jobs: [done()] });
    api.getLeftOut.mockResolvedValue(items(150));
    await openTab(api);
    const box = $("[data-job='j1'] [data-left-out='j1']");
    expect(box.querySelector("summary").textContent).toBe("1,192 items left out: see which and why");
    expect(api.getLeftOut).not.toHaveBeenCalled(); // loaded only when opened
    box.open = true;
    box.dispatchEvent(new Event("toggle"));
    await flush();
    expect(api.getLeftOut).toHaveBeenCalledWith("j1");
    const rows = () => root.querySelectorAll("[data-left-out='j1'] tbody tr");
    expect(rows().length).toBe(100);
    expect(rows()[0].textContent).toContain("file0.jpg (folder)");
    expect(rows()[0].textContent).toContain("Owned by carol@gmail.com");
    expect(rows()[1].textContent).toContain("Already owned by alimaruf029@gmail.com");
    await click("[data-left-out='j1'] [data-action='more-left-out']");
    expect(rows().length).toBe(150);
    expect($("[data-left-out='j1'] [data-action='more-left-out']")).toBeNull();

    await click("[data-left-out='j1'] [data-item='id3'] button");
    expect(api.openDriveItem).toHaveBeenCalledWith("id3", "a1");

    await click("[data-tab='home']");
    await click("[data-tab='ownership']");
    await flush();
    expect($("[data-left-out='j1']").open).toBe(true);
    expect(rows().length).toBe(150);
    expect(api.getLeftOut).toHaveBeenCalledTimes(1);
  });

  it("says when only part of the list was kept", async () => {
    const api = fakeApi(() => baseState());
    api.getOwnership.mockResolvedValue({ batch: 1000, wait_min: 10, jobs: [done({ skipped: 2500, left_out_listed: 2000 })] });
    api.getLeftOut.mockResolvedValue(items(2000));
    await openTab(api);
    const box = $("[data-left-out='j1']");
    box.open = true;
    box.dispatchEvent(new Event("toggle"));
    await flush();
    expect(box.textContent).toContain("Only the first 2,000 of 2,500 are listed.");
  });

  it("refreshing does not redraw an unchanged transfer, so the open list keeps its scroll position", async () => {
    // jsdom has no layout, so give elements a scrollTop that remembers its value.
    const saved = Object.getOwnPropertyDescriptor(Element.prototype, "scrollTop");
    const tops = new WeakMap();
    Object.defineProperty(Element.prototype, "scrollTop", {
      configurable: true,
      get() {
        return tops.get(this) || 0;
      },
      set(v) {
        tops.set(this, v);
      },
    });
    onTestFinished(() => {
      if (saved) Object.defineProperty(Element.prototype, "scrollTop", saved);
      else delete Element.prototype.scrollTop;
    });
    let jobs = [done(), done({ id: "j2", status: "running", done: 10, left: 5 })];
    const api = fakeApi(() => baseState());
    api.getOwnership.mockImplementation(async () => ({ batch: 1000, wait_min: 10, jobs }));
    api.getLeftOut.mockResolvedValue(items(300));
    await openTab(api);
    const card = $("[data-job='j1']");
    const box = $("[data-left-out='j1']");
    box.open = true;
    box.dispatchEvent(new Event("toggle"));
    await flush();
    const body = box.querySelector(".left-out-body");
    body.scrollTop = 420;
    body.dispatchEvent(new Event("scroll"));

    jobs = [done(), done({ id: "j2", status: "running", done: 11, left: 4 })];
    await app.refresh();
    await flush();
    expect($("[data-job='j1']")).toBe(card); // same element, not redrawn
    expect(body.isConnected).toBe(true);
    expect(body.scrollTop).toBe(420);
    expect($("[data-job='j2']").textContent).toContain("11"); // the running one did update

    // If the transfer itself changes, the redrawn list goes back to where it was.
    jobs = [done({ already_offered: 5 }), jobs[1]];
    await app.refresh();
    await flush();
    const redrawn = $("[data-left-out='j1'] .left-out-body");
    expect(redrawn).not.toBe(body);
    expect($("[data-left-out='j1']").open).toBe(true);
    expect(redrawn.scrollTop).toBe(420);
    expect(api.getLeftOut).toHaveBeenCalledTimes(1);
  });

  it("explains that transfers from before this version have no list", async () => {
    const api = fakeApi(() => baseState());
    api.getOwnership.mockResolvedValue({ batch: 1000, wait_min: 10, jobs: [done({ left_out_listed: 0 })] });
    api.getLeftOut.mockResolvedValue([]);
    await openTab(api);
    const box = $("[data-left-out='j1']");
    box.open = true;
    box.dispatchEvent(new Event("toggle"));
    await flush();
    expect(box.textContent).toContain("ran before GD Sync kept a list");
    expect(box.textContent).toContain("Send again");
    expect(box.querySelector("table")).toBeNull();
  });

  it("shows no list when nothing was left out, and none while still scanning", async () => {
    const api = fakeApi(() => baseState());
    api.getOwnership.mockResolvedValue({
      batch: 1000,
      wait_min: 10,
      jobs: [done({ skipped: 0 }), done({ id: "j2", status: "scanning", skipped: 4 })],
    });
    await openTab(api);
    expect($("[data-left-out]")).toBeNull();
  });

  it("Send again asks first, then starts a new transfer; only finished transfers offer it", async () => {
    const api = fakeApi(() => baseState());
    api.getOwnership.mockResolvedValue({
      batch: 1000,
      wait_min: 10,
      jobs: [
        done({ already_offered: 6017, done: 12 }),
        done({ id: "j2", status: "running", left: 10 }),
        done({ id: "j3", direction: "accept", status: "cancelled", email: "alice@gmail.com" }),
      ],
    });
    await openTab(api);
    expect($("[data-job='j1']").textContent).toContain("12 requests sent · 6,017 already offered · 1,192 left out");
    expect($("[data-job='j2'] [data-action='again']")).toBeNull();
    expect($("[data-job='j3'] [data-action='again']").textContent).toBe("Accept again");
    const again = $("[data-job='j1'] [data-action='again']");
    expect(again.textContent).toBe("Send again");

    api.confirm.mockReturnValueOnce(false);
    await click("[data-job='j1'] [data-action='again']");
    expect(api.runTransferAgain).not.toHaveBeenCalled();
    expect(api.confirm.mock.calls.at(-1)[0]).toContain("Nothing is sent twice");
    await click("[data-job='j1'] [data-action='again']");
    expect(api.runTransferAgain).toHaveBeenCalledWith("j1");
    expect(api.getOwnership.mock.calls.length).toBeGreaterThan(1);
  });
});

describe("IGN-006 .gdsignore in the exceptions dialog", () => {
  async function open(api) {
    app = createApp(root, api, { pollMs: 0 });
    await app.refresh();
    await click('.pair [data-action="exceptions"]');
    await flush();
  }

  it("shows the folder's patterns and how many are in use", async () => {
    const api = fakeApi(() => baseState({ pairs: [pair()] }));
    api.getIgnoreFile.mockResolvedValue({ path: "/w/.gdsignore", exists: true, text: "*.tmp\ncache/\n", patterns: 2, template: "" });
    await open(api);
    expect(api.getIgnoreFile).toHaveBeenCalledWith("p1");
    expect($("#ign-text").value).toBe("*.tmp\ncache/\n");
    expect($("#ign-status").textContent).toBe("2 patterns in use.");
    expect(visible("#ign-template")).toBe(false);
  });

  it("a folder without one can start from the common-clutter template, then save", async () => {
    const api = fakeApi(() => baseState({ pairs: [pair()] }));
    await open(api);
    expect($("#ign-status").textContent).toBe("This folder has no .gdsignore yet.");
    expect(visible("#ign-template")).toBe(true);
    await click("#ign-template");
    expect($("#ign-text").value).toBe("# starter\n.DS_Store\n");
    expect(api.saveIgnoreFile).not.toHaveBeenCalled(); // nothing is saved by itself
    type("#ign-text", ".DS_Store\n*.tmp\n");
    await click("#ign-save");
    expect(api.saveIgnoreFile).toHaveBeenCalledWith("p1", ".DS_Store\n*.tmp\n");
    expect($("#ign-status").textContent).toBe("Saved. 2 patterns in use.");
    expect(visible("#ign-template")).toBe(false);
  });

  it("shows what went wrong when saving fails", async () => {
    const api = fakeApi(() => baseState({ pairs: [pair()] }));
    api.saveIgnoreFile.mockRejectedValueOnce(new Error("Keep .gdsignore under 64 KB."));
    await open(api);
    type("#ign-text", "x");
    await click("#ign-save");
    expect($("#ign-error").textContent).toBe("Keep .gdsignore under 64 KB.");
  });

  it("asks before closing with unsaved changes", async () => {
    const api = fakeApi(() => baseState({ pairs: [pair()] }));
    await open(api);
    type("#ign-text", "*.bak\n");
    api.confirm.mockReturnValueOnce(true);
    await click("#ex-close");
    expect(api.saveIgnoreFile).toHaveBeenCalledWith("p1", "*.bak\n");
    expect(visible("#ex-dialog")).toBe(false);

    await click('.pair [data-action="exceptions"]');
    await flush();
    type("#ign-text", "*.old\n");
    api.confirm.mockReturnValueOnce(false);
    await click("#ex-close");
    expect(api.saveIgnoreFile).toHaveBeenCalledTimes(1); // not saved when declined
    expect(visible("#ex-dialog")).toBe(false);
  });

  it("opens the file in the system's text editor, saving edits first", async () => {
    const api = fakeApi(() => baseState({ pairs: [pair()] }));
    await open(api);
    await click("#ign-open");
    expect(api.saveIgnoreFile).not.toHaveBeenCalled(); // nothing typed: Rust creates it from the template
    expect(api.openIgnoreFile).toHaveBeenCalledWith("p1");
    type("#ign-text", "*.log\n");
    await click("#ign-open");
    expect(api.saveIgnoreFile).toHaveBeenCalledWith("p1", "*.log\n");
    expect(api.openIgnoreFile).toHaveBeenCalledTimes(2);
  });
});
