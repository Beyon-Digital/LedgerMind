export type CollaborationStatus = "connected" | "disconnected";

export function getCollaborationStatus(url: string): CollaborationStatus {
  return url.startsWith("ws") ? "connected" : "disconnected";
}
