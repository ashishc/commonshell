import { renameSync, writeFileSync } from "node:fs";
import { defineConfig, type Plugin } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

// The phone web app (pwa.html, src/pwa): a static site, built into dist-pwa
// with its page as index.html. Run scripts/build-cs-web.sh first.
// Each build's stamp: compiled into the app and written to version.json, so an
// app left open on a phone can tell a newer build was deployed (src/pwa/update.ts).
const BUILD = new Date().toISOString();

const asIndex: Plugin = {
  name: "pwa-index",
  apply: "build",
  closeBundle() {
    renameSync("dist-pwa/pwa.html", "dist-pwa/index.html");
    writeFileSync("dist-pwa/version.json", JSON.stringify({ build: BUILD }) + "\n");
  },
};

export default defineConfig({
  plugins: [react(), tailwindcss(), asIndex],
  define: { __PWA_BUILD__: JSON.stringify(BUILD) },
  clearScreen: false,
  publicDir: "pwa-public",
  // Localhost only, for development and tests.
  server: { host: "127.0.0.1", port: 1440, strictPort: true },
  build: {
    target: "es2022",
    outDir: "dist-pwa",
    emptyOutDir: true,
    rollupOptions: { input: "pwa.html" },
  },
});
