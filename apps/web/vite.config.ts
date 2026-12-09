import path from "node:path";
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// In dev the Rust server runs on :4000; proxy the API and Socket.IO so the web
// app stays same-origin and the session cookie just works.
const API_TARGET = process.env.CASATUNE_API ?? "http://localhost:4000";

export default defineConfig({
  plugins: [react()],
  // Tauri expects a fixed port and a clear screen it doesn't fight over.
  clearScreen: false,
  server: {
    port: 3000,
    strictPort: true,
    proxy: {
      "/api": { target: API_TARGET, changeOrigin: false },
      "/socket.io": { target: API_TARGET, ws: true },
    },
  },
  build: {
    rollupOptions: {
      input: {
        main: path.resolve(__dirname, "index.html"),
        // The livestream picture, opened by LiveKit Egress (src/streamLayout).
        streamLayout: path.resolve(__dirname, "stream-layout.html"),
      },
    },
  },
  resolve: {
    alias: {
      "@": path.resolve(__dirname, "./src"),
    },
  },
});
