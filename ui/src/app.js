// GD Sync settings window. Every piece of text from Drive, the file system or
// Rust is inserted with textContent, never as HTML (SEC-007).

const EXCLUDE_KINDS = [
  { value: "folder", label: "A folder", short: "Folder", pick: "Choose folder…", hint: "Choose a folder inside the mirrored folder. Everything in it is left out." },
  { value: "file", label: "A file", short: "File", pick: "Choose file…", hint: "Choose one file inside the mirrored folder." },
  { value: "extension", label: "A file type", short: "Type", placeholder: "tmp", hint: "Every file ending like this, in any folder: tmp, psd, log." },
  { value: "name", label: "A name anywhere", short: "Name", placeholder: "node_modules", hint: "Every file or folder with exactly this name, in any folder: node_modules, Thumbs.db." },
];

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

const TABS = ["home", "activity", "folders", "ownership", "conflicts", "devices", "settings"];
const TAB_LABELS = { home: "Home", activity: "Sync activity", folders: "Folders", ownership: "Ownership", conflicts: "Conflicts", devices: "Devices", settings: "Settings" };
const TAB_ICONS = { home: "home", activity: "sync", folders: "folder", ownership: "swap", conflicts: "compare", devices: "computer", settings: "gear" };
// Rows per page in the "Syncing now" list, like Google Drive's.
const SA_SIZES = [25, 50, 100];
// Conflicts listed at once on the review screen.
const MAX_CONFLICT_ROWS = 200;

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

/** Like `target.replaceChildren(...)`, but skips null/undefined/false, which the DOM would print as "null". */
export function fill(target, ...kids) {
  target.replaceChildren(...kids.flat().filter((k) => k !== null && k !== undefined && k !== false));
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
// Rows in the "transferring now" list before it says "+ N more".
const MAX_FILE_ROWS = 8;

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
  home: "M12 3 2 12h3v8h6v-6h2v6h6v-8h3L12 3z",
  sync: "M12 4V1L8 5l4 4V6c3.31 0 6 2.69 6 6 0 1.01-.25 1.97-.7 2.8l1.46 1.46A7.93 7.93 0 0 0 20 12c0-4.42-3.58-8-8-8zm0 14c-3.31 0-6-2.69-6-6 0-1.01.25-1.97.7-2.8L5.24 7.74A7.93 7.93 0 0 0 4 12c0 4.42 3.58 8 8 8v3l4-4-4-4v3z",
  swap: "M6.99 11 3 15l3.99 4v-3H14v-2H6.99v-3zM21 9l-3.99-4v3H10v2h7.01v3L21 9z",
  compare: "M10 3H5c-1.1 0-2 .9-2 2v14c0 1.1.9 2 2 2h5v2h2V1h-2v2zm0 15H5l5-6v6zm9-15h-5v2h5v13l-5-6v9h5c1.1 0 2-.9 2-2V5c0-1.1-.9-2-2-2z",
  gear: "M19.14 12.94a7.07 7.07 0 0 0 0-1.88l2.03-1.58a.5.5 0 0 0 .12-.64l-1.92-3.32a.5.5 0 0 0-.61-.22l-2.39.96a7 7 0 0 0-1.62-.94l-.36-2.54a.49.49 0 0 0-.49-.42h-3.84a.49.49 0 0 0-.49.42l-.36 2.54a7.3 7.3 0 0 0-1.62.94l-2.39-.96a.5.5 0 0 0-.61.22L2.71 8.84a.49.49 0 0 0 .12.64l2.03 1.58a7.07 7.07 0 0 0 0 1.88l-2.03 1.58a.5.5 0 0 0-.12.64l1.92 3.32c.12.22.39.3.61.22l2.39-.96c.5.38 1.04.7 1.62.94l.36 2.54c.05.24.25.42.49.42h3.84c.24 0 .44-.18.49-.42l.36-2.54a7.3 7.3 0 0 0 1.62-.94l2.39.96c.22.08.49 0 .61-.22l1.92-3.32a.5.5 0 0 0-.12-.64l-2.03-1.58zM12 15.6A3.6 3.6 0 1 1 12 8.4a3.6 3.6 0 0 1 0 7.2z",
  pause: "M12 2a10 10 0 1 0 0 20 10 10 0 0 0 0-20zm0 18a8 8 0 1 1 0-16 8 8 0 0 1 0 16zM9 8h2v8H9V8zm4 0h2v8h-2V8z",
  play: "M12 2a10 10 0 1 0 0 20 10 10 0 0 0 0-20zm0 18a8 8 0 1 1 0-16 8 8 0 0 1 0 16zm-2-3.5 6-4.5-6-4.5v9z",
  plus: "M19 13h-6v6h-2v-6H5v-2h6V5h2v6h6v2z",
  openNew: "M19 19H5V5h7V3H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14c1.1 0 2-.9 2-2v-7h-2v7zM14 3v2h3.59l-9.83 9.83 1.41 1.41L19 6.41V10h2V3h-7z",
  check: "M12 2a10 10 0 1 0 0 20 10 10 0 0 0 0-20zm-2 15-5-5 1.41-1.41L10 14.17l7.59-7.59L19 8l-9 9z",
  warn: "M12 2a10 10 0 1 0 0 20 10 10 0 0 0 0-20zm1 15h-2v-2h2v2zm0-4h-2V7h2v6z",
  up: "M4 12l1.41 1.41L11 7.83V20h2V7.83l5.58 5.59L20 12l-8-8-8 8z",
  down: "M20 12l-1.41-1.41L13 16.17V4h-2v12.17l-5.58-5.59L4 12l8 8 8-8z",
  close: "M19 6.41 17.59 5 12 10.59 6.41 5 5 6.41 10.59 12 5 17.59 6.41 19 12 13.41 17.59 19 19 17.59 13.41 12z",
  first: "M18.41 16.59 13.82 12l4.59-4.59L17 6l-6 6 6 6zM6 6h2v12H6z",
  prev: "M15.41 7.41 14 6l-6 6 6 6 1.41-1.41L10.83 12z",
  next: "M10 6 8.59 7.41 13.17 12l-4.58 4.59L10 18l6-6z",
  last: "M5.59 7.41 10.18 12l-4.59 4.59L7 18l6-6-6-6zM16 6h2v12h-2z",
  file: "M14 2H6c-1.1 0-2 .9-2 2v16c0 1.1.9 2 2 2h12c1.1 0 2-.9 2-2V8l-6-6zm4 18H6V4h7v5h5v11z",
  image: "M21 19V5c0-1.1-.9-2-2-2H5c-1.1 0-2 .9-2 2v14c0 1.1.9 2 2 2h14c1.1 0 2-.9 2-2zM8.5 13.5l2.5 3.01L14.5 12l4.5 6H5l3.5-4.5z",
  video: "M17 10.5V7c0-.55-.45-1-1-1H4c-.55 0-1 .45-1 1v10c0 .55.45 1 1 1h12c.55 0 1-.45 1-1v-3.5l4 4v-11l-4 4z",
};

// Circular progress like Google Drive's: a ring that fills, with an up or down arrow.
// Built from SVG attributes (not inline styles), so the strict CSP allows it.
function ring(pct, upload, waiting = false) {
  const NS = "http://www.w3.org/2000/svg";
  const C = 2 * Math.PI * 15;
  const svg = document.createElementNS(NS, "svg");
  svg.setAttribute("viewBox", "0 0 36 36");
  svg.setAttribute("class", `ring${waiting ? " waiting" : ""}${upload ? " up" : " down"}`);
  svg.setAttribute("role", "img");
  svg.setAttribute("aria-label", waiting ? `${upload ? "Upload" : "Download"} waiting` : `${Math.round(pct)}% ${upload ? "uploaded" : "downloaded"}`);
  const bg = document.createElementNS(NS, "circle");
  for (const [k, v] of Object.entries({ cx: 18, cy: 18, r: 15, class: "ring-bg" })) bg.setAttribute(k, String(v));
  const fg = document.createElementNS(NS, "circle");
  for (const [k, v] of Object.entries({ cx: 18, cy: 18, r: 15, class: "ring-fg", transform: "rotate(-90 18 18)", "stroke-dasharray": `${((Math.max(0, Math.min(100, pct)) / 100) * C).toFixed(2)} ${C.toFixed(2)}` })) fg.setAttribute(k, String(v));
  const arrow = document.createElementNS(NS, "path");
  arrow.setAttribute("d", upload ? "M18 11l-5 5h3.2v8h3.6v-8H23z" : "M18 25l5-5h-3.2v-8h-3.6v8H13z");
  arrow.setAttribute("class", "ring-arrow");
  svg.append(bg, fg, arrow);
  return svg;
}

function fileIcon(path) {
  const ext = (path.split(".").pop() || "").toLowerCase();
  if (["jpg", "jpeg", "png", "gif", "webp", "heic", "bmp", "tif", "tiff", "svg", "raw", "cr2", "nef", "arw"].includes(ext)) return icon("image");
  if (["mp4", "mov", "mkv", "avi", "webm", "m4v"].includes(ext)) return icon("video");
  return icon("file");
}

