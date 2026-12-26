import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

import { markdown } from "./markdown.js";

// The website (src/website): what Hawk is, at /, and the docs at /docs. A
// relay serves dist-website when it's installed with it; any static host can,
// under a folder with HAWK_BASE (scripts/build-pages.sh does).
export default defineConfig({
  base: process.env.HAWK_BASE ?? "/",
  root: "website",
  publicDir: "../public",
  plugins: [markdown(), react()],
  build: {
    outDir: "../dist-website",
    emptyOutDir: true,
    // The film's frames stay files of their own, loaded as they're needed.
    assetsInlineLimit: 0,
  },
});
