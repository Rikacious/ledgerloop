import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// The same paths as nginx in production (web/nginx.conf), so the app never needs CORS:
// /api/recon/*     -> recon-engine  (:8080)
// /api/extractor/* -> invoice-extractor (:8090)
const RECON = process.env.RECON_URL ?? "http://localhost:8080";
const EXTRACTOR = process.env.EXTRACTOR_URL ?? "http://localhost:8090";

export default defineConfig({
  plugins: [react()],
  server: {
    port: 3000,
    proxy: {
      "/api/recon": { target: RECON, rewrite: (p) => p.replace(/^\/api\/recon/, "") },
      "/api/extractor": { target: EXTRACTOR, rewrite: (p) => p.replace(/^\/api\/extractor/, "") },
    },
  },
});
