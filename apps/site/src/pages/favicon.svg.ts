import type { APIRoute } from "astro";
import mark from "../../../web/public/brand/ledger-mark.svg?raw";

/** The favicon is the app's brand mark, served from its one source file. */
export const GET: APIRoute = () =>
  new Response(mark, { headers: { "Content-Type": "image/svg+xml; charset=utf-8" } });
