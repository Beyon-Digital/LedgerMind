import type { APIRoute } from "astro";
import { SITE_URL } from "../config";

/**
 * The legal placeholders are not disallowed here on purpose: a crawler has to
 * fetch a page to see its noindex tag.
 */
export const GET: APIRoute = () =>
  new Response(`User-agent: *\nAllow: /\n\nSitemap: ${SITE_URL}/sitemap.xml\n`, {
    headers: { "Content-Type": "text/plain; charset=utf-8" },
  });
