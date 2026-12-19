import { defineConfig } from "vitest/config";
import { svelte } from "@sveltejs/vite-plugin-svelte";
import pkg from "./package.json" with { type: "json" };

// Tauri serves `dist` from its own protocol and runs `npm run dev` on port 1420 (tauri.conf.json).
export default defineConfig({
  plugins: [svelte()],
  base: "./",
  clearScreen: false,
  envPrefix: ["VITE_", "TAURI_ENV_"],
  server: { port: 1420, strictPort: true, host: "127.0.0.1", watch: { ignored: ["**/src-tauri/**", "**/crates/**"] } },
  build: { outDir: "dist", emptyOutDir: true, target: "es2022", sourcemap: false, chunkSizeWarningLimit: 4000 },
  define: { __APP_VERSION__: JSON.stringify(pkg.version) },
  test: { include: ["src/**/*.test.ts"], environment: "node" },
});
