import { defineConfig } from "astro/config";

// The public address of the marketing site. The app itself lives on
// app.ledgerminds.site (see src/config.ts).
export default defineConfig({
  site: "https://ledgerminds.site",
  output: "static",
  trailingSlash: "always",
  build: { format: "directory" },
  devToolbar: { enabled: false },
});
