//! The customer's page: no sign-in, no session, no workspace. It must import
//! nothing that knows about any of them (`boundary.test.ts` holds it to that).

import { createRoot } from "react-dom/client";
import "@fontsource-variable/inter";

import { loadRuntimeConfig } from "../lib/runtime-config";
import "../tailwind.css";
import { PublicDocumentPage } from "./PublicDocumentPage";
import { linkOf } from "./link";
import "./page.css";

/** The address holds the key to the document: it is not indexed, and it is not
 * passed on as a referrer. */
function keepPrivate(): void {
  for (const [name, content] of [
    ["robots", "noindex, nofollow"],
    ["referrer", "no-referrer"],
  ] as const) {
    const meta = document.createElement("meta");
    meta.name = name;
    meta.content = content;
    document.head.append(meta);
  }
}

async function boot(): Promise<void> {
  keepPrivate();
  const { apiBaseUrl } = await loadRuntimeConfig();
  createRoot(document.getElementById("root")!).render(
    <PublicDocumentPage baseUrl={apiBaseUrl} link={linkOf(window.location.pathname)} />,
  );
}

void boot();
