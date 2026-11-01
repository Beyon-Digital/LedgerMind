import { requestJson } from "./http";
export interface GmailPart {
  filename?: string;
  mimeType?: string;
  body?: { attachmentId?: string; data?: string; size?: number };
  parts?: GmailPart[];
  headers?: Array<{ name: string; value: string }>;
}
export interface GmailMessage {
  id: string;
  snippet?: string;
  payload?: GmailPart;
}
export const gmailApi = {
  status: () =>
    requestJson<{ configured: boolean; connected: boolean }>(
      "/api/v1/local/gmail/status",
    ),
  connect: () =>
    requestJson<{ authorization_url: string; browser_opened: boolean }>(
      "/api/v1/local/gmail/connect",
      {
        method: "POST",
      },
    ),
  disconnect: () =>
    requestJson<{ connected: boolean }>("/api/v1/local/gmail/disconnect", {
      method: "POST",
    }),
  search: (period: string, pageToken?: string) =>
    requestJson<{ messages?: Array<{ id: string }>; nextPageToken?: string }>(
      `/api/v1/local/gmail/search?period=${encodeURIComponent(period)}${pageToken ? `&page_token=${encodeURIComponent(pageToken)}` : ""}`,
    ),
  message: (id: string) =>
    requestJson<GmailMessage>(
      `/api/v1/local/gmail/message?id=${encodeURIComponent(id)}`,
    ),
  attachment: (id: string, attachmentId: string) =>
    requestJson<{ data: string; size: number }>(
      `/api/v1/local/gmail/attachment?id=${encodeURIComponent(id)}&attachment_id=${encodeURIComponent(attachmentId)}`,
    ),
};
export function gmailAttachments(part?: GmailPart): GmailPart[] {
  return [
    ...(part?.filename && (part.body?.attachmentId || part.body?.data)
      ? [part]
      : []),
    ...(part?.parts ?? []).flatMap(gmailAttachments),
  ];
}
export function gmailHeader(message: GmailMessage, name: string): string {
  return (
    message.payload?.headers?.find(
      (h) => h.name.toLowerCase() === name.toLowerCase(),
    )?.value ?? ""
  );
}
