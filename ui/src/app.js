// GD Sync settings window. Every piece of text from Drive, the file system or
// Rust is inserted with textContent, never as HTML (SEC-007).

const STATE_LABELS = {
  idle: "Up to date",
  syncing: "Syncing…",
  error: "Needs attention",
  paused: "Paused",
  waiting: "Waiting",
  missing: "Folder missing",
};

const ACTION_LABELS = {
  upload: "Uploaded",
  download: "Downloaded",
  conflict: "Conflict",
  recover: "Saved to recovery",
  trash: "Moved to Drive trash",
  mkdir: "Created folder",
  error: "Error",
  warn: "Skipped",
  cleanup: "Cleaned recovery folder",
  signin: "Signed in",
  missing: "Folder missing, paused",
  resumed: "Mirroring resumed",
};

const TABS = ["folders", "devices", "activity", "settings"];

function el(tag, attrs = {}, ...kids) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (v === undefined || v === null || v === false) continue;
    if (k === "class") e.className = v;
    else if (k === "text") e.textContent = v;
    else if (k.startsWith("on")) e.addEventListener(k.slice(2), v);
    else e.setAttribute(k, v === true ? "" : String(v));
  }
  for (const kid of kids.flat()) {
    if (kid === null || kid === undefined || kid === false) continue;
    e.append(kid instanceof Node ? kid : document.createTextNode(String(kid)));
  }
  return e;
}

const message = (err) => (err && err.message) || String(err);

function ago(ms) {
  if (!ms) return "never";
  const s = Math.round((Date.now() - ms) / 1000);
  if (s < 5) return "just now";
  if (s < 60) return `${s} s ago`;
  if (s < 3600) return `${Math.round(s / 60)} min ago`;
  if (s < 86400) return `${Math.round(s / 3600)} h ago`;
  return new Date(ms).toLocaleString();
}

const UNITS = ["B", "KB", "MB", "GB", "TB"];
export function fmtBytes(n) {
  let v = Number(n) || 0;
  let i = 0;
  while (v >= 1024 && i < UNITS.length - 1) {
    v /= 1024;
    i += 1;
  }
  return `${i === 0 ? v : v.toFixed(v < 10 ? 1 : 0)} ${UNITS[i]}`;
}

// Status line for a running sync (UI-014).
export function progressText(p) {
  if (!p) return "";
  const n = (x) => Number(x || 0).toLocaleString();
  switch (p.stage) {
    case "scanning":
      return "Looking at files on this computer…";
    case "listing":
      return `Reading the Drive folder (${n(p.done)} of ${n(p.total)} folders so far)`;
    case "folders":
      return `Creating folders on Drive (${n(p.done)} of ${n(p.total)})`;
    case "checking":
      return `Comparing files (${n(p.done)} of ${n(p.total)})`;
    case "transferring": {
      const left = Math.max(0, (p.bytes_total || 0) - (p.bytes_done || 0));
      return `Transferring ${n(p.done)} of ${n(p.total)} files · ${fmtBytes(left)} left · ${n(p.active)} running`;
    }
    default:
      return "";
  }
}

function progressFraction(p) {
  if (!p || !p.total) return null;
  if (p.stage === "transferring" && p.bytes_total) return Math.min(1, (p.bytes_done || 0) / p.bytes_total);
  return Math.min(1, p.done / p.total);
}

export const PAGE_SIZES = [50, 100, 300];

function field(labelText, input, hint) {
  return el("div", { class: "field" }, el("label", {}, el("span", { class: "label", text: labelText }), input), hint ? el("p", { class: "hint", text: hint }) : null);
}

// Small inline icons (Material-style paths), built as DOM nodes so no HTML is parsed.
const ICONS = {
  folder: "M10 4H4c-1.1 0-2 .9-2 2v12c0 1.1.9 2 2 2h16c1.1 0 2-.9 2-2V8c0-1.1-.9-2-2-2h-8l-2-2z",
  drive: "M19 3H5c-1.1 0-2 .9-2 2v14c0 1.1.9 2 2 2h14c1.1 0 2-.9 2-2V5c0-1.1-.9-2-2-2zm-7 3 5 8H7l5-8zm-5 10h10v2H7v-2z",
  drives: "M4 5h16v4H4V5zm0 6h16v8H4v-8zm3 2v4h2v-4H7zm4 0v4h6v-4h-6z",
  computer: "M20 18c1.1 0 2-.9 2-2V6c0-1.1-.9-2-2-2H4c-1.1 0-2 .9-2 2v10c0 1.1.9 2 2 2H0v2h24v-2h-4zM4 6h16v10H4V6z",
  people: "M16 11c1.66 0 3-1.34 3-3s-1.34-3-3-3-3 1.34-3 3 1.34 3 3 3zm-8 0c1.66 0 3-1.34 3-3S9.66 5 8 5 5 6.34 5 8s1.34 3 3 3zm0 2c-2.33 0-7 1.17-7 3.5V19h14v-2.5C15 14.17 10.33 13 8 13zm8 0c-.29 0-.62.02-.97.05C16.19 13.89 17 15.02 17 16.5V19h6v-2.5c0-2.33-4.67-3.5-7-3.5z",
  places: "M4 6H2v14c0 1.1.9 2 2 2h14v-2H4V6zm16-4H8c-1.1 0-2 .9-2 2v12c0 1.1.9 2 2 2h12c1.1 0 2-.9 2-2V4c0-1.1-.9-2-2-2z",
  search: "M15.5 14h-.79l-.28-.27A6.47 6.47 0 0 0 16 9.5 6.5 6.5 0 1 0 9.5 16c1.61 0 3.09-.59 4.23-1.57l.27.28v.79l5 4.99L20.49 19l-4.99-5zm-6 0C7.01 14 5 11.99 5 9.5S7.01 5 9.5 5 14 7.01 14 9.5 11.99 14 9.5 14z",
};

