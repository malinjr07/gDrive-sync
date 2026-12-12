import fs from "node:fs";
import path from "node:path";

const bundleDir = path.resolve("target/release/bundle");
const exts = ["deb", "rpm", "exe", "msi"];

if (!fs.existsSync(bundleDir)) {
  process.exit(0);
}

const { version } = JSON.parse(
  fs.readFileSync(path.resolve("src-tauri/tauri.conf.json"), "utf8"),
);
const rawTag = (process.env.GDS_RELEASE_TAG || `v${version}`).trim();
const tag = rawTag.startsWith("v") ? rawTag : `v${rawTag}`;

function findFirstByExt(dir, ext) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (entry.name.startsWith("GD-Sync.") || entry.name.startsWith("GD-Sync-")) continue;
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      const hit = findFirstByExt(full, ext);
      if (hit) return hit;
    } else if (entry.isFile() && entry.name.endsWith(`.${ext}`)) {
      return full;
    }
  }
  return null;
}

for (const ext of exts) {
  const src = findFirstByExt(bundleDir, ext);
  if (src) {
    const dest = path.join(bundleDir, `GD-Sync-${tag}.${ext}`);
    fs.copyFileSync(src, dest);
    console.log(`Staged ${dest}`);
  }
}
