import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";
import path from "node:path";

// Tauri sabit bir port bekler; hata durumunda başka porta kaymasın.
export default defineConfig({
  plugins: [react(), tailwindcss()],
  resolve: { alias: { "@": path.resolve(import.meta.dirname, "src") } },
  clearScreen: false,
  server: { port: 1420, strictPort: true, watch: { ignored: ["**/src-tauri/**"] } },
  envPrefix: ["VITE_", "TAURI_ENV_"],
  build: {
    target: "safari16",
    outDir: "dist",
    // Menü çubuğu paneli (P01) ve "İndirme tamamlandı" penceresi (C05) ayrı giriş noktaları.
    rollupOptions: {
      input: {
        main: path.resolve(import.meta.dirname, "index.html"),
        panel: path.resolve(import.meta.dirname, "panel.html"),
        done: path.resolve(import.meta.dirname, "done.html"),
        progress: path.resolve(import.meta.dirname, "progress.html"),
        drop: path.resolve(import.meta.dirname, "drop.html"),
        mini: path.resolve(import.meta.dirname, "mini.html"),
      },
    },
  },
});