function icon(name) {
  const NS = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(NS, "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("class", `ico ico-${name}`);
  svg.setAttribute("aria-hidden", "true");
  const path = document.createElementNS(NS, "path");
  path.setAttribute("d", ICONS[name] || ICONS.folder);
  svg.append(path);
  return svg;
}

export function createApp(root, api, { pollMs = 5000 } = {}) {
  let state = null;
  let settingsLoaded = false;
  let loggingIn = false;
  let timer = null;
  // `relocate`: the pair whose missing Drive folder is being located (step 1 only).
  const add = { source: "all", stack: [], chosen: null, step: 1, relocate: null };

  // ---------- static layout ----------
  const account = el("span", { id: "account", class: "muted" });
  const syncNowBtn = el("button", { id: "sync-now", class: "btn", hidden: true, onclick: () => run(api.syncNow) }, "Sync now");
  const header = el("header", { class: "top" }, el("div", { class: "brand" }, "GD Sync ", el("span", { id: "version", class: "muted" })), el("div", { class: "top-right" }, account, syncNowBtn));

  const loginMsg = el("p", { id: "login-msg", class: "muted", role: "status" });
  const noClient = el("p", {
    id: "no-client",
    class: "err",
    role: "alert",
    hidden: true,
    text: "This copy of GD Sync has no Google OAuth client. Put GOOGLE_CLIENT_ID and GOOGLE_CLIENT_SECRET in the .env file (see README → Google setup) and restart the app.",
  });
  const loginBtn = el("button", { id: "login", class: "btn primary big", onclick: login }, "Sign in with Google");
  const signin = el(
    "section",
    { id: "signin", class: "card center", hidden: true },
    el("h2", { text: "Welcome to GD Sync" }),
    el("p", { text: "Mirror Google Drive folders to this computer, both ways, on every computer you use." }),
    loginBtn,
    loginMsg,
    noClient,
  );

  const tabButtons = TABS.map((t) =>
    el("button", { class: "tab", role: "tab", "data-tab": t, "aria-selected": t === "folders" ? "true" : "false", "aria-controls": `tab-${t}`, onclick: () => showTab(t) }, t[0].toUpperCase() + t.slice(1)),
  );
  const tablist = el("nav", { class: "tabs", role: "tablist", "aria-label": "Sections" }, tabButtons);

  const pairsBox = el("div", { id: "pairs" });
  const foldersTab = el(
    "section",
    { id: "tab-folders", role: "tabpanel" },
    el("div", { class: "row-between" }, el("h2", { text: "Mirrored folders" }), el("button", { id: "add-pair", class: "btn primary", onclick: () => openAdd() }, "Add folder")),
    el("p", { class: "muted", text: "Each Google Drive folder is mirrored to a folder on this computer. Mirror the same Drive folder on your other computers to keep them all in step." }),
    pairsBox,
  );

  const devicesBody = el("tbody", { id: "devices" });
  const devicesTab = el(
    "section",
    { id: "tab-devices", role: "tabpanel", hidden: true },
    el("h2", { text: "Devices" }),
    el("p", { class: "muted", text: "Every upload records which computer made it. These are the devices that last synced files in your mirrored folders." }),
    el("table", { class: "grid" }, el("thead", {}, el("tr", {}, el("th", { text: "Device" }), el("th", { text: "Files last synced" }), el("th", { text: "Last sync" }))), devicesBody),
  );

  const eventsBody = el("tbody", { id: "events" });
  const act = { page: 0, size: loadPageSize(), total: 0 };
  const pageSizeSel = el(
    "select",
    { id: "act-size", "aria-label": "Rows per page", onchange: () => setPageSize(Number(pageSizeSel.value)) },
    ...PAGE_SIZES.map((n) => el("option", { value: String(n), selected: n === act.size }, String(n))),
  );
  const pageInfo = el("span", { id: "act-info", class: "muted", "aria-live": "polite" });
  const prevBtn = el("button", { id: "act-prev", class: "btn small", onclick: () => goPage(act.page - 1) }, "‹ Previous");
  const nextBtn = el("button", { id: "act-next", class: "btn small", onclick: () => goPage(act.page + 1) }, "Next ›");
  const pager = el(
    "div",
    { id: "act-pager", class: "pager" },
    el("label", { class: "inline" }, el("span", { class: "muted", text: "Rows per page" }), pageSizeSel),
    pageInfo,
    el("div", { class: "inline" }, prevBtn, nextBtn),
  );
  const activityTab = el(
    "section",
    { id: "tab-activity", role: "tabpanel", hidden: true },
    el("h2", { text: "Activity" }),
    el("table", { class: "grid" }, el("thead", {}, el("tr", {}, ...["Time", "Folder", "What happened", "File", "From device"].map((h) => el("th", { text: h })))), eventsBody),
    pager,
  );

  const sDevice = el("input", { id: "s-device", maxlength: "60" });
  const sRecovery = el("input", { id: "s-recovery" });
  const sRetention = el("input", { id: "s-retention", type: "number", min: "0", max: "3650" });
  const sInterval = el("input", { id: "s-interval", type: "number", min: "10", max: "3600" });
  const sParFiles = el("input", { id: "s-par-files", type: "number", min: "1", max: "100" });
  const sParMb = el("input", { id: "s-par-mb", type: "number", min: "1", max: "4096" });
  const sAutostart = el("input", { id: "s-autostart", type: "checkbox" });
  const settingsMsg = el("span", { id: "settings-msg", class: "muted", role: "status" });
  const settingsTab = el(
    "section",
    { id: "tab-settings", role: "tabpanel", hidden: true },
    el("h2", { text: "Settings" }),
    field("This device's name", sDevice, "Shown on other devices and used in recovery folder names."),
    el(
      "div",
      { class: "field" },
      el("label", {}, el("span", { class: "label", text: "Recovery folder" }), sRecovery),
      el(
        "div",
        { class: "inline" },
        el("button", { id: "pick-recovery", class: "btn", onclick: pickRecovery }, "Browse…"),
        el("button", { id: "open-recovery", class: "btn", onclick: () => run(() => api.openPath(sRecovery.value)) }, "Open"),
      ),
      el("p", { class: "hint", text: "When two computers change the same file, the newest version wins. The other version is saved here in a folder named PCNAME-YYYY-MM-DD, with the time it was synced in its file name. Files deleted on Drive are also kept here." }),
    ),
    field("Keep recovered files for (days)", sRetention, "0 keeps them forever."),
    field("Check for changes every (seconds)", sInterval),
    el(
      "div",
      { class: "two-col" },
      field("Files transferred at the same time", sParFiles),
      field("…or up to this much data at once (MB)", sParMb),
    ),
    el("p", { class: "hint", text: "Uploads and downloads run in parallel: always this many files at once, and more small files while the data in flight stays under the MB limit (whichever allows more). At most 100 at once." }),
    el("label", { class: "check" }, sAutostart, " Start GD Sync when I log in (it runs in the system tray)"),
    el("div", { class: "inline" }, el("button", { id: "save-settings", class: "btn primary", onclick: saveSettings }, "Save settings"), settingsMsg),
    el("hr"),
    el(
      "div",
      { class: "inline" },
      el("button", { id: "logout", class: "btn", onclick: logout }, "Sign out of Google"),
      el("button", { id: "quit", class: "btn danger", onclick: quit }, "Quit GD Sync"),
    ),
  );

  // Shown on every tab while a mirrored folder has gone missing (PAIR-009).
  const attention = el("button", { id: "attention", class: "attention", type: "button", hidden: true, onclick: () => showTab("folders") });
  const appBox = el("div", { id: "app", hidden: true }, attention, tablist, foldersTab, devicesTab, activityTab, settingsTab);

  // ---------- add-folder dialog (styled after Google Drive's "Move" dialog) ----------
  const PLACES = [
    { id: "root", name: "My Drive", icon: "drive", can_edit: true },
    { id: "drives", name: "Shared drives", icon: "drives", place: true },
    { id: "computers", name: "Computers", icon: "computer", place: true },
    { id: "shared", name: "Shared with me", icon: "people", place: true },
  ];
  const TAB_DEFS = [
    ["suggested", "Suggested"],
    ["starred", "Starred"],
    ["all", "All locations"],
  ];
  const locationChip = el("div", { id: "current-location", class: "loc-chip", "aria-live": "polite" });
  const sourceButtons = TAB_DEFS.map(([src, label]) =>
    el("button", { class: "dtab", "data-source": src, "aria-pressed": "false", onclick: () => setSource(src) }, label),
  );
  const searchInput = el("input", {
    id: "folder-search",
    type: "search",
    "aria-label": "Search folders or paste a Drive folder link",
    placeholder: "Search folders, or paste a Drive folder link",
  });
  const searchBox = el("div", { id: "folder-search-box", class: "search-row", hidden: true }, icon("search"), searchInput);
  const searchToggle = el(
    "button",
    { id: "folder-search-toggle", class: "icon-btn", "aria-label": "Search folders", title: "Search", onclick: toggleSearch },
    icon("search"),
  );
  const remoteList = el("ul", { id: "remote-list", class: "flist", role: "listbox", "aria-label": "Drive folders" });
  const stepRemote = el(
    "div",
    { id: "step-remote" },
    el("div", { class: "loc-row" }, el("span", { class: "muted", text: "Current location:" }), locationChip),
    el("div", { class: "dtabs" }, el("nav", { class: "dtab-list", "aria-label": "Where to look" }, sourceButtons), searchToggle),
    searchBox,
    remoteList,
  );
  const chosenRemote = el("b", { id: "chosen-remote" });
  const localPath = el("input", { id: "local-path", placeholder: "/home/you/Drive/Work" });
  const stepLocal = el(
    "div",
    { id: "step-local", hidden: true },
    el("p", {}, "Drive folder: ", chosenRemote),
    el(
      "div",
      { class: "field" },
      el("label", {}, el("span", { class: "label", text: "Local folder on this computer" }), localPath),
      el("button", { id: "pick-local", class: "btn", onclick: pickLocal }, "Browse…"),
    ),
    el("p", { class: "hint", text: "Pick an empty folder, or one that already holds a copy of these files. Existing files are merged, never deleted." }),
  );
  const addError = el("p", { id: "add-error", class: "err", role: "alert" });
  const addHint = el("span", { id: "add-hint", class: "hint" });
  const addTitle = el("h2", { id: "add-title", class: "dlg-title", text: "Choose a Google Drive folder" });
  const addBack = el("button", { id: "add-back", class: "btn text", hidden: true, onclick: () => { add.step = 1; showStep(); } }, "Back");
  const addCancel = el("button", { id: "add-cancel", class: "btn text", onclick: closeAdd }, "Cancel");
  const addNext = el("button", { id: "add-next", class: "btn pill", disabled: true, onclick: addNextClick }, "Next");
  const addDialog = el(
    "div",
    { id: "add-dialog", class: "modal", role: "dialog", "aria-modal": "true", "aria-labelledby": "add-title", hidden: true },
    el(
      "div",
      { class: "dlg drive-dlg" },
      addTitle,
      stepRemote,
      stepLocal,
      addError,
      el("div", { class: "dlg-foot" }, addHint, el("div", { class: "inline" }, addBack, addCancel, addNext)),
    ),
  );

  root.replaceChildren(header, el("main", {}, signin, appBox), addDialog);

  // ---------- behaviour ----------
  async function run(fn) {
    try {
      await fn();
    } catch (e) {
      window.alert?.(message(e));
    }
    await refresh();
  }

  async function refresh() {
    try {
      state = await api.getState();
    } catch (e) {
      account.textContent = message(e);
      return;
    }
    root.querySelector("#version").textContent = state.version || "";
    signin.hidden = !!state.signed_in;
    appBox.hidden = !state.signed_in;
    noClient.hidden = !!state.has_client;
    if (!loggingIn) loginBtn.disabled = !state.has_client;
    syncNowBtn.hidden = appBox.hidden;
    account.textContent = state.signed_in ? `${state.email || "Signed in"} · ${state.device.name}` : "";
    renderPairs();
    renderAttention();
    renderDevices();
    if (!settingsLoaded && state.signed_in) {
      settingsLoaded = true;
      sDevice.value = state.device.name;
      sRecovery.value = state.settings.recovery_path;
      sRetention.value = String(state.settings.retention_days);
      sInterval.value = String(state.settings.interval_secs);
      sParFiles.value = String(state.settings.parallel_files ?? 30);
      sParMb.value = String(state.settings.parallel_mb ?? 100);
      sAutostart.checked = !!state.settings.autostart;
    }
    if (!activityTab.hidden) await refreshActivity();
  }

  function renderPairs() {
    if (!state.pairs.length) {
      pairsBox.replaceChildren(el("div", { class: "card muted", text: "No folders yet. Click Add folder to mirror a Google Drive folder to this computer." }));
      return;
    }
    pairsBox.replaceChildren(
      ...state.pairs.map((p) => {
        const st = p.status || {};
        const last = st.last || {};
        const parts = [];
        if (st.last_sync_ms) {
          parts.push(`Last synced ${ago(st.last_sync_ms)}`, `${last.files || 0} files`);
          if (last.uploaded || last.downloaded) parts.push(`↑${last.uploaded || 0} ↓${last.downloaded || 0}`);
          if (last.identical) parts.push(`${last.identical} already identical`);
          if (last.conflicts) parts.push(`${last.conflicts} conflicts`);
          if (last.skipped) parts.push(`${last.skipped} skipped`);
        } else {
          parts.push("Not synced yet");
        }
        const shared = p.remote_owner && p.remote_owner !== "me" ? ` · shared by ${p.remote_owner}` : "";
        return el(
          "div",
          { class: "pair", "data-pair": p.id },
          el(
            "div",
            { class: "pair-head" },
            el("div", {}, el("div", { class: "pair-name" }, p.remote_name, el("span", { class: "muted", text: shared }))),
            el("span", { class: `badge ${st.state || "idle"}`, text: STATE_LABELS[st.state] || st.state || "Up to date" }),
          ),
          el(
            "div",
            { class: "pair-where" },
            el("div", { class: "where-row", "data-where": "drive" }, el("span", { class: "where-label", text: "Google Drive" }), el("span", { class: "where-path drive-path", title: drivePath(p), text: drivePath(p) })),
            el("div", { class: "where-row", "data-where": "local" }, el("span", { class: "where-label", text: "This computer" }), el("span", { class: "where-path pair-path", title: p.local_path, text: p.local_path })),
          ),
          el("div", { class: "pair-summary", text: parts.join(" · ") }),
          st.state === "syncing" && st.progress ? progressBlock(st.progress) : null,
          p.missing ? missingBlock(p) : null,
          st.last_error && !p.missing ? el("div", { class: "pair-err", role: "alert", text: st.last_error }) : null,
          p.missing ? null : el(
            "div",
            { class: "pair-actions" },
            el("button", { class: "btn small", "data-action": "open", onclick: () => run(() => api.openPath(p.local_path)) }, "Open folder"),
            el("button", { class: "btn small", "data-action": "toggle", onclick: () => run(() => api.togglePair(p.id)) }, p.enabled ? "Pause" : "Resume"),
            el("button", { class: "btn small", "data-action": "change-local", onclick: () => changeLocal(p) }, "Change local folder"),
            el("button", { class: "btn small", "data-action": "change-drive", onclick: () => changeDrive(p) }, "Change Drive folder"),
            el(
              "button",
              {
                class: "btn small danger",
                "data-action": "remove",
                onclick: () => {
                  if (api.confirm(`Stop mirroring "${p.remote_name}"?\n\nNo files are deleted, on this computer or on Drive.`)) run(() => api.removePair(p.id));
                },
              },
              "Stop mirroring",
            ),
          ),
        );
      }),
    );
  }

  function missingBlock(p) {
    const m = p.missing;
    const onDrive = m.side !== "local";
    const title =
      m.side === "local"
        ? "The folder you are mirroring on this computer doesn't exist anymore"
        : m.side === "drive_access"
          ? "You can no longer edit the Google Drive folder you are mirroring"
          : "The Google Drive folder you are mirroring doesn't exist anymore";
    const detail =
      m.side === "local"
        ? `Nothing is at ${p.local_path}. It was moved, renamed or deleted, or its disk is unplugged.`
        : m.side === "drive_access"
          ? `"${p.remote_name}" is still on Drive, but its owner took away your edit access.`
          : `"${p.remote_name}" was deleted, moved to the trash, or is no longer shared with you.`;
    return el(
      "div",
      { class: "pair-missing", role: "alert", "data-missing": m.side },
      el("div", { class: "pair-missing-title", text: `⚠ ${title}` }),
      el("div", { class: "pair-missing-detail", text: detail }),
      el("div", { class: "muted", text: `Mirroring is paused since ${new Date(m.since_ms).toLocaleString()} until you choose. Nothing was changed on either side.` }),
      el(
        "div",
        { class: "pair-actions" },
        el("button", { class: "btn small primary", "data-action": "locate", onclick: () => (onDrive ? locateDrive(p) : locateLocal(p)) }, onDrive ? "Locate folder on Drive" : "Locate folder"),
        el(
          "button",
          {
            class: "btn small danger",
            "data-action": "remove",
            onclick: () => {
              if (api.confirm(`Remove "${p.remote_name}" from mirroring?\n\nNo files are deleted, on this computer or on Drive.`)) run(() => api.removePair(p.id));
            },
          },
          "Remove from mirroring",
        ),
      ),
    );
  }

  function drivePath(p) {
    const parts = Array.isArray(p.remote_path) && p.remote_path.length ? p.remote_path : [p.remote_name];
    return parts.join(" › ");
  }

  // Pick a different folder on this computer for an existing pair (PAIR-012).
  async function changeLocal(p) {
    if (!api.confirm(`Mirror "${p.remote_name}" to a different folder on this computer?\n\nThe current folder (${p.local_path}) stays as it is. The folder you pick is merged with Drive: files missing on either side are copied, nothing is deleted.`)) return;
    await locateLocal(p);
  }

  // Pick a different Drive folder for an existing pair (PAIR-012).
  function changeDrive(p) {
    if (!api.confirm(`Mirror ${p.local_path} to a different Google Drive folder?\n\nThe current Drive folder (${drivePath(p)}) stays as it is. The folder you pick is merged with this computer's folder: files missing on either side are copied, nothing is deleted.`)) return;
    openAdd(p, "change");
  }

  async function locateLocal(p) {
    let path;
    try {
      path = await api.pickLocalFolder();
    } catch (e) {
      window.alert?.(message(e));
      return;
    }
    if (path) await run(() => api.relocateLocal(p.id, path));
  }

  function locateDrive(p) {
    openAdd(p);
  }

  function renderAttention() {
    const n = state.pairs.filter((p) => p.missing).length;
    attention.hidden = n === 0;
    attention.textContent = n === 1 ? "⚠ 1 mirrored folder is missing and paused. Choose what to do →" : `⚠ ${n} mirrored folders are missing and paused. Choose what to do →`;
  }

  function progressBlock(p) {
    const f = progressFraction(p);
    return el(
      "div",
      { class: "pair-progress" },
      el("div", { class: "pair-progress-text", "aria-live": "polite", text: progressText(p) }),
      f === null
        ? el("progress", { "aria-label": "Sync progress" })
        : el("progress", { "aria-label": "Sync progress", max: "1000", value: String(Math.round(f * 1000)) }),
    );
  }

  function renderDevices() {
    devicesBody.replaceChildren(
      ...state.devices.map((d) => el("tr", {}, el("td", { text: d.this ? `${d.name} (this computer)` : d.name }), el("td", { text: String(d.files) }), el("td", { text: ago(d.last_sync_ms) }))),
    );
  }

  function loadPageSize() {
    try {
      const n = Number(window.localStorage?.getItem("gds.activityPageSize"));
      return PAGE_SIZES.includes(n) ? n : PAGE_SIZES[0];
    } catch {
      return PAGE_SIZES[0];
    }
  }

  async function setPageSize(n) {
    if (!PAGE_SIZES.includes(n)) return;
    act.size = n;
    act.page = 0;
    try {
      window.localStorage?.setItem("gds.activityPageSize", String(n));
    } catch {
      // storage may be unavailable; the choice still applies until restart
    }
    await refreshActivity();
  }

  async function goPage(p) {
    const pages = Math.max(1, Math.ceil(act.total / act.size));
    act.page = Math.min(Math.max(0, p), pages - 1);
    await refreshActivity();
  }

  async function refreshActivity() {
    let res;
    try {
      res = await api.getActivity(act.size, act.page * act.size);
    } catch {
      return;
    }
    // Older backends return a bare list.
    const evs = Array.isArray(res) ? res : res?.events || [];
    act.total = Array.isArray(res) ? evs.length : Number(res?.total || 0);
    const pages = Math.max(1, Math.ceil(act.total / act.size));
    if (act.page > pages - 1) {
      act.page = pages - 1;
      return refreshActivity();
    }
    const from = act.total ? act.page * act.size + 1 : 0;
    const to = act.page * act.size + evs.length;
    pageInfo.textContent = `${from}–${to} of ${act.total} · page ${act.page + 1} of ${pages}`;
    prevBtn.disabled = act.page === 0;
    nextBtn.disabled = act.page >= pages - 1;
    eventsBody.replaceChildren(
      ...evs.map((e) =>
        el(
          "tr",
          { class: `act-${e.action}` },
          el("td", { text: e.time_ms ? new Date(e.time_ms).toLocaleString() : "" }),
          el("td", { text: e.pair || "" }),
          el("td", { text: (ACTION_LABELS[e.action] || e.action) + (e.detail ? `: ${e.detail}` : "") }),
          el("td", { class: "path", text: e.path || "" }),
          el("td", { text: e.device || "" }),
        ),
      ),
    );
  }

  async function showTab(name) {
    for (const b of tabButtons) b.setAttribute("aria-selected", b.dataset.tab === name ? "true" : "false");
    foldersTab.hidden = name !== "folders";
    devicesTab.hidden = name !== "devices";
    activityTab.hidden = name !== "activity";
    settingsTab.hidden = name !== "settings";
    if (name === "activity") await refreshActivity();
  }

  tablist.addEventListener("keydown", (ev) => {
    if (ev.key !== "ArrowRight" && ev.key !== "ArrowLeft") return;
    const i = tabButtons.indexOf(document.activeElement);
    if (i < 0) return;
    const next = tabButtons[(i + (ev.key === "ArrowRight" ? 1 : tabButtons.length - 1)) % tabButtons.length];
    next.focus();
    showTab(next.dataset.tab);
  });

  async function login() {
    loggingIn = true;
    loginBtn.disabled = true;
    loginMsg.textContent = "Your browser is open on Google's sign-in page. Come back here when you're done.";
    try {
      await api.login();
      loginMsg.textContent = "";
    } catch (e) {
      loginMsg.textContent = message(e);
    } finally {
      loggingIn = false;
      loginBtn.disabled = false;
    }
    await refresh();
  }

  async function logout() {
    if (!api.confirm("Sign out? Syncing stops until you sign in again. Your files stay where they are.")) return;
    settingsLoaded = false;
    await run(api.logout);
  }

  async function quit() {
    if (!api.confirm("Quit GD Sync? Folders stop syncing until you start it again.")) return;
    try {
      await api.quit();
    } catch {
      /* the app is closing */
    }
  }

  async function saveSettings() {
    settingsMsg.textContent = "";
    try {
      await api.saveSettings({
        device_name: sDevice.value,
        recovery_path: sRecovery.value,
        retention_days: Number(sRetention.value),
        interval_secs: Number(sInterval.value),
        parallel_files: Number(sParFiles.value),
        parallel_mb: Number(sParMb.value),
      });
      if (sAutostart.checked !== !!state.settings.autostart) await api.setAutostart(sAutostart.checked);
      settingsMsg.textContent = "Saved.";
    } catch (e) {
      settingsMsg.textContent = message(e);
      return;
    }
    await refresh();
  }

  async function pickRecovery() {
    try {
      const p = await api.pickRecoveryFolder();
      if (p) sRecovery.value = p;
    } catch (e) {
      settingsMsg.textContent = message(e);
    }
  }

  // ----- add-folder flow -----
  function openAdd(relocate = null, mode = "locate") {
    Object.assign(add, { source: "all", stack: [], chosen: null, step: 1, relocate: relocate && relocate.id ? relocate : null, mode });
    addError.textContent = "";
    localPath.value = "";
    searchInput.value = "";
    searchBox.hidden = true;
    addDialog.hidden = false;
    showStep();
    setSource("all");
  }

  function closeAdd() {
    addDialog.hidden = true;
  }

  /** The folder that "Next" would pick: the selected row, or the folder being viewed. */
  function target() {
    if (add.chosen) return add.chosen;
    const cur = add.stack[add.stack.length - 1];
    return cur && !cur.place && cur.id && cur.can_edit ? cur : null;
  }

  function showStep() {
    stepRemote.hidden = add.step !== 1;
    stepLocal.hidden = add.step !== 2;
    addBack.hidden = add.step !== 2;
    const t = target();
    addTitle.textContent = add.relocate
      ? add.mode === "change"
        ? `Choose a new Drive folder for ${add.relocate.local_path}`
        : `Locate the Drive folder for “${add.relocate.remote_name}”`
      : add.step === 1
        ? "Choose a Google Drive folder"
        : `Mirror “${t ? t.name : ""}” to this computer`;
    addNext.textContent = add.step === 1 ? (t ? `Select “${t.name}”` : "Select") : "Start mirroring";
    addNext.disabled = add.step === 1 && !t;
    addHint.textContent = add.step === 1 ? "Click to select · double-click to open" : "";
  }

  function renderLocation() {
    if (add.source !== "all" || add.stack.length === 0) {
      const label = add.source === "search" ? "Search results" : add.source === "starred" ? "Starred" : add.source === "suggested" ? "Suggested" : "All locations";
      locationChip.replaceChildren(icon("folder"), el("span", { text: label }));
      return;
    }
    const kids = [];
    add.stack.forEach((c, i) => {
      if (i) kids.push(el("span", { class: "crumb-sep", text: "›" }));
      if (i === add.stack.length - 1) {
        kids.push(el("span", { class: "crumb-cur", text: c.name }));
      } else {
        kids.push(
          el("button", {
            class: "crumb",
            text: c.name,
            onclick: () => {
              add.stack = add.stack.slice(0, i + 1);
              add.chosen = null;
              showStep();
              renderList();
            },
          }),
        );
      }
    });
    locationChip.replaceChildren(icon(add.stack.length > 1 ? "folder" : "places"), ...kids);
  }

  async function setSource(src) {
    add.source = src;
    add.chosen = null;
    add.stack = src === "all" ? [{ id: null, name: "All locations", place: true }] : [];
    for (const b of sourceButtons) b.setAttribute("aria-pressed", b.dataset.source === src ? "true" : "false");
    showStep();
    await renderList();
  }

  /** Opens a folder or a place (My Drive, Shared drives, Computers, Shared with me). */
  async function openFolder(f) {
    if (add.source !== "all") {
      add.source = "all";
      add.stack = [{ id: null, name: "All locations", place: true }];
      for (const b of sourceButtons) b.setAttribute("aria-pressed", b.dataset.source === "all" ? "true" : "false");
    }
    add.stack.push({ id: f.id, name: f.name, can_edit: f.can_edit, place: !!f.place });
    add.chosen = null;
    showStep();
    await renderList();
  }

  async function renderList() {
    renderLocation();
    const cur = add.stack[add.stack.length - 1];
    if (add.source === "all" && cur && cur.id === null) {
      remoteList.replaceChildren(...PLACES.map(placeItem));
      return;
    }
    const query = add.source === "suggested" ? "recent" : add.source === "starred" ? "starred" : cur.id;
    remoteList.replaceChildren(el("li", { class: "empty", text: "Loading…" }));
    let folders;
    try {
      folders = await api.listDriveFolders(query);
    } catch (e) {
      remoteList.replaceChildren(el("li", { class: "empty", text: message(e) }));
      return;
    }
    showFolders(folders, cur && cur.id === "computers" ? "computer" : cur && cur.id === "drives" ? "drives" : "folder");
  }

  function showFolders(folders, kind) {
    const empty = {
      drives: "You are not a member of any shared drive.",
      computer: "No computers are backed up to this Google account.",
    }[kind] || "No folders here.";
    remoteList.replaceChildren(...(folders.length ? folders.map((f) => folderItem(f, kind)) : [el("li", { class: "empty", text: empty })]));
  }

  function placeItem(p) {
    const li = el(
      "li",
      { role: "option", tabindex: "0", "data-folder": p.id, "data-place": "true", "aria-selected": "false" },
      icon(p.icon),
      el("span", { class: "fname", text: p.name }),
      el("span", { class: "chev", "aria-hidden": "true", text: "›" }),
    );
    const go = () => openFolder(p);
    li.addEventListener("click", go);
    li.addEventListener("keydown", (ev) => {
      if (ev.key === "Enter" || ev.key === " ") {
        ev.preventDefault();
        go();
      }
    });
    return li;
  }

  function folderItem(f, kind = "folder") {
    const meta = [f.can_edit ? "" : "View only", f.owner && f.owner !== "me" ? f.owner : ""].filter(Boolean).join(" · ");
    const open = el(
      "button",
      { class: "icon-btn open-btn", "aria-label": `Open ${f.name}`, title: "Open", onclick: (ev) => { ev.stopPropagation(); openFolder(f); } },
      el("span", { "aria-hidden": "true", text: "›" }),
    );
    const li = el(
      "li",
      {
        role: "option",
        tabindex: "0",
        "data-folder": f.id,
        "aria-disabled": f.can_edit ? "false" : "true",
        "aria-selected": "false",
        class: f.can_edit ? "" : "disabled",
      },
      icon(kind),
      el("span", { class: "fname", text: f.name }),
      el("span", { class: "meta", text: meta }),
      open,
    );
    const select = () => {
      if (!f.can_edit) return;
      for (const x of remoteList.querySelectorAll("li")) {
        x.classList.remove("sel");
        x.setAttribute("aria-selected", "false");
      }
      li.classList.add("sel");
      li.setAttribute("aria-selected", "true");
      add.chosen = f;
      showStep();
    };
    li.addEventListener("click", select);
    li.addEventListener("dblclick", () => openFolder(f));
    li.addEventListener("keydown", (ev) => {
      if (ev.key === "Enter") {
        ev.preventDefault();
        openFolder(f);
      } else if (ev.key === " ") {
        ev.preventDefault();
        select();
      }
    });
    return li;
  }

  function toggleSearch() {
    searchBox.hidden = !searchBox.hidden;
    if (!searchBox.hidden) searchInput.focus();
  }

  searchInput.addEventListener("keydown", (ev) => {
    if (ev.key === "Enter") {
      ev.preventDefault();
      runSearch();
    } else if (ev.key === "Escape") {
      searchBox.hidden = true;
    }
  });

  async function runSearch() {
    const text = searchInput.value.trim();
    addError.textContent = "";
    if (!text) return;
    add.chosen = null;
    showStep();
    if (/drive\.google\.com|\/folders\//.test(text)) {
      try {
        const f = await api.resolveDriveFolder(text);
        add.source = "search";
        renderLocation();
        showFolders(f ? [f] : [], "folder");
        if (f && !f.can_edit) addError.textContent = "You only have view access to this folder.";
        else remoteList.querySelector("li[data-folder]")?.click();
      } catch (e) {
        addError.textContent = message(e);
      }
      return;
    }
    add.source = "search";
    for (const b of sourceButtons) b.setAttribute("aria-pressed", "false");
    renderLocation();
    remoteList.replaceChildren(el("li", { class: "empty", text: "Searching…" }));
    try {
      showFolders(await api.searchDriveFolders(text), "folder");
    } catch (e) {
      remoteList.replaceChildren(el("li", { class: "empty", text: message(e) }));
    }
  }

  async function pickLocal() {
    try {
      const p = await api.pickLocalFolder();
      if (p) localPath.value = p;
    } catch (e) {
      addError.textContent = message(e);
    }
  }

  async function addNextClick() {
    addError.textContent = "";
    if (add.step === 1 && add.relocate) {
      const t = target();
      if (!t) return;
      addNext.disabled = true;
      try {
        await api.relocateDrive(add.relocate.id, t.id);
        closeAdd();
        await refresh();
      } catch (e) {
        addError.textContent = message(e);
      } finally {
        addNext.disabled = false;
      }
      return;
    }
    if (add.step === 1) {
      const t = target();
      if (!t) return;
      add.chosen = t;
      add.step = 2;
      chosenRemote.textContent = t.name;
      showStep();
      return;
    }
    addNext.disabled = true;
    try {
      await api.addPair(add.chosen.id, localPath.value.trim());
      closeAdd();
      await refresh();
    } catch (e) {
      addError.textContent = message(e);
    } finally {
      addNext.disabled = false;
    }
  }

  if (pollMs > 0) timer = setInterval(refresh, pollMs);

  return {
    refresh,
    destroy() {
      if (timer) clearInterval(timer);
    },
  };
}
