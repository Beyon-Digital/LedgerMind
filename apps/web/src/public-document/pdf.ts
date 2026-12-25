//! The PDF, fetched so a refusal is told in words instead of opening a page of
//! code. Sent like every call of this page: no sign-in, no referrer.

import { publicDocumentApi, type PublicDocumentFailure } from "@finops/api-client";

/** A name a phone and a computer can both save. */
export const pdfName = (name: string): string =>
  `${name.replace(/[^\p{L}\p{N}]+/gu, "-").replace(/^-|-$/g, "") || "document"}.pdf`;

/** Saves the file; answers why it could not, or `null`. */
export async function downloadPdf(
  baseUrl: string,
  token: string,
  name: string,
): Promise<PublicDocumentFailure | null> {
  try {
    const response = await fetch(publicDocumentApi.pdfUrl(baseUrl, token), {
      credentials: "omit",
      cache: "no-store",
      referrerPolicy: "no-referrer",
    });
    if (response.status === 404) return "closed";
    if (response.status === 429) return "busy";
    if (response.status === 422) return "no_pdf";
    if (!response.ok) return "unavailable";
    const url = URL.createObjectURL(await response.blob());
    const anchor = document.createElement("a");
    anchor.href = url;
    anchor.download = pdfName(name);
    anchor.click();
    // Safari reads the address after the click has returned.
    setTimeout(() => URL.revokeObjectURL(url), 60_000);
    return null;
  } catch {
    return "unavailable";
  }
}
