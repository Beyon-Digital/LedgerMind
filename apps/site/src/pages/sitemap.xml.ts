import type { APIRoute } from "astro";
import { SITE_URL } from "../config";
import { pageList } from "../data/pages";

/** Only indexable pages are listed; the legal placeholders stay out. */
export const GET: APIRoute = () => {
  const urls = pageList
    .filter((page) => page.indexable)
    .map((page) => `  <url><loc>${new URL(page.path, SITE_URL).href}</loc></url>`)
    .join("\n");
  const xml = `<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">\n${urls}\n</urlset>\n`;
  return new Response(xml, { headers: { "Content-Type": "application/xml; charset=utf-8" } });
};
