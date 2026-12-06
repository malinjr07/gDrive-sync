// GD Sync settings window. Every piece of text from Drive, the file system or
// Rust is inserted with textContent, never as HTML (SEC-007).

const STATE_LABELS = {
  idle: "Up to date",
  syncing: "Syncing…",
  error: "Needs attention",
  paused: "Paused",
  waiting: "Waiting",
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

function field(labelText, input, hint) {
  return el("div", { class: "field" }, el("label", {}, el("span", { class: "label", text: labelText }), input), hint ? el("p", { class: "hint", text: hint }) : null);
}

export function createApp(root, api, { pollMs = 5000 } = {}) {
  let state = null;
  let settingsLoaded = false;
  let timer = null;
  const add = { source: "root", stack: [], chosen: null, step: 1 };

  // ---------- static layout ----------
  const account = el("span", { id: "account", class: "muted" });
  const syncNowBtn = el("button", { id: "sync-now", class: "btn", hidden: true, onclick: () => run(api.syncNow) }, "Sync now");
  const header = el("header", { class: "top" }, el("div", { class: "brand" }, "GD Sync ", el("span", { id: "version", class: "muted" })), el("div", { class: "top-right" }, account, syncNowBtn));

  const clientId = el("input", { id: "client-id", autocomplete: "off", spellcheck: "false", placeholder: "1234-abc.apps.googleusercontent.com" });
  const clientSecret = el("input", { id: "client-secret", type: "password", autocomplete: "off" });
  const setupError = el("p", { id: "setup-error", class: "err", role: "alert" });
  const setup = el(
    "section",
    { id: "setup", class: "card", hidden: true },
    el("h2", { text: "Connect your Google Cloud credentials" }),
    el("p", { text: "GD Sync signs in with your own Google OAuth client, so your files only travel between this computer and Google. The README walks you through creating one (about ten minutes, once)." }),
    field("Client ID", clientId),
    field("Client secret", clientSecret),
    el("button", { id: "save-client", class: "btn primary", onclick: saveClient }, "Save"),
    setupError,
  );

  const loginMsg = el("p", { id: "login-msg", class: "muted", role: "status" });
  const signin = el(
    "section",
    { id: "signin", class: "card", hidden: true },
    el("h2", { text: "Sign in to Google" }),
    el("p", { text: "Your browser will open Google's sign-in page. Use the same Google account on every computer that should share folders." }),
    el("button", { id: "login", class: "btn primary", onclick: login }, "Sign in with Google"),
    loginMsg,
  );

  const tabButtons = TABS.map((t) =>
    el("button", { class: "tab", role: "tab", "data-tab": t, "aria-selected": t === "folders" ? "true" : "false", "aria-controls": `tab-${t}`, onclick: () => showTab(t) }, t[0].toUpperCase() + t.slice(1)),
  );
  const tablist = el("nav", { class: "tabs", role: "tablist", "aria-label": "Sections" }, tabButtons);

  const pairsBox = el("div", { id: "pairs" });
  const foldersTab = el(
    "section",
    { id: "tab-folders", role: "tabpanel" },
    el("div", { class: "row-between" }, el("h2", { text: "Mirrored folders" }), el("button", { id: "add-pair", class: "btn primary", onclick: openAdd }, "Add folder")),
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
  const activityTab = el(
    "section",
    { id: "tab-activity", role: "tabpanel", hidden: true },
    el("h2", { text: "Activity" }),
    el("table", { class: "grid" }, el("thead", {}, el("tr", {}, ...["Time", "Folder", "What happened", "File", "From device"].map((h) => el("th", { text: h })))), eventsBody),
  );

  const sDevice = el("input", { id: "s-device", maxlength: "60" });
  const sRecovery = el("input", { id: "s-recovery" });
  const sRetention = el("input", { id: "s-retention", type: "number", min: "0", max: "3650" });
  const sInterval = el("input", { id: "s-interval", type: "number", min: "10", max: "3600" });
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

  const appBox = el("div", { id: "app", hidden: true }, tablist, foldersTab, devicesTab, activityTab, settingsTab);

  // ---------- add-folder dialog ----------
  const linkInput = el("input", { id: "link-input", "aria-label": "Google Drive folder link", placeholder: "https://drive.google.com/drive/folders/…" });
  const linkBox = el("div", { id: "link-box", class: "inline", hidden: true }, linkInput, el("button", { id: "link-go", class: "btn", onclick: resolveLink }, "Find"));
  const crumbs = el("div", { id: "crumbs", class: "crumbs" });
  const remoteList = el("ul", { id: "remote-list", class: "list", role: "listbox", "aria-label": "Drive folders" });
  const sourceButtons = [
    ["root", "My Drive"],
    ["shared", "Shared with me"],
    ["link", "Paste a link"],
  ].map(([src, label]) => el("button", { class: "tab", "data-source": src, "aria-pressed": src === "root" ? "true" : "false", onclick: () => setSource(src) }, label));
  const stepRemote = el(
    "div",
    { id: "step-remote" },
    el("nav", { class: "tabs small", "aria-label": "Where to look" }, sourceButtons),
    linkBox,
    crumbs,
    remoteList,
    el("p", { class: "hint", text: "Only folders you can edit can be mirrored both ways. View-only folders are greyed out. Double-click a folder to open it." }),
  );
  const chosenRemote = el("b", { id: "chosen-remote" });
  const localPath = el("input", { id: "local-path", placeholder: "/home/you/Drive/Work" });
  const stepLocal = el(
    "div",
    { id: "step-local", hidden: true },
    el("p", {}, "Drive folder: ", chosenRemote),
    el("div", { class: "field" }, el("label", {}, el("span", { class: "label", text: "Local folder" }), localPath), el("button", { id: "pick-local", class: "btn", onclick: pickLocal }, "Browse…")),
    el("p", { class: "hint", text: "Pick an empty folder, or one that already holds a copy of these files. Existing files are merged, never deleted." }),
  );
  const addError = el("p", { id: "add-error", class: "err", role: "alert" });
  const addTitle = el("h2", { id: "add-title", text: "Choose a Google Drive folder" });
  const addBack = el("button", { id: "add-back", class: "btn", hidden: true, onclick: () => { add.step = 1; showStep(); } }, "Back");
  const addNext = el("button", { id: "add-next", class: "btn primary", disabled: true, onclick: addNextClick }, "Next");
  const addDialog = el(
    "div",
    { id: "add-dialog", class: "modal", role: "dialog", "aria-modal": "true", "aria-labelledby": "add-title", hidden: true },
    el(
      "div",
      { class: "dlg" },
      addTitle,
      stepRemote,
      stepLocal,
      addError,
      el("div", { class: "row-between" }, el("button", { id: "add-cancel", class: "btn", onclick: closeAdd }, "Cancel"), el("div", { class: "inline" }, addBack, addNext)),
    ),
  );

  root.replaceChildren(header, el("main", {}, setup, signin, appBox), addDialog);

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
    setup.hidden = !!state.has_client;
    signin.hidden = !state.has_client || state.signed_in;
    appBox.hidden = !(state.has_client && state.signed_in);
    syncNowBtn.hidden = appBox.hidden;
    account.textContent = state.signed_in ? `${state.email || "Signed in"} · ${state.device.name}` : "";
    renderPairs();
    renderDevices();
    if (!settingsLoaded && state.signed_in) {
      settingsLoaded = true;
      sDevice.value = state.device.name;
      sRecovery.value = state.settings.recovery_path;
      sRetention.value = String(state.settings.retention_days);
      sInterval.value = String(state.settings.interval_secs);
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
            el("div", {}, el("div", { class: "pair-name" }, p.remote_name, el("span", { class: "muted", text: shared })), el("div", { class: "pair-path", text: p.local_path })),
            el("span", { class: `badge ${st.state || "idle"}`, text: STATE_LABELS[st.state] || st.state || "Up to date" }),
          ),
          el("div", { class: "pair-summary", text: parts.join(" · ") }),
          st.last_error ? el("div", { class: "pair-err", role: "alert", text: st.last_error }) : null,
          el(
            "div",
            { class: "pair-actions" },
            el("button", { class: "btn small", "data-action": "open", onclick: () => run(() => api.openPath(p.local_path)) }, "Open folder"),
            el("button", { class: "btn small", "data-action": "toggle", onclick: () => run(() => api.togglePair(p.id)) }, p.enabled ? "Pause" : "Resume"),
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

  function renderDevices() {
    devicesBody.replaceChildren(
      ...state.devices.map((d) => el("tr", {}, el("td", { text: d.this ? `${d.name} (this computer)` : d.name }), el("td", { text: String(d.files) }), el("td", { text: ago(d.last_sync_ms) }))),
    );
  }

  async function refreshActivity() {
    let evs = [];
    try {
      evs = await api.getActivity(300);
    } catch {
      return;
    }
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

  async function saveClient() {
    setupError.textContent = "";
    try {
      await api.setClient(clientId.value.trim(), clientSecret.value.trim());
    } catch (e) {
      setupError.textContent = message(e);
      return;
    }
    await refresh();
  }

  async function login() {
    loginMsg.textContent = "Finish signing in in the browser window that opened…";
    try {
      await api.login();
    } catch (e) {
      loginMsg.textContent = message(e);
    }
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
  function openAdd() {
    Object.assign(add, { source: "root", stack: [], chosen: null, step: 1 });
    addError.textContent = "";
    localPath.value = "";
    addDialog.hidden = false;
    showStep();
    setSource("root");
  }

  function closeAdd() {
    addDialog.hidden = true;
  }

  function showStep() {
    stepRemote.hidden = add.step !== 1;
    stepLocal.hidden = add.step !== 2;
    addBack.hidden = add.step !== 2;
    addTitle.textContent = add.step === 1 ? "Choose a Google Drive folder" : "Choose where to keep it on this computer";
    addNext.textContent = add.step === 1 ? "Next" : "Start mirroring";
    addNext.disabled = add.step === 1 && !add.chosen;
  }

  async function setSource(src) {
    add.source = src;
    add.stack = [];
    add.chosen = null;
    for (const b of sourceButtons) b.setAttribute("aria-pressed", b.dataset.source === src ? "true" : "false");
    linkBox.hidden = src !== "link";
    remoteList.replaceChildren();
    crumbs.replaceChildren();
    showStep();
    if (src !== "link") await openRemote(src, src === "root" ? "My Drive" : "Shared with me");
  }

  async function openRemote(id, name) {
    add.stack.push({ id, name });
    await renderRemote();
  }

  async function renderRemote() {
    const cur = add.stack[add.stack.length - 1];
    crumbs.replaceChildren(
      ...add.stack.flatMap((c, i) => {
        const sep = i ? [" / "] : [];
        if (i === add.stack.length - 1) return [...sep, c.name];
        return [
          ...sep,
          el("a", {
            href: "#",
            text: c.name,
            onclick: (ev) => {
              ev.preventDefault();
              add.stack = add.stack.slice(0, i + 1);
              add.chosen = null;
              showStep();
              renderRemote();
            },
          }),
        ];
      }),
    );
    remoteList.replaceChildren(el("li", { class: "empty", text: "Loading…" }));
    let folders;
    try {
      folders = await api.listDriveFolders(cur.id);
    } catch (e) {
      remoteList.replaceChildren(el("li", { class: "empty", text: message(e) }));
      return;
    }
    remoteList.replaceChildren(...(folders.length ? [] : [el("li", { class: "empty", text: "No folders here." })]), ...folders.map(folderItem));
  }

  function folderItem(f) {
    const meta = [f.can_edit ? "" : "view only", f.owner && f.owner !== "me" ? f.owner : ""].filter(Boolean).join(" · ");
    const li = el("li", { role: "option", tabindex: "0", "data-folder": f.id, "aria-disabled": f.can_edit ? "false" : "true", "aria-selected": "false", class: f.can_edit ? "" : "disabled" }, el("span", { text: f.name }), el("span", { class: "meta", text: meta }));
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
    li.addEventListener("keydown", (ev) => {
      if (ev.key === "Enter" || ev.key === " ") {
        ev.preventDefault();
        select();
      }
    });
    li.addEventListener("dblclick", () => {
      add.chosen = null;
      showStep();
      openRemote(f.id, f.name);
    });
    return li;
  }

  async function resolveLink() {
    addError.textContent = "";
    try {
      const f = await api.resolveDriveFolder(linkInput.value);
      if (!f) throw new Error("Folder not found.");
      remoteList.replaceChildren(folderItem(f));
      if (!f.can_edit) addError.textContent = "You only have view access to this folder.";
      else remoteList.querySelector("li").click();
    } catch (e) {
      addError.textContent = message(e);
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
    if (add.step === 1) {
      if (!add.chosen) return;
      add.step = 2;
      chosenRemote.textContent = add.chosen.name;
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