/** "10 minutes left", from bytes left and bytes per second. */
export function etaText(bytesLeft, rate) {
  if (!(rate > 0) || !(bytesLeft > 0)) return "";
  const secs = bytesLeft / rate;
  if (secs < 60) return "less than a minute left";
  const mins = Math.round(secs / 60);
  if (mins < 60) return `${mins} minute${mins === 1 ? "" : "s"} left`;
  const hours = Math.round(mins / 6) / 10;
  if (hours < 48) return `about ${hours % 1 ? hours.toFixed(1) : hours} hour${hours === 1 ? "" : "s"} left`;
  return `about ${Math.round(hours / 24)} days left`;
}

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
  // Accounts (v0.3.0): the account the menu, folder picker and transfers work as.
  let activeAccount = null;
  // The account whose offers the Ownership tab lists.
  let ownAccount = null;
  // Profile pictures (data: URLs made by Rust) and the accounts we already asked for.
  const photos = new Map();
  const photoTried = new Set();
  // `relocate`: the pair whose missing Drive folder is being located (step 1 only).
  const add = { source: "all", stack: [], chosen: null, step: 1, relocate: null, account: null };

  // ---------- accounts ----------
  const accountList = () => state?.accounts || [];
  const accountById = (id) => accountList().find((a) => a.id === id) || null;
  const usableAccounts = () => accountList().filter((a) => a.signed_in);
  const emailOf = (id) => accountById(id)?.email || "";
  const manyAccounts = () => accountList().length > 1;

  /** Keeps the working account valid after accounts were added, disconnected or removed. */
  function ensureAccounts() {
    const ok = usableAccounts();
    if (!ok.some((a) => a.id === activeAccount)) activeAccount = ok[0]?.id ?? null;
    if (!ok.some((a) => a.id === ownAccount)) ownAccount = activeAccount;
  }

  /** The first letter of the account's email, or "?". */
  function letterOf(id) {
    return ((emailOf(id) || state?.email || "?").trim()[0] || "?").toUpperCase();
  }

  /** Shows the account's Google picture in `target`, or its first letter. */
  function setAvatar(target, id) {
    const url = photos.get(id);
    if (typeof url === "string" && url.startsWith("data:image/")) {
      target.classList.add("photo");
      fill(target, el("img", { src: url, alt: "" }));
    } else {
      target.classList.remove("photo");
      target.textContent = letterOf(id);
    }
  }

  /** Fetches the picture once per account (Rust downloads it from Google's picture host). */
  async function loadPhoto(id) {
    if (!id || photoTried.has(id)) return;
    photoTried.add(id);
    try {
      const a = await api.getAccount(id);
      if (a && a.photo) photos.set(id, a.photo);
    } catch {
      // The letter stays; the picture is only decoration.
    }
    renderTopBar();
  }

  /** Fills an account <select> with the signed-in accounts. */
  function fillAccountSelect(sel, current) {
    fill(sel, ...usableAccounts().map((a) => el("option", { value: a.id, text: a.email || a.name || "Google account", selected: a.id === current })));
    sel.value = current || "";
  }

  // ---------- static layout ----------
  // ---------- top bar (like Google Drive: search, pause, settings, account) ----------
  const account = el("span", { id: "account", class: "muted" });
  const searchInput2 = el("input", { id: "global-search", type: "search", placeholder: "Search in GD Sync", "aria-label": "Search in GD Sync", oninput: () => applySearch() });
  const topSearch = el("div", { class: "top-search", role: "search" }, icon("search"), searchInput2);
  const pauseBtn = el("button", { id: "pause-all", class: "icon-btn", "aria-label": "Pause syncing", title: "Pause syncing", onclick: () => togglePauseAll() }, icon("pause"));
  const gearBtn = el("button", { id: "open-settings", class: "icon-btn", "aria-label": "Settings", title: "Settings", onclick: () => showTab("settings") }, icon("gear"));
  const avatarBtn = el("button", { id: "avatar", class: "avatar", "aria-label": "Google account", "aria-haspopup": "dialog", "aria-expanded": "false", onclick: () => toggleAccountMenu() }, "?");
  const menuHello = el("div", { id: "menu-hello", class: "menu-hello" });
  const menuAvatar = el("div", { id: "menu-avatar", class: "avatar big", "aria-hidden": "true" });
  const storageText = el("span", { id: "storage-text" });
  const storageBar = el("progress", { id: "storage-bar", max: "100", value: "0", "aria-label": "Google storage used" });
  const otherAccounts = el("ul", { id: "other-accounts", class: "acct-list", "aria-label": "Other accounts" });
  const addAccountBtn = el("button", { id: "add-account-btn", class: "btn", onclick: () => login() }, icon("plus"), "Add account");
  const disconnectBtn = el("button", { id: "disconnect", class: "btn", onclick: () => disconnectActive() }, "Disconnect");
  const legalLink = (id, which, label) => el("button", { id, class: "link", type: "button", onclick: () => run(() => api.openLegal(which)) }, label);
  const accountMenu = el(
    "div",
    { id: "account-menu", class: "account-menu", role: "group", "aria-label": "Account", hidden: true },
    el("button", { class: "icon-btn menu-close", "aria-label": "Close", onclick: () => toggleAccountMenu(false) }, icon("close")),
    menuAvatar,
    menuHello,
    account,
    el("div", { class: "menu-storage" }, el("div", { class: "inline" }, storageText, el("button", { id: "manage-storage", class: "btn text", onclick: () => run(() => api.openStorage(activeAccount)) }, "Manage storage")), storageBar),
    otherAccounts,
    el("div", { class: "menu-actions" }, addAccountBtn, disconnectBtn),
    el("div", { class: "menu-legal" }, legalLink("legal-privacy", "privacy", "Privacy policy"), el("span", { "aria-hidden": "true", text: " · " }), legalLink("legal-terms", "terms", "Terms of service")),
  );
  const topRight = el("div", { class: "top-right" }, pauseBtn, gearBtn, avatarBtn);
  const header = el(
    "header",
    { class: "top" },
    el("div", { class: "brand" }, el("span", { class: "logo", "aria-hidden": "true" }, icon("sync")), "GD Sync ", el("span", { id: "version", class: "muted" })),
    topSearch,
    topRight,
    accountMenu,
  );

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

  const conflictBadge = el("span", { id: "conflict-badge", class: "tab-badge", hidden: true });
  const tabButtons = TABS.map((t) =>
    el(
      "button",
      { class: "tab", role: "tab", "data-tab": t, "aria-selected": t === "home" ? "true" : "false", "aria-controls": `tab-${t}`, onclick: () => showTab(t) },
      icon(TAB_ICONS[t]),
      el("span", { class: "tab-label", text: TAB_LABELS[t] }),
      t === "conflicts" ? conflictBadge : null,
    ),
  );
  const tablist = el("nav", { class: "tabs", role: "tablist", "aria-label": "Sections", "aria-orientation": "vertical" }, tabButtons);
  const sidebar = el(
    "aside",
    { class: "side" },
    el("button", { id: "add-pair", class: "fab", onclick: () => openAdd() }, icon("plus"), el("span", { text: "Add folder" })),
    tablist,
  );

  const pairsBox = el("div", { id: "pairs" });
  const foldersTab = el(
    "section",
    { id: "tab-folders", role: "tabpanel", hidden: true },
    el("div", { class: "row-between" }, el("h2", { text: "Mirrored folders" })),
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
  // "Syncing now": every file moving or waiting, like Drive's Sync activity (UI-020).
  const saStatus = el("div", { class: "status-head" });
  const saBody = el("tbody", { id: "sa-rows" });
  const sa = { page: 0, size: SA_SIZES[0] };
  const saSize = el(
    "select",
    { id: "sa-size", "aria-label": "Rows per page", onchange: () => { sa.size = Number(saSize.value); sa.page = 0; renderSyncList(); } },
    ...SA_SIZES.map((n) => el("option", { value: String(n), selected: n === sa.size }, String(n))),
  );
  const saInfo = el("span", { id: "sa-info", class: "muted" });
  const saBtn = (id, name, label, fn) => el("button", { id, class: "icon-btn", "aria-label": label, title: label, onclick: () => { fn(); renderSyncList(); } }, icon(name));
  const saFirst = saBtn("sa-first", "first", "First page", () => (sa.page = 0));
  const saPrev = saBtn("sa-prev", "prev", "Previous page", () => (sa.page = Math.max(0, sa.page - 1)));
  const saNext = saBtn("sa-next", "next", "Next page", () => (sa.page += 1));
  const saLast = saBtn("sa-last", "last", "Last page", () => (sa.page = Number.MAX_SAFE_INTEGER));
  const saTable = el(
    "table",
    { class: "grid drive-table", id: "sa-table" },
    el("thead", {}, el("tr", {}, el("th", { text: "Name" }), el("th", { class: "num", text: "File size" }), el("th", { class: "num", text: "Status" }))),
    saBody,
  );
  const saPager = el("div", { class: "pager drive-pager" }, el("label", { class: "inline" }, el("span", { class: "muted", text: "Rows per page" }), saSize), saInfo, el("div", { class: "inline" }, saFirst, saPrev, saNext, saLast));
  const saEmpty = el("p", { id: "sa-empty", class: "muted", text: "Nothing is uploading or downloading right now." });

  const activityTab = el(
    "section",
    { id: "tab-activity", role: "tabpanel", hidden: true },
    el("div", { class: "card wide" }, saStatus, saTable, saEmpty, saPager),
    el("h2", { class: "section-title", text: "History" }),
    el("table", { class: "grid history-table" }, el("thead", {}, el("tr", {}, ...["Time", "Folder", "What happened", "File", "From device"].map((h) => el("th", { text: h })))), eventsBody),
    pager,
  );

  const sDevice = el("input", { id: "s-device", maxlength: "60" });
  const sRecovery = el("input", { id: "s-recovery" });
  const sRetention = el("input", { id: "s-retention", type: "number", min: "0", max: "3650" });
  const sInterval = el("input", { id: "s-interval", type: "number", min: "10", max: "3600" });
  const sParFiles = el("input", { id: "s-par-files", type: "number", min: "1", max: "100" });
  const sParMb = el("input", { id: "s-par-mb", type: "number", min: "1", max: "4096" });
  const sOwnBatch = el("input", { id: "s-own-batch", type: "number", min: "1", max: "1000" });
  const sOwnWait = el("input", { id: "s-own-wait", type: "number", min: "1", max: "1440" });
  const sAutostart = el("input", { id: "s-autostart", type: "checkbox" });
  const settingsMsg = el("span", { id: "settings-msg", class: "muted", role: "status" });
  const settingsTab = el(
    "section",
    { id: "tab-settings", role: "tabpanel", hidden: true },
    el("h2", { text: "Preferences" }),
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
    field(
      "Check Google Drive for changes every (seconds)",
      sInterval,
      "Each check is one small request to Google's change log. Folders on this computer are checked every 3 seconds.",
    ),
    el(
      "div",
      { class: "two-col" },
      field("Files transferred at the same time", sParFiles),
      field("…or up to this much data at once (MB)", sParMb),
    ),
    el("p", { class: "hint", text: "Uploads and downloads run in parallel: always this many files at once, and more small files while the data in flight stays under the MB limit (whichever allows more). At most 100 at once." }),
    el("div", { class: "two-col" }, field("Ownership requests per batch", sOwnBatch), field("Minutes between batches", sOwnWait)),
    el("p", {
      class: "hint",
      text: "Each ownership request is one change and one email in Google Drive. Google limits how much one account can share, so GD Sync works in batches (at most 1000). If Google still says the limit was reached, it waits an hour and carries on.",
    }),
    el("label", { class: "check" }, sAutostart, " Start GD Sync when I log in (it runs in the system tray)"),
    el("div", { class: "inline" }, el("button", { id: "save-settings", class: "btn primary", onclick: saveSettings }, "Save settings"), settingsMsg),
    el("p", { class: "hint", text: "Add or disconnect Google accounts in the account menu (your picture, top right)." }),
    el("h3", { text: "GD Sync" }),
    el("div", { class: "inline" }, el("button", { id: "quit", class: "btn danger", onclick: quit }, "Quit GD Sync")),
    el("p", { class: "hint", text: "Quitting stops syncing until you start GD Sync again. Closing the window keeps it running in the system tray." }),
  );

  // Shown on every tab while a mirrored folder has gone missing (PAIR-009).
  const attention = el("button", { id: "attention", class: "attention", type: "button", hidden: true, onclick: () => showTab("folders") });
  // Conflict review (UI-019).
  const conflictsBox = el("div", { id: "conflicts" });
  const conflictsTab = el(
    "section",
    { id: "tab-conflicts", role: "tabpanel", hidden: true },
    el(
      "div",
      { class: "row-between" },
      el("h2", { text: "Conflicts" }),
      el("button", { id: "keep-all-newer", class: "btn", onclick: () => keepAllNewer() }, "Keep the newer version of all"),
    ),
    el("p", {
      class: "muted",
      text: "These files were changed on two computers before they could sync. GD Sync kept the newer version and saved the older one in the recovery folder. Choose what to keep: the version you drop is deleted from the recovery folder, and the version you keep syncs everywhere.",
    }),
    conflictsBox,
  );
  // Ownership transfer (v0.2.0, OWN-015).
  const ownIntro = el("p", { id: "own-intro", class: "muted" });
  const incomingBox = el("div", { id: "incoming" });
  const ownAccountSel = el("select", { id: "own-account", "aria-label": "Receive as", onchange: () => {
    ownAccount = ownAccountSel.value;
    void refreshIncoming();
  } });
  const ownAccountRow = el("div", { class: "inline", id: "own-account-row", hidden: true }, el("span", { class: "muted", text: "Offers to:" }), ownAccountSel);
  const jobsBox = el("div", { id: "own-jobs" });
  const ownershipTab = el(
    "section",
    { id: "tab-ownership", role: "tabpanel", hidden: true },
    el("h2", { text: "Ownership" }),
    ownIntro,
    el(
      "div",
      { class: "card" },
      el("h3", { text: "Give a folder to someone" }),
      el("p", { class: "muted", text: "They get an email and can accept in GD Sync or in Google Drive. Nothing moves until they accept." }),
      el("button", { id: "own-give", class: "btn primary", onclick: () => openAdd(null, "transfer") }, "Choose a folder…"),
    ),
    el(
      "div",
      { class: "card" },
      el("div", { class: "row-between" }, el("h3", { text: "Offered to you" }), el("button", { id: "own-check", class: "btn small", onclick: () => refreshIncoming() }, "Check again")),
      ownAccountRow,
      incomingBox,
    ),
    el("h3", { text: "Transfers" }),
    jobsBox,
  );

  // A small "choose one" dialog for the ownership confirmations.
  const choiceTitle = el("h2", { id: "choice-title", class: "dlg-title" });
  const choiceBody = el("div", { id: "choice-body" });
  const choiceButtons = el("div", { id: "choice-buttons", class: "choice-buttons" });
  const choiceError = el("p", { id: "choice-error", class: "err", role: "alert" });
  const choiceDialog = el(
    "div",
    { id: "choice-dialog", class: "modal", role: "dialog", "aria-modal": "true", "aria-labelledby": "choice-title", hidden: true },
    el("div", { class: "dlg" }, choiceTitle, choiceBody, choiceError, choiceButtons),
  );

  // Sync exceptions (v0.4.0): what a folder leaves alone, on both sides.
  const exTitle = el("h2", { id: "ex-title", class: "dlg-title" });
  const exIntro = el("p", { class: "muted" });
  const exList = el("ul", { id: "ex-list", class: "ex-list", "aria-label": "Exceptions" });
  const exKind = el("select", { id: "ex-kind", "aria-label": "What to leave out" },
    ...EXCLUDE_KINDS.map((k) => el("option", { value: k.value, text: k.label })));
  const exValue = el("input", { id: "ex-value", type: "text", autocomplete: "off", spellcheck: "false", "aria-label": "What to leave out" });
  const exError = el("p", { id: "ex-error", class: "err", role: "alert" });
  const exAdd = el("button", { id: "ex-add", class: "btn primary", type: "button" }, "Add");
  const exPick = el("button", { id: "ex-pick", class: "btn primary", type: "button" }, "Choose folder…");
  const exHint = el("p", { id: "ex-hint", class: "hint" });
  // The folder's .gdsignore, written like a .gitignore (IGN-006).
  const ignText = el("textarea", {
    id: "ign-text",
    rows: "9",
    spellcheck: "false",
    autocomplete: "off",
    "aria-label": "Patterns in .gdsignore",
    placeholder: "*.tmp\nnode_modules/\n.DS_Store",
  });
  const ignStatus = el("p", { id: "ign-status", class: "muted", role: "status" });
  const ignError = el("p", { id: "ign-error", class: "err", role: "alert" });
  const ignTemplate = el("button", { id: "ign-template", class: "btn small", type: "button", hidden: true, onclick: () => useIgnoreTemplate() }, "Start with common clutter");
  const ignSave = el("button", { id: "ign-save", class: "btn small primary", type: "button", onclick: () => saveIgnore() }, "Save patterns");
  const ignOpen = el("button", { id: "ign-open", class: "btn small", type: "button", onclick: () => openIgnoreInEditor() }, "Open in text editor");
  const ignBox = el(
    "div",
    { id: "ign-box", class: "ign-box" },
    el("h3", { text: "Patterns file (.gdsignore)" }),
    el("p", {
      class: "hint",
      text: "Like a .gitignore file: one pattern per line. *.tmp leaves out every .tmp file, cache/ every folder named cache, /build only the build folder at the top, ! brings something back, # starts a comment. The file syncs with the folder, so your other computers use the same patterns.",
    }),
    ignText,
    el("div", { class: "inline" }, ignSave, ignTemplate, ignOpen),
    ignStatus,
    ignError,
  );
  let ignLoaded = { text: "", exists: false, path: "", template: "" };
  const exDialog = el(
    "div",
    { id: "ex-dialog", class: "modal", role: "dialog", "aria-modal": "true", "aria-labelledby": "ex-title", hidden: true },
    el(
      "div",
      { class: "dlg" },
      exTitle,
      exIntro,
      exList,
      el("div", { class: "ex-form" }, exKind, exValue, exAdd, exPick),
      exHint,
      exError,
      ignBox,
      el("div", { class: "choice-buttons" }, el("button", { id: "ex-close", class: "btn pill", type: "button", onclick: () => closeExclusions() }, "Done")),
    ),
  );
  let exPair = null;

  function openExclusions(p) {
    exPair = p.id;
    exTitle.textContent = `Exceptions for "${p.remote_name}"`;
    exIntro.textContent = "Items listed here are left alone on this computer and on Google Drive: they are not downloaded, not uploaded, and never deleted. Changes apply right away.";
    exValue.value = "";
    exError.textContent = "";
    exKind.value = EXCLUDE_KINDS[0].value;
    exPick.disabled = false;
    updateExHint();
    renderExclusions();
    exDialog.hidden = false;
    exValue.focus();
    void loadIgnore(p.id);
  }

  async function closeExclusions() {
    if (exPair && ignText.value !== ignLoaded.text && api.confirm("Save your changes to .gdsignore before closing?")) {
      if (!(await saveIgnore())) return;
    }
    exDialog.hidden = true;
    exPair = null;
  }

  function showIgnore(view, note = "") {
    ignLoaded = view;
    ignText.value = view.text;
    ignTemplate.hidden = view.exists;
    const n = view.patterns;
    const count = view.exists ? `${n} pattern${n === 1 ? "" : "s"} in use.` : "This folder has no .gdsignore yet.";
    ignStatus.textContent = note ? `${note} ${count}` : count;
  }

  async function loadIgnore(id) {
    ignError.textContent = "";
    ignStatus.textContent = "Loading…";
    try {
      const view = await api.getIgnoreFile(id);
      if (exPair === id) showIgnore(view);
    } catch (e) {
      ignStatus.textContent = "";
      ignError.textContent = message(e);
    }
  }

  /** Saves the patterns; returns whether it worked. */
  async function saveIgnore() {
    if (!exPair) return false;
    ignError.textContent = "";
    try {
      const view = await api.saveIgnoreFile(exPair, ignText.value);
      showIgnore(view, view.exists ? "Saved." : "Removed.");
      return true;
    } catch (e) {
      ignError.textContent = message(e);
      return false;
    }
  }

  function useIgnoreTemplate() {
    ignText.value = ignText.value.trim() ? `${ignLoaded.template}\n${ignText.value}` : ignLoaded.template;
    ignText.focus();
    ignStatus.textContent = "Not saved yet: check the lines, then Save patterns.";
  }

  /** Opens the file in the system's text editor (unsaved edits are saved first;
   * a folder without one gets the common-clutter starting file). */
  async function openIgnoreInEditor() {
    if (!exPair) return;
    if (ignText.value.trim() && ignText.value !== ignLoaded.text && !(await saveIgnore())) return;
    const id = exPair;
    await run(() => api.openIgnoreFile(id));
    await loadIgnore(id);
  }

  function updateExHint(clearError = true) {
    const k = EXCLUDE_KINDS.find((x) => x.value === exKind.value) || EXCLUDE_KINDS[0];
    // Folders and files are picked, never typed; file types and names are typed.
    exValue.hidden = !!k.pick;
    exAdd.hidden = !!k.pick;
    exPick.hidden = !k.pick;
    exPick.textContent = k.pick || "";
    exValue.placeholder = k.placeholder || "";
    exHint.textContent = k.hint;
    if (clearError) exError.textContent = "";
  }

  function renderExclusions() {
    const p = (state?.pairs || []).find((x) => x.id === exPair);
    const rules = p?.excludes || [];
    if (!rules.length) {
      fill(exList, el("li", { class: "muted", text: "Nothing is left out yet." }));
      return;
    }
    fill(
      exList,
      ...rules.map((r) => {
        const k = EXCLUDE_KINDS.find((x) => x.value === r.kind);
        return el(
          "li",
          { class: "ex-row", "data-kind": r.kind },
          el("span", { class: "ex-kind", text: k ? k.short : r.kind }),
          el("span", { class: "ex-value", title: r.value, text: r.kind === "extension" ? `.${r.value}` : r.value }),
          el("button", { class: "btn small", "data-action": "ex-remove", "aria-label": `Stop leaving out ${r.value}`, onclick: () => changeExclusion(false, r.kind, r.value) }, "Remove"),
        );
      }),
    );
  }

  async function changeExclusion(add, kind, value) {
    if (!exPair) return;
    exError.textContent = "";
    try {
      await (add ? api.addExclude(exPair, kind, value) : api.removeExclude(exPair, kind, value));
      if (add) exValue.value = "";
      await refresh();
      renderExclusions();
    } catch (e) {
      exError.textContent = message(e);
    }
  }

  /** Opens the picker in the folder's own folder; Rust refuses anything outside it. */
  async function pickExclusion() {
    if (!exPair) return;
    const kind = exKind.value;
    exError.textContent = "";
    exPick.disabled = true;
    const label = exPick.textContent;
    exPick.textContent = "Waiting for the picker…";
    exHint.textContent = "A window to choose it opened. If you don't see it, look behind this one or in your taskbar. Pick something inside the mirrored folder.";
    try {
      const rel = await api.pickExclude(exPair, kind);
      if (rel) await changeExclusion(true, kind, rel);
    } catch (e) {
      exError.textContent = message(e); // e.g. "That is outside the mirrored folder."
    } finally {
      exPick.disabled = false;
      exPick.textContent = label;
      updateExHint(false);
    }
  }

  exPick.addEventListener("click", pickExclusion);
  exKind.addEventListener("change", updateExHint);
  exAdd.addEventListener("click", () => changeExclusion(true, exKind.value, exValue.value));
  exValue.addEventListener("keydown", (e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      changeExclusion(true, exKind.value, exValue.value);
    }
  });

  // ---------- Home (UI-020): status, files moving now, what needs attention ----------
  const homeStatus = el("div", { class: "status-head" });
  const homeFiles = el("ul", { id: "home-files", class: "home-files" });
  const homeViewAll = el("button", { id: "home-view-all", class: "btn tonal", onclick: () => showTab("activity") }, "View all");
  const homeAttention = el("div", { id: "home-attention" });
  const homeTab = el(
    "section",
    { id: "tab-home", role: "tabpanel", class: "home" },
    el("div", { class: "card home-main" }, homeStatus, homeFiles, homeViewAll),
    el(
      "div",
      { class: "home-side" },
      el("div", { class: "card" }, homeAttention),
      el(
        "div",
        { class: "quick-links" },
        el("h3", { text: "Quick links" }),
        el("button", { id: "ql-add", class: "chip", onclick: () => openAdd() }, icon("plus"), "Add a folder to sync"),
        el("button", { id: "ql-drive", class: "chip", onclick: () => run(() => api.openDrive(null, activeAccount)) }, icon("openNew"), "Open Drive web"),
        el("button", { id: "ql-give", class: "chip", onclick: () => showTab("ownership") }, icon("swap"), "Give a folder to someone"),
        el("button", { id: "ql-settings", class: "chip", onclick: () => showTab("settings") }, icon("gear"), "Preferences"),
      ),
    ),
  );

  const content = el("div", { class: "content" }, attention, homeTab, activityTab, foldersTab, ownershipTab, conflictsTab, devicesTab, settingsTab);
  const appBox = el("div", { id: "app", class: "layout", hidden: true }, sidebar, content);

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
  const addAccountSel = el("select", { id: "add-account", "aria-label": "Google account", onchange: () => {
    add.account = addAccountSel.value;
    add.chosen = null;
    add.stack = [];
    showStep();
    setSource("all");
  } });
  const addAccountRow = el("div", { class: "loc-row", id: "add-account-row", hidden: true }, el("span", { class: "muted", text: "Google account:" }), addAccountSel);
  const stepRemote = el(
    "div",
    { id: "step-remote" },
    addAccountRow,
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

  fill(root, header, el("main", {}, signin, appBox), addDialog, choiceDialog, exDialog);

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
    ensureAccounts();
    root.querySelector("#version").textContent = state.version || "";
    signin.hidden = !!state.signed_in;
    appBox.hidden = !state.signed_in;
    noClient.hidden = !!state.has_client;
    if (!loggingIn) loginBtn.disabled = !state.has_client;
    account.textContent = state.signed_in ? `${emailOf(activeAccount) || state.email || "Signed in"} · ${state.device.name}` : "";
    renderPairs();
    renderAttention();
    renderConflictBadge();
    if (!ownershipTab.hidden) await refreshOwnership();
    renderTopBar();
    renderHome();
    renderSyncList();
    renderDevices();
    if (!settingsLoaded && state.signed_in) {
      settingsLoaded = true;
      sDevice.value = state.device.name;
      sRecovery.value = state.settings.recovery_path;
      sRetention.value = String(state.settings.retention_days);
      sInterval.value = String(state.settings.interval_secs);
      sParFiles.value = String(state.settings.parallel_files ?? 30);
      sParMb.value = String(state.settings.parallel_mb ?? 100);
      sOwnBatch.value = String(state.settings.ownership_batch ?? 1000);
      sOwnWait.value = String(state.settings.ownership_wait_min ?? 10);
      sAutostart.checked = !!state.settings.autostart;
    }
    if (!activityTab.hidden) await refreshActivity();
  }

  function renderPairs() {
    const text = q();
    if (!state.pairs.length) {
      fill(pairsBox, el("div", { class: "card muted", text: "No folders yet. Click Add folder to mirror a Google Drive folder to this computer." }));
      return;
    }
    fill(pairsBox, ...state.pairs.filter((p) => !text || `${p.remote_name} ${p.local_path} ${(p.remote_path || []).join(" ")}`.toLowerCase().includes(text)).map((p) => {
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
        const acct = accountById(p.account_id);
        const chip = manyAccounts() && acct ? el("span", { class: `acct-chip${acct.signed_in ? "" : " off"}`, "data-account": acct.id, title: acct.signed_in ? acct.email : `${acct.email} is not signed in`, text: acct.email || "Account" }) : null;
        return el(
          "div",
          { class: "pair", "data-pair": p.id },
          el(
            "div",
            { class: "pair-head" },
            el("div", {}, el("div", { class: "pair-name" }, p.remote_name, el("span", { class: "muted", text: shared }), chip)),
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
            el("button", { class: "btn small", "data-action": "exceptions", onclick: () => openExclusions(p) }, (p.excludes || []).length ? `Exceptions (${p.excludes.length})` : "Exceptions"),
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

  // ---------- ownership ----------
  /** Shows the choice dialog; resolves with the chosen value, or null if cancelled. */
  function choose({ title, body, choices, onChoose }) {
    return new Promise((resolve) => {
      choiceTitle.textContent = title;
      fill(choiceBody, ...body);
      choiceError.textContent = "";
      const close = (v) => {
        choiceDialog.hidden = true;
        resolve(v);
      };
      fill(choiceButtons, el("button", { class: "btn text", "data-choice": "cancel", onclick: () => close(null) }, "Cancel"),
        ...choices.map((c) =>
          el(
            "button",
            {
              class: c.primary ? "btn pill" : "btn",
              "data-choice": c.value,
              onclick: async () => {
                if (!onChoose) return close(c.value);
                for (const b of choiceButtons.querySelectorAll("button")) b.disabled = true;
                try {
                  await onChoose(c.value);
                  close(c.value);
                } catch (e) {
                  choiceError.textContent = message(e);
                } finally {
                  for (const b of choiceButtons.querySelectorAll("button")) b.disabled = false;
                }
              },
            },
            c.label,
          ),
        ),
      );
      choiceDialog.hidden = false;
    });
  }

  const SCOPE_CHOICES = [
    { value: "folder_only", label: "This folder only" },
    { value: "everything", label: "Folder and everything inside", primary: true },
  ];

  async function giveFolder(folder) {
    const email = el("input", { id: "own-email", type: "email", autocomplete: "off", placeholder: "name@gmail.com", "aria-label": "New owner's Google email" });
    const done = await choose({
      title: `Give "${folder.name}" to someone`,
      body: [
        field("New owner's Google email", email),
        el("p", { text: "Transfer ownership of the folder only, or of the folder and all its subfolders and files?" }),
        el("p", {
          class: "hint",
          text: `Google moves ownership one item at a time and the new owner accepts each one. GD Sync sends the requests in batches of ${own.batch}, waiting ${own.wait_min} minutes between batches. Items in the folder that you don't own are left out.`,
        }),
      ],
      choices: SCOPE_CHOICES,
      onChoose: (scope) => api.startTransfer(add.account, folder.id, email.value.trim(), scope),
    });
    if (done) {
      await showTab("ownership");
    }
  }

  async function acceptOffer(o) {
    const done = await choose({
      title: `Accept "${o.name}"${o.from ? ` from ${o.from}` : ""}`,
      body: [
        el("p", { text: "Accept ownership of this folder only, or of the folder and all its subfolders and files?" }),
        el("p", {
          class: "hint",
          text: `You become the owner and the files count against your Google storage. GD Sync accepts in batches of ${own.batch}, waiting ${own.wait_min} minutes between batches.`,
        }),
      ],
      choices: SCOPE_CHOICES,
      onChoose: (scope) => api.acceptTransfer(ownAccount, o.id, scope, o.from || null),
    });
    if (done) await refreshOwnership();
  }

  let own = { jobs: [], batch: 1000, wait_min: 10 };

  async function refreshOwnership() {
    try {
      own = await api.getOwnership();
    } catch {
      return;
    }
    ownIntro.textContent = `Google transfers ownership one file at a time: giving away a folder doesn't give away what's inside it. GD Sync handles every item for you, ${own.batch} at a time with a ${own.wait_min}-minute wait in between, so Google's sharing limits aren't hit. Change this in Settings.`;
    if (!own.jobs.length) {
      jobCards.clear();
      fill(jobsBox, el("p", { class: "muted", text: "No transfers yet." }));
      return;
    }
    renderJobs(own.jobs);
  }

  // Transfer cards by job id, with the data they were drawn from. A refresh
  // only redraws cards whose transfer changed, so an open left-out list keeps
  // its scroll position (OWN-017).
  const jobCards = new Map();

  function renderJobs(jobs) {
    const nodes = jobs.map((j) => {
      const key = JSON.stringify(j);
      const old = jobCards.get(j.id);
      if (old && old.key === key) return old.node;
      const node = jobCard(j);
      jobCards.set(j.id, { key, node });
      return node;
    });
    for (const id of [...jobCards.keys()]) {
      if (!jobs.some((j) => j.id === id)) jobCards.delete(id);
    }
    const kids = [...jobsBox.children];
    const sameOrder = kids.length === jobs.length && kids.every((k, i) => k.dataset.job === jobs[i].id);
    if (sameOrder) {
      // Swap only the cards that changed; the others stay where they are.
      nodes.forEach((n, i) => {
        if (kids[i] !== n) kids[i].replaceWith(n);
      });
    } else {
      fill(jobsBox, ...nodes);
    }
  }

  async function refreshIncoming() {
    fillAccountSelect(ownAccountSel, ownAccount);
    ownAccountRow.hidden = usableAccounts().length < 2;
    if (!ownAccount) {
      fill(incomingBox, el("p", { class: "muted", text: "Add a Google account to see what is offered to you." }));
      return;
    }
    fill(incomingBox, el("p", { class: "muted", text: "Checking…" }));
    let list;
    try {
      list = await api.listIncoming(ownAccount);
    } catch (e) {
      fill(incomingBox, el("p", { class: "pair-err", role: "alert", text: message(e) }));
      return;
    }
    if (!list.length) {
      fill(incomingBox, el("p", { class: "muted", text: "Nothing is waiting for you." }));
      return;
    }
    fill(incomingBox, ...list.map((o) =>
        el(
          "div",
          { class: "offer", "data-offer": o.id },
          el("div", {}, el("div", { class: "pair-name", text: o.name }), el("div", { class: "muted", text: o.from ? `From ${o.from}` : "Shared with you" })),
          el("button", { class: "btn small primary", "data-action": "accept", onclick: () => acceptOffer(o) }, "Accept…"),
        ),
      ),
    );
  }

  const STATUS_TEXT = { scanning: "Finding items", running: "Working", waiting: "Waiting", paused: "Paused", done: "Done", failed: "Stopped", cancelled: "Cancelled" };

  function jobLine(j) {
    const n = (x) => Number(x || 0).toLocaleString();
    const verb = j.direction === "send" ? "requests sent" : "accepted";
    switch (j.status) {
      case "scanning":
        return `Finding items in the folder… ${n(j.found)} so far`;
      case "running":
        return `${n(j.done)} of ${n(j.done + j.failed + j.left)} ${verb}`;
      case "waiting": {
        const at = j.next_at_ms ? new Date(j.next_at_ms) : null;
        const mins = at ? Math.max(0, Math.ceil((j.next_at_ms - Date.now()) / 60000)) : 0;
        return `${n(j.done)} of ${n(j.done + j.failed + j.left)} ${verb} · next batch ${at ? `at ${at.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })} (in ${mins} min)` : "soon"}`;
      }
      case "done":
        return `${n(j.done)} ${verb}${j.already_offered ? ` · ${n(j.already_offered)} already offered` : ""}${j.skipped ? ` · ${n(j.skipped)} left out` : ""}${j.failed ? ` · ${n(j.failed)} failed` : ""}`;
      default:
        return `${n(j.done)} ${verb} · ${n(j.left)} left`;
    }
  }

  // Left-out items per transfer (OWN-017): loaded when first opened, kept open
  // across refreshes.
  const leftOutOpen = new Set();
  const leftOutCache = new Map(); // job id -> Promise of its list
  const leftOutShown = new Map(); // job id -> rows shown
  const leftOutScroll = new Map(); // job id -> scroll position of the list
  const LEFT_OUT_PAGE = 100;
  const LEFT_OUT_WHY = {
    not_yours: (it) => (it.owner ? `Owned by ${it.owner}` : "Owned by someone else"),
    already_theirs: (it) => `Already owned by ${it.owner || "the new owner"}`,
    already_yours: () => "Already yours",
    not_offered: (it) => (it.owner ? `Not offered to you (owner: ${it.owner})` : "Not offered to you"),
  };

  function leftOutBox(j) {
    const n = (x) => Number(x || 0).toLocaleString();
    const body = el("div", { class: "left-out-body", onscroll: () => leftOutScroll.set(j.id, body.scrollTop) });
    const box = el(
      "details",
      {
        class: "left-out",
        "data-left-out": j.id,
        ontoggle: () => {
          if (box.open && !leftOutOpen.has(j.id)) {
            leftOutOpen.add(j.id);
            void showLeftOut(j, body);
          } else if (!box.open) {
            leftOutOpen.delete(j.id);
          }
        },
      },
      el("summary", { text: `${n(j.skipped)} item${j.skipped === 1 ? "" : "s"} left out: see which and why` }),
      body,
    );
    if (leftOutOpen.has(j.id)) {
      box.open = true;
      void showLeftOut(j, body);
    }
    return box;
  }

  async function showLeftOut(j, body, shown = leftOutShown.get(j.id) || LEFT_OUT_PAGE) {
    const n = (x) => Number(x || 0).toLocaleString();
    leftOutShown.set(j.id, shown);
    if (!leftOutCache.has(j.id)) {
      fill(body, el("p", { class: "muted", text: "Loading…" }));
      leftOutCache.set(j.id, api.getLeftOut(j.id));
    }
    let list;
    try {
      list = (await leftOutCache.get(j.id)) || [];
    } catch (e) {
      leftOutCache.delete(j.id);
      fill(body, el("p", { class: "pair-err", text: message(e) }));
      return;
    }
    if (!list.length) {
      fill(
        body,
        el("p", {
          class: "muted",
          text: `This transfer ran before GD Sync kept a list of what it left out. Use ${j.direction === "send" ? "Send again" : "Accept again"} to look through the folder again: the new transfer lists everything it leaves out, and sends nothing twice.`,
        }),
      );
      return;
    }
    const rows = list.slice(0, shown).map((it) =>
      el(
        "tr",
        { "data-item": it.id },
        el(
          "td",
          {},
          el("button", { class: "link-btn", title: "Open in Google Drive", onclick: () => run(() => api.openDriveItem(it.id, j.account_id || null)) }, `${it.name}${it.is_folder ? " (folder)" : ""}`),
        ),
        el("td", { text: (LEFT_OUT_WHY[it.reason] || (() => it.reason))(it) }),
      ),
    );
    const hint =
      j.direction === "send"
        ? "Only an item's owner can give it away. Items owned by another of your accounts: give the folder from that account. Items you get back later: use Send again."
        : "Only items offered to you can be accepted.";
    fill(
      body,
      el("p", { class: "hint", text: hint }),
      el("table", { class: "left-out-table" }, el("thead", {}, el("tr", {}, el("th", { text: "Item" }), el("th", { text: "Why" }))), el("tbody", {}, ...rows)),
      shown < list.length
        ? el("button", { class: "btn small", "data-action": "more-left-out", onclick: () => showLeftOut(j, body, shown + LEFT_OUT_PAGE) }, `Show ${n(Math.min(LEFT_OUT_PAGE, list.length - shown))} more`)
        : null,
      j.skipped > list.length ? el("p", { class: "muted", text: `Only the first ${n(list.length)} of ${n(j.skipped)} are listed.` }) : null,
    );
    // A redrawn card starts at the top; put the list back where the user left it.
    const top = leftOutScroll.get(j.id) || 0;
    if (top) {
      body.scrollTop = top;
      if (typeof requestAnimationFrame === "function") {
        requestAnimationFrame(() => {
          if (body.isConnected) body.scrollTop = top;
        });
      }
    }
  }

  /** Starts a finished transfer again (OWN-018). */
  async function runAgain(j) {
    const what =
      j.direction === "send"
        ? `Send "${j.root_name}" to ${j.email} again? GD Sync looks through the folder again and sends a request only for items you still own that aren't offered to ${j.email} yet. Nothing is sent twice.`
        : `Accept "${j.root_name}" again? GD Sync looks through the folder again and accepts whatever is still offered to you.`;
    if (!api.confirm(what)) return;
    leftOutCache.delete(j.id);
    await run(() => api.runTransferAgain(j.id));
    await refreshOwnership();
  }

  function jobCard(j) {
    const total = j.done + j.failed + j.left;
    const active = ["scanning", "running", "waiting"].includes(j.status);
    const title = j.direction === "send" ? `Giving "${j.root_name}" to ${j.email}` : `Accepting "${j.root_name}"${j.email ? ` from ${j.email}` : ""}`;
    const via = manyAccounts() && emailOf(j.account_id) ? `As ${emailOf(j.account_id)} · ` : "";
    const act = (action, label, cls = "btn small") =>
      el("button", { class: cls, "data-action": action, onclick: () => run(() => api.ownershipJobAction(j.id, action)).then(refreshOwnership) }, label);
    return el(
      "div",
      { class: "card job", "data-job": j.id, "data-status": j.status },
      el(
        "div",
        { class: "pair-head" },
        el("div", {}, el("div", { class: "pair-name", text: title }), el("div", { class: "muted", text: via + (j.scope === "everything" ? "Folder and everything inside" : "This folder only") })),
        el("span", { class: `badge ${j.status}`, text: STATUS_TEXT[j.status] || j.status }),
      ),
      el("div", { class: "pair-progress-text", text: jobLine(j) }),
      total > 0 && j.status !== "scanning" ? el("progress", { max: String(total), value: String(j.done + j.failed), "aria-label": "Transfer progress" }) : null,
      j.last_error ? el("div", { class: j.status === "failed" ? "pair-err" : "muted", role: "status", text: j.last_error }) : null,
      j.failures?.length
        ? el(
            "details",
            {},
            el("summary", { text: `${j.failed} item${j.failed === 1 ? "" : "s"} could not be handled` }),
            el("ul", {}, ...j.failures.map((f) => el("li", { text: `${f.name}: ${f.reason}` }))),
          )
        : null,
      j.skipped > 0 && j.status !== "scanning" ? leftOutBox(j) : null,
      el(
        "div",
        { class: "pair-actions" },
        active ? act("pause", "Pause") : null,
        ["done", "failed", "cancelled"].includes(j.status)
          ? el("button", { class: "btn small primary", "data-action": "again", onclick: () => runAgain(j) }, j.direction === "send" ? "Send again" : "Accept again")
          : null,
        j.status === "paused" ? act("resume", "Resume", "btn small primary") : null,
        active || j.status === "paused" ? act("cancel", "Cancel", "btn small danger") : null,
        !active ? act("remove", "Remove from list") : null,
      ),
    );
  }

  // ---------- top bar, Home and Sync activity (UI-020) ----------
  /** The search text, lower-cased ("" when empty). */
  function q() {
    return searchInput2.value.trim().toLowerCase();
  }

  function applySearch() {
    renderPairs();
    renderSyncList();
    filterHistory();
    if (q() && homeTab.hidden === false) showTab("activity");
  }

  function filterHistory() {
    const text = q();
    for (const tr of eventsBody.querySelectorAll("tr")) tr.hidden = !!text && !tr.textContent.toLowerCase().includes(text);
  }

  function renderTopBar() {
    const on = !!state.signed_in;
    topSearch.hidden = !on;
    topRight.hidden = !on;
    if (!on) accountMenu.hidden = true;
    setAvatar(avatarBtn, activeAccount);
    setAvatar(menuAvatar, activeAccount);
    if (on) void loadPhoto(activeAccount);
    fill(pauseBtn, icon(state.paused ? "play" : "pause"));
    const label = state.paused ? "Resume syncing" : "Pause syncing";
    pauseBtn.setAttribute("aria-label", label);
    pauseBtn.title = label;
    pauseBtn.setAttribute("aria-pressed", state.paused ? "true" : "false");
  }

  async function togglePauseAll() {
    await run(() => api.setPaused(!state.paused));
  }

  async function toggleAccountMenu(open = accountMenu.hidden) {
    accountMenu.hidden = !open;
    avatarBtn.setAttribute("aria-expanded", open ? "true" : "false");
    if (!open) return;
    renderAccountMenu();
    menuHello.textContent = "Hi!";
    storageText.textContent = "";
    const id = activeAccount;
    if (!id) return;
    try {
      const a = await api.getAccount(id);
      if (id !== activeAccount) return; // the user switched accounts meanwhile
      if (a.photo) {
        photos.set(id, a.photo);
        renderTopBar();
      }
      menuHello.textContent = a.name ? `Hi, ${a.name}!` : "Hi!";
      if (a.storage) {
        const { usage, limit } = a.storage;
        const pct = limit ? Math.min(100, Math.round((usage / limit) * 100)) : 0;
        storageText.textContent = limit ? `${pct}% of ${fmtBytes(limit)} used` : `${fmtBytes(usage)} used`;
        storageBar.value = pct;
        storageBar.hidden = !limit;
      }
    } catch {
      // The menu still works without the name and storage.
    }
  }

  /** The other accounts, to switch to; disconnected ones can be removed once they have no folders. */
  function renderAccountMenu() {
    const others = accountList().filter((a) => a.id !== activeAccount);
    disconnectBtn.hidden = !activeAccount;
    fill(
      otherAccounts,
      ...others.map((a) => {
        const out = !a.signed_in;
        const label = a.email || a.name || "Google account";
        const note = a.disconnected ? "Disconnected" : out ? "Signed out" : "";
        const dot = el("span", { class: "avatar small", "aria-hidden": "true" });
        setAvatar(dot, a.id);
        return el(
          "li",
          { class: "acct-row", "data-account": a.id },
          out
            ? el("span", { class: "acct-main muted" }, dot, el("span", { class: "acct-email", text: label }), el("span", { class: "acct-note", text: note }))
            : el("button", { class: "acct-main", "data-action": "switch", onclick: () => switchAccount(a.id) }, dot, el("span", { class: "acct-email", text: label }), el("span", { class: "acct-note", text: note })),
          a.disconnected && !a.folders
            ? el("button", { class: "btn small", "data-action": "remove-account", onclick: () => removeAccount(a) }, "Remove")
            : null,
        );
      }),
    );
  }

  async function switchAccount(id) {
    activeAccount = id;
    photoTried.delete(id);
    renderTopBar();
    account.textContent = `${emailOf(id) || "Signed in"} · ${state.device.name}`;
    await toggleAccountMenu(true);
  }

  async function disconnectActive() {
    const a = accountById(activeAccount);
    if (!a) return;
    const n = a.folders || 0;
    const folders = n ? `Its ${n} folder${n === 1 ? "" : "s"} will stop syncing until you add the account again.` : "It has no folders on this computer.";
    if (!api.confirm(`Disconnect ${a.email || "this account"}?\n\n${folders} Your files stay where they are, on this computer and on Drive.`)) return;
    accountMenu.hidden = true;
    photos.delete(a.id);
    photoTried.delete(a.id);
    await run(() => api.disconnectAccount(a.id));
  }

  async function removeAccount(a) {
    if (!api.confirm(`Remove ${a.email || "this account"} from GD Sync?`)) return;
    await run(() => api.removeAccount(a.id));
    renderAccountMenu();
  }

  // Bytes moved over time, for "10 minutes left".
  const samples = [];
  const RATE_WINDOW_MS = 30_000;

  /** Everything moving or waiting, across all folders. */
  function overall() {
    const out = { syncing: false, files: [], queued: [], left: 0, bytesLeft: 0, bytesDone: 0, stageText: "", errors: [] };
    for (const p of state?.pairs || []) {
      const st = p.status || {};
      if (p.missing) out.errors.push({ pair: p, text: `${p.remote_name}: the folder is missing` });
      else if (st.state === "error" && st.last_error) out.errors.push({ pair: p, text: `${p.remote_name}: ${st.last_error}` });
      if (st.state !== "syncing") continue;
      out.syncing = true;
      const pr = st.progress;
      if (!pr) continue;
      if (pr.stage === "transferring") {
        for (const f of pr.files || []) out.files.push({ ...f, pair: p });
        for (const f of pr.queued || []) out.queued.push({ ...f, pair: p, waiting: true });
        out.left += Math.max(0, (pr.total || 0) - (pr.done || 0));
        out.bytesLeft += Math.max(0, (pr.bytes_total || 0) - (pr.bytes_done || 0));
        out.bytesDone += pr.bytes_done || 0;
      } else if (!out.stageText) {
        out.stageText = progressText(pr);
      }
    }
    return out;
  }

  function rate(o) {
    const now = Date.now();
    if (samples.length && o.bytesDone < samples[samples.length - 1].b) samples.length = 0; // a new run started
    samples.push({ t: now, b: o.bytesDone });
    while (samples.length > 2 && now - samples[0].t > RATE_WINDOW_MS) samples.shift();
    const first = samples[0];
    const last = samples[samples.length - 1];
    return last.t > first.t ? ((last.b - first.b) * 1000) / (last.t - first.t) : 0;
  }

  /** Big status line: icon, "Syncing…", "2,113 files, 10 minutes left". */
  function statusBlock(o, target) {
    const n = (x) => Number(x || 0).toLocaleString();
    let title;
    let sub;
    // The loop icon's colour (UI-021): blue when idle, green while syncing,
    // red while conflicts wait to be resolved.
    let tone = "idle";
    const conflicts = Number(state.conflicts || 0);
    if (state.paused) {
      [title, sub, tone] = ["Paused", "Syncing is paused. Click the play button at the top to resume.", "pause"];
    } else if (o.syncing) {
      const eta = etaText(o.bytesLeft, rate(o));
      title = "Syncing…";
      tone = "syncing";
      sub = o.left ? `${n(o.left)} file${o.left === 1 ? "" : "s"}${eta ? `, ${eta}` : ""}` : o.stageText || "Checking for changes…";
    } else {
      const last = Math.max(0, ...(state.pairs || []).map((p) => p.status?.last_sync_ms || 0));
      title = state.pairs?.length ? "Up to date" : "Nothing to sync yet";
      sub = state.pairs?.length ? (last ? `Last synced ${ago(last)}` : "Waiting for the first sync") : "Add a Google Drive folder to start.";
    }
    if (conflicts && !state.paused) {
      sub = `${sub} · ${conflicts} conflict${conflicts === 1 ? "" : "s"} to resolve`;
    }
    const color = state.paused ? "pause" : conflicts ? "conflict" : tone;
    const head = el(
      "div",
      { class: `status-line ${color}`, "data-tone": color },
      el("span", { class: `status-ico${tone === "syncing" ? " spin" : ""}` }, icon(state.paused ? "pause" : "sync")),
      el("div", {}, el("div", { class: "status-title", text: title }), el("div", { class: "status-sub", text: sub })),
    );
    const errs = o.errors.length;
    const banner = errs
      ? el(
          "button",
          { class: "banner-warn", "data-action": "view-errors", onclick: () => showTab("folders") },
          el("span", { class: "inline" }, icon("warn"), `${errs} error${errs === 1 ? "" : "s"}`),
          el("span", { class: "banner-link", text: "View" }),
        )
      : null;
    fill(target, head, banner);
  }

  function fileSub(f) {
    if (f.waiting) return `${f.upload ? "Upload" : "Download"} will begin shortly`;
    const pct = f.total ? Math.min(100, Math.floor((f.done / f.total) * 100)) : 0;
    return `${fmtBytes(f.total)}, ${pct}% ${f.upload ? "uploaded" : "downloaded"}`;
  }

  function nameCell(f) {
    const slash = f.path.lastIndexOf("/");
    const name = slash >= 0 ? f.path.slice(slash + 1) : f.path;
    return el("div", { class: "fname" }, fileIcon(f.path), el("div", {}, el("div", { class: "fname-main", text: name, title: `${f.pair.remote_name}/${f.path}` }), el("div", { class: "fname-sub", text: fileSub(f) })));
  }

  function renderHome() {
    if (!state?.signed_in) return;
    const o = overall();
    statusBlock(o, homeStatus);
    const top = o.files.slice(0, 3);
    fill(homeFiles, ...top.map((f) =>
        el("li", { class: "home-file", "data-xfer": f.path }, nameCell(f), ring(f.total ? (f.done / f.total) * 100 : 0, f.upload)),
      ),
    );
    homeFiles.hidden = top.length === 0;
    homeViewAll.hidden = o.files.length + o.queued.length === 0;
    // Things that need attention, like Drive's "You're all caught up!".
    const items = [];
    for (const p of state.pairs || []) {
      if (p.missing) items.push({ text: `"${p.remote_name}" is missing and paused`, act: "Choose what to do", go: "folders" });
    }
    if (state.conflicts) items.push({ text: `${state.conflicts} conflict${state.conflicts === 1 ? "" : "s"} to review`, act: "Review", go: "conflicts" });
    for (const e of o.errors.filter((x) => !x.pair.missing)) items.push({ text: e.text, act: "View", go: "folders" });
    if (!items.length) {
      fill(homeAttention, el("div", { class: "caught-up" }, el("div", {}, el("h3", { text: "You're all caught up!" }), el("p", { class: "muted", text: "Things that need your attention will show up here." })), el("span", { class: "caught-up-art", "aria-hidden": "true" }, icon("check"))),
      );
      return;
    }
    fill(homeAttention, el("h3", { text: "Needs your attention" }),
      el("ul", { class: "attention-list" }, ...items.map((it) => el("li", {}, el("span", { text: it.text }), el("button", { class: "btn text", onclick: () => showTab(it.go) }, it.act)))),
    );
  }

  function renderSyncList() {
    if (!state?.signed_in) return;
    const o = overall();
    statusBlock(o, saStatus);
    const text = q();
    const rows = [...o.files, ...o.queued].filter((f) => !text || f.path.toLowerCase().includes(text));
    const pages = Math.max(1, Math.ceil(rows.length / sa.size));
    sa.page = Math.min(sa.page, pages - 1);
    const from = sa.page * sa.size;
    const shown = rows.slice(from, from + sa.size);
    fill(saBody, ...shown.map((f) =>
        el(
          "tr",
          { "data-xfer": f.path, class: f.waiting ? "waiting" : "" },
          el("td", {}, nameCell(f)),
          el("td", { class: "num", text: fmtBytes(f.total) }),
          el("td", { class: "num" }, ring(f.waiting || !f.total ? 0 : (f.done / f.total) * 100, f.upload, f.waiting)),
        ),
      ),
    );
    saTable.hidden = rows.length === 0;
    saPager.hidden = rows.length === 0;
    saEmpty.hidden = rows.length > 0;
    saInfo.textContent = rows.length ? `${from + 1}–${from + shown.length} of ${rows.length}` : "";
    saFirst.disabled = saPrev.disabled = sa.page === 0;
    saNext.disabled = saLast.disabled = sa.page >= pages - 1;
  }

  document.addEventListener("keydown", (ev) => {
    if (ev.key === "Escape" && !accountMenu.hidden) toggleAccountMenu(false);
    if (ev.key === "Escape" && !exDialog.hidden) closeExclusions();
  });

  function renderConflictBadge() {
    const n = Number(state.conflicts || 0);
    conflictBadge.hidden = n === 0;
    conflictBadge.textContent = String(n);
    conflictBadge.setAttribute("aria-label", `${n} to review`);
  }

  async function refreshConflicts() {
    let list;
    try {
      list = await api.getConflicts();
    } catch (e) {
      fill(conflictsBox, el("p", { class: "pair-err", role: "alert", text: message(e) }));
      return;
    }
    $keepAll().disabled = list.length === 0;
    if (!list.length) {
      fill(conflictsBox, el("div", { class: "card center muted", text: "No conflicts to review. When the same file changes on two computers, it shows up here." }));
      return;
    }
    const shown = list.slice(0, MAX_CONFLICT_ROWS);
    fill(conflictsBox, ...shown.map(conflictCard),
      list.length > shown.length ? el("p", { class: "muted", text: `Showing ${shown.length} of ${list.length}. Resolve these to see the rest.` }) : null,
    );
  }

  function $keepAll() {
    return conflictsTab.querySelector("#keep-all-newer");
  }

  function versionBox(label, from, f, which, id) {
    return el(
      "div",
      { class: `version ${which}` },
      el("div", { class: "version-label", text: label }),
      el("div", { class: "muted", text: from ? `From ${from}` : "From an unknown computer" }),
      f
        ? el("div", { text: `${fmtBytes(f.size)} · changed ${new Date(f.modified_ms).toLocaleString()}` })
        : el("div", { class: "muted", text: "Not there anymore" }),
      f ? el("button", { class: "btn small", "data-action": `reveal-${which}`, onclick: () => run(() => api.revealConflictFile(id, which)) }, "Show in folder") : null,
    );
  }

  function conflictCard(c) {
    const slash = c.path.lastIndexOf("/");
    const name = slash >= 0 ? c.path.slice(slash + 1) : c.path;
    const folder = slash >= 0 ? c.path.slice(0, slash) : "";
    const act = (choice, label, cls = "btn small") =>
      el("button", { class: cls, "data-action": choice, onclick: () => resolveConflict(c, choice) }, label);
    return el(
      "div",
      { class: "card conflict", "data-conflict": c.id },
      el("div", { class: "conflict-name", text: name }),
      el("div", { class: "muted", text: `${c.pair}${folder ? ` › ${folder.split("/").join(" › ")}` : ""} · ${ago(c.time_ms)}` }),
      el(
        "div",
        { class: "two-col versions" },
        versionBox("Kept: newer version", c.kept_from, c.current, "newer", c.id),
        versionBox("Saved: older version", c.other_from, c.other, "older", c.id),
      ),
      el(
        "div",
        { class: "pair-actions" },
        act("keep_newer", "Keep newer", "btn small primary"),
        act("keep_older", "Keep older"),
        act("keep_both", "Keep both"),
      ),
    );
  }

  async function resolveConflict(c, choice) {
    if (choice === "keep_older" && !api.confirm(`Put the older version of "${c.path}" back?\n\nIt replaces the newer version here, on Drive and on your other computers. Google Drive keeps the replaced version in the file's version history.`)) return;
    try {
      await api.resolveConflict(c.id, choice);
    } catch (e) {
      window.alert?.(message(e));
    }
    await refresh();
    await refreshConflicts();
  }

  async function keepAllNewer() {
    if (!api.confirm("Keep the newer version of every conflicted file?\n\nThe older copies are deleted from the recovery folder.")) return;
    try {
      const failed = await api.resolveAllConflicts("keep_newer");
      if (failed) window.alert?.(`${failed} could not be resolved; they are still listed.`);
    } catch (e) {
      window.alert?.(message(e));
    }
    await refresh();
    await refreshConflicts();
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
      p.stage === "transferring" && p.files?.length ? fileList(p.files) : null,
    );
  }

  // The files moving right now, each with its own bar (UI-018).
  function fileList(files) {
    const shown = files.slice(0, MAX_FILE_ROWS);
    const more = files.length - shown.length;
    return el(
      "ul",
      { class: "xfer-list", "aria-label": "Files being transferred" },
      ...shown.map((f) => fileRow(f)),
      more > 0 ? el("li", { class: "xfer-more muted", text: `+ ${more} more file${more === 1 ? "" : "s"} transferring` }) : null,
    );
  }

  function fileRow(f) {
    const slash = f.path.lastIndexOf("/");
    const name = slash >= 0 ? f.path.slice(slash + 1) : f.path;
    const folder = slash >= 0 ? f.path.slice(0, slash) : "";
    const pct = f.total ? Math.min(100, Math.floor((f.done / f.total) * 100)) : 0;
    const what = f.upload ? "Uploading" : "Downloading";
    return el(
      "li",
      { class: `xfer ${f.upload ? "up" : "down"}`, title: f.path, "data-file": f.path },
      el(
        "div",
        { class: "xfer-head" },
        el("span", { class: "xfer-dir", "aria-label": what, text: f.upload ? "↑" : "↓" }),
        el("span", { class: "xfer-name", text: name }),
        folder ? el("span", { class: "xfer-folder muted", text: folder }) : null,
        el("span", { class: "xfer-bytes muted", text: f.total ? `${fmtBytes(f.done)} of ${fmtBytes(f.total)} · ${pct}%` : what }),
      ),
      el("progress", { "aria-label": `${what} ${name}`, max: "100", value: String(pct) }),
    );
  }

  function renderDevices() {
    fill(devicesBody, ...state.devices.map((d) => el("tr", {}, el("td", { text: d.this ? `${d.name} (this computer)` : d.name }), el("td", { text: String(d.files) }), el("td", { text: ago(d.last_sync_ms) }))),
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
    fill(eventsBody, ...evs.map((e) =>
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
    filterHistory();
  }

  async function showTab(name) {
    for (const b of tabButtons) b.setAttribute("aria-selected", b.dataset.tab === name ? "true" : "false");
    homeTab.hidden = name !== "home";
    foldersTab.hidden = name !== "folders";
    devicesTab.hidden = name !== "devices";
    activityTab.hidden = name !== "activity";
    conflictsTab.hidden = name !== "conflicts";
    ownershipTab.hidden = name !== "ownership";
    if (name === "ownership") {
      await refreshOwnership();
      await refreshIncoming();
    }
    if (name === "conflicts") await refreshConflicts();
    settingsTab.hidden = name !== "settings";
    if (name === "activity") await refreshActivity();
  }

  tablist.addEventListener("keydown", (ev) => {
    const fwd = ev.key === "ArrowDown" || ev.key === "ArrowRight";
    if (!fwd && ev.key !== "ArrowUp" && ev.key !== "ArrowLeft") return;
    const i = tabButtons.indexOf(document.activeElement);
    if (i < 0) return;
    const next = tabButtons[(i + (fwd ? 1 : tabButtons.length - 1)) % tabButtons.length];
    next.focus();
    showTab(next.dataset.tab);
  });

  async function login() {
    const fromMenu = !!state?.signed_in;
    loggingIn = true;
    loginBtn.disabled = true;
    addAccountBtn.disabled = true;
    loginMsg.textContent = "Your browser is open on Google's sign-in page. Come back here when you're done.";
    try {
      const id = await api.login();
      loginMsg.textContent = "";
      if (id) {
        activeAccount = id;
        photoTried.delete(id);
        photos.delete(id);
      }
      accountMenu.hidden = true;
    } catch (e) {
      loginMsg.textContent = message(e);
      if (fromMenu) window.alert?.(message(e));
    } finally {
      loggingIn = false;
      loginBtn.disabled = false;
      addAccountBtn.disabled = false;
    }
    await refresh();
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
        ownership_batch: Number(sOwnBatch.value),
        ownership_wait_min: Number(sOwnWait.value),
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
    // A folder that moves keeps its account; a new folder or transfer picks one.
    add.account = (add.relocate && add.relocate.account_id) || activeAccount;
    fillAccountSelect(addAccountSel, add.account);
    addAccountRow.hidden = !!add.relocate || usableAccounts().length < 2;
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
    addTitle.textContent = add.mode === "transfer" && !add.relocate
      ? "Choose a folder you own to give away"
      : add.relocate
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
      fill(locationChip, icon("folder"), el("span", { text: label }));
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
    fill(locationChip, icon(add.stack.length > 1 ? "folder" : "places"), ...kids);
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
      fill(remoteList, ...PLACES.map(placeItem));
      return;
    }
    const query = add.source === "suggested" ? "recent" : add.source === "starred" ? "starred" : cur.id;
    fill(remoteList, el("li", { class: "empty", text: "Loading…" }));
    let folders;
    try {
      folders = await api.listDriveFolders(add.account, query);
    } catch (e) {
      fill(remoteList, el("li", { class: "empty", text: message(e) }));
      return;
    }
    showFolders(folders, cur && cur.id === "computers" ? "computer" : cur && cur.id === "drives" ? "drives" : "folder");
  }

  function showFolders(folders, kind) {
    const empty = {
      drives: "You are not a member of any shared drive.",
      computer: "No computers are backed up to this Google account.",
    }[kind] || "No folders here.";
    fill(remoteList, ...(folders.length ? folders.map((f) => folderItem(f, kind)) : [el("li", { class: "empty", text: empty })]));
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
        const f = await api.resolveDriveFolder(add.account, text);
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
    fill(remoteList, el("li", { class: "empty", text: "Searching…" }));
    try {
      showFolders(await api.searchDriveFolders(add.account, text), "folder");
    } catch (e) {
      fill(remoteList, el("li", { class: "empty", text: message(e) }));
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
    if (add.step === 1 && add.mode === "transfer" && !add.relocate) {
      const t = target();
      if (!t) return;
      if (t.owner !== "me") {
        addError.textContent = `You don't own "${t.name}", so you can't give it away. Folders in shared drives belong to the shared drive.`;
        return;
      }
      closeAdd();
      await giveFolder(t);
      return;
    }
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
      await api.addPair(add.account, add.chosen.id, localPath.value.trim());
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
