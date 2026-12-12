import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

// The same paths as nginx in production (web/nginx.conf), so the app never needs CORS:
// /api/recon/*     -> recon-engine  (:8080)
// /api/extractor/* -> invoice-extractor (:8090)
const RECON = process.env.RECON_URL ?? "http://localhost:8080";
const EXTRACTOR = process.env.EXTRACTOR_URL ?? "http://localhost:8090";
// In development there is no nginx sign-in: this name stands in for the signed-in user.
const DEV_REVIEWER = process.env.DEV_REVIEWER ?? "dev";
const asReviewer = { "X-Reviewer": DEV_REVIEWER };

export default defineConfig({
  plugins: [
    react(),
    {
      // nginx answers /api/me in the container; this answers it in development.
      name: "dev-signed-in-user",
      configureServer(server) {
        server.middlewares.use("/api/me", (_req, res) => {
          res.setHeader("Content-Type", "application/json");
          res.end(JSON.stringify({ user: DEV_REVIEWER }));
        });
      },
    },
  ],
  server: {
    port: 3000,
    proxy: {
      "/api/recon": {
        target: RECON,
        rewrite: (p) => p.replace(/^\/api\/recon/, ""),
        headers: asReviewer,
      },
      "/api/extractor": {
        target: EXTRACTOR,
        rewrite: (p) => p.replace(/^\/api\/extractor/, ""),
        headers: asReviewer,
      },
    },
  },
  test: {
    environment: "jsdom",
    setupFiles: ["./src/test/setup.ts"],
  },
});
