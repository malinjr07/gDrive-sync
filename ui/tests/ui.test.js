// UI tests. IDs refer to docs/test-catalogue.md.
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { createApp, progressText, fmtBytes } from "../src/app.js";

const flush = () => new Promise((r) => setTimeout(r, 0));

function baseState(over = {}) {
  return {
    version: "0.1.0",
    has_client: true,
    signed_in: true,
    email: "me@gmail.com",
    device: { id: "abc", name: "ubuntu-pc" },
    settings: { recovery_path: "/home/u/.local/share/gd-sync/Recovery", retention_days: 30, interval_secs: 30, parallel_files: 30, parallel_mb: 100, autostart: false },
    pairs: [],
    devices: [{ name: "ubuntu-pc", files: 0, last_sync_ms: null, this: true }],
    ...over,
  };
}

function fakeApi(state) {
  return {
    getState: vi.fn(async () => state()),
    login: vi.fn(async () => {}),
    logout: vi.fn(async () => {}),
    listDriveFolders: vi.fn(async () => []),
    searchDriveFolders: vi.fn(async () => []),
    resolveDriveFolder: vi.fn(async () => null),
    pickLocalFolder: vi.fn(async () => "/home/u/Work"),
    pickRecoveryFolder: vi.fn(async () => "/home/u/Rec"),
    addPair: vi.fn(async () => ({})),
    togglePair: vi.fn(async () => {}),
    removePair: vi.fn(async () => {}),
    syncNow: vi.fn(async () => {}),
    saveSettings: vi.fn(async () => {}),
    setAutostart: vi.fn(async () => {}),
    getActivity: vi.fn(async () => []),
    openPath: vi.fn(async () => {}),
    quit: vi.fn(async () => {}),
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
    expect(api.listDriveFolders).toHaveBeenCalledWith("root");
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
    expect(api.addPair).toHaveBeenCalledWith("fid", "/home/u/Work"); // UI-004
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
    expect(api.listDriveFolders).toHaveBeenLastCalledWith("shared");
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
    expect(api.listDriveFolders).toHaveBeenLastCalledWith("drives");
    expect($("#remote-list").textContent).toContain("Team Drive");
    await click("#current-location .crumb"); // back to All locations
    await click("#remote-list [data-folder='computers']");
    expect(api.listDriveFolders).toHaveBeenLastCalledWith("computers");
    root.querySelector("#remote-list [data-folder='c1']").dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    await flush();
    await flush();
    expect(api.listDriveFolders).toHaveBeenLastCalledWith("c1");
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
    expect(api.listDriveFolders).toHaveBeenLastCalledWith("recent");
    await click("[data-source='starred']");
    expect(api.listDriveFolders).toHaveBeenLastCalledWith("starred");
    await click("#folder-search-toggle");
    type("#folder-search", "2026");
    $("#folder-search").dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await flush();
    await flush();
    expect(api.searchDriveFolders).toHaveBeenCalledWith("2026");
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
    expect(tabs.length).toBe(4);
    await click("[data-tab='devices']");
    expect($("[data-tab='devices']").getAttribute("aria-selected")).toBe("true");
    expect($("[data-tab='folders']").getAttribute("aria-selected")).toBe("false");
    expect($("[role='dialog']").getAttribute("aria-modal")).toBe("true");
  });
});
