import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

// Dev server on 5173: the Keycloak `medina-web` client allows this origin.
// `/api` and `/health` are proxied to the Rust API, so the browser sees one
// origin and the API needs no CORS setup in development.
export default defineConfig({
  plugins: [react(), tailwindcss()],
  server: {
    port: 5173,
    strictPort: true,
    proxy: {
      "/api": { target: "http://127.0.0.1:8080", changeOrigin: false },
      "/health": { target: "http://127.0.0.1:8080", changeOrigin: false },
    },
  },
  preview: { port: 5173, strictPort: true },
});
