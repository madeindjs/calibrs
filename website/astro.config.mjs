import { defineConfig } from "astro/config";

export default defineConfig({
  // Served from a custom domain (set in Settings → Pages), so at the root: no base path.
  site: "https://calibrs.rsseau.fr",
  trailingSlash: "ignore",
  // Compression drops the line breaks between words and inline tags ("by<a>"), which
  // glues words to links. The page is small enough to ship as written.
  compressHTML: false,
});
