export type CollaborationStatus = "connected" | "disconnected";

export function getCollaborationStatusFromUrl(url: string): CollaborationStatus {
  return url.startsWith("ws") ? "connected" : "disconnected";
}
