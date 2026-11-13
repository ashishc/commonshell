import { renameSync } from "node:fs";
import { defineConfig, type Plugin } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

// The phone web app (pwa.html, src/pwa): a static site, built into dist-pwa
// with its page as index.html. Run scripts/build-pf-web.sh first.
const asIndex: Plugin = {
  name: "pwa-index",
  apply: "build",
  closeBundle() {
    renameSync("dist-pwa/pwa.html", "dist-pwa/index.html");
  },
};

export default defineConfig({
  plugins: [react(), tailwindcss(), asIndex],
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
