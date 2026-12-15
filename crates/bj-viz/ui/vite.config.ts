import { defineConfig } from "vite";

// Tauri loads the dev server at a fixed port (tauri.conf.json `devUrl`).
export default defineConfig({
  clearScreen: false,
  server: { port: 5173, strictPort: true },
  build: { target: "es2022", outDir: "dist", emptyOutDir: true },
});
