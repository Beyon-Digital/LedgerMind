//! A report as a file, handed to the system's share sheet. The server writes it,
//! whole and with the cells the screen shows; the phone only carries it.

import {
  ApiError,
  type ReportFileRequest,
  type ReportFormat,
} from "@finops/api-client";

import { shareDownload } from "./documents";

export type { ReportFileRequest, ReportFormat };

export async function shareReport(
  request: ReportFileRequest,
  format: ReportFormat,
): Promise<void> {
  const query = new URLSearchParams();
  for (const [name, value] of Object.entries({ ...request, format }))
    if (value !== undefined) query.set(name, value);
  await shareDownload(
    `/api/v2/finance/reads/reporting/export?${query.toString()}`,
    `${request.report}.${format}`,
    format === "pdf"
      ? { mimeType: "application/pdf", UTI: "com.adobe.pdf" }
      : {
          mimeType: "text/csv",
          UTI: "public.comma-separated-values-text",
        },
  );
}

/** Why a report could not become a file, or null without words for it. */
export function reportRefusal(error: unknown): string | null {
  const text = error instanceof Error ? error.message : "";
  if (/nothing_to_export/.test(text)) return "There is nothing in this report.";
  if (/export_too_large/.test(text))
    return "This report is too long for one file. Choose a shorter period.";
  if (/unsupported_glyphs/.test(text))
    return "The PDF cannot show some of these letters. Share it as CSV instead.";
  if (/capability:/.test(text)) return "Your role here can’t share reports.";
  return error instanceof ApiError && error.kind === "network"
    ? error.message
    : null;
}
