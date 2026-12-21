/// <reference types="vitest/config" />
import { readFileSync } from "node:fs";
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

const pageVersion = JSON.parse(readFileSync(new URL("./package.json", import.meta.url), "utf8")).version;

export default defineConfig(({ command }) => ({
  plugins: [react()],
  // The page keeps this. The phone compares it with the daemon's version.
  define: { __CREW_PAGE_VERSION__: JSON.stringify(pageVersion) },
  // Production uses relative URLs for Tauri's custom protocol.
  // Dev uses `/` so Vite HMR (port 1420, started by cargo run) can resolve modules.
  base: command === "build" ? "./" : "/",
  build: {
    outDir: "dist",
    emptyOutDir: true,
    target: "es2021",
  },
  clearScreen: false,
  test: {
    setupFiles: ["src/testStorage.ts"],
  },
  server: {
    host: "127.0.0.1",
    port: 1420,
    strictPort: true,
    watch: {
      ignored: ["**/target/**", "**/*.rs"],
    },
  },
}));
