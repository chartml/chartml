import { defineConfig } from "cf/config";

// Publishes the built docs as plain files. .github/workflows/deploy-docs.yml
// runs the deployment. chartml.org is attached in the Cloudflare dashboard,
// under this Worker's Domains.
export default defineConfig({
  worker: {
    name: "chartml-docs",
    compatibilityDate: "2026-12-28",
    workersDev: false,
    previewUrls: false,
    assets: {
      notFoundHandling: "404-page",
    },
  },
});
