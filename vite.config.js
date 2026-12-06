import { defineConfig } from "vite";

// The UI lives in ./ui and is built to ./dist, which Tauri bundles.
export default defineConfig({
  root: "ui",
  clearScreen: false,
  server: { port: 1420, strictPort: true, host: "127.0.0.1" },
  envPrefix: ["VITE_", "TAURI_ENV_"],
  build: {
    outDir: "../dist",
    emptyOutDir: true,
    target: "es2022",
    sourcemap: false,
  },
  test: {
    root: ".",
    environment: "jsdom",
    include: ["ui/tests/**/*.test.js"],
  },
});
