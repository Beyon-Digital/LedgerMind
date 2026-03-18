/**
 * Yjs collaboration provider for real-time multi-user editing.
 * Connects to a HocusPocus WebSocket server for CRDT-based sync.
 */

const HOCUSPOCUS_URL = import.meta.env.VITE_HOCUSPOCUS_URL ?? "ws://localhost:1234";

export interface CollaborationProvider {
  connect: (documentId: string) => void;
  disconnect: () => void;
  isConnected: boolean;
}

/**
 * Creates a collaboration provider for a given document.
 * In production, this integrates with Yjs + HocusPocus.
 * Currently provides a stub implementation.
 */
export function createCollaborationProvider(): CollaborationProvider {
  let connected = false;

  return {
    connect(documentId: string) {
      console.info(`[Collaboration] Connecting to ${HOCUSPOCUS_URL} for document: ${documentId}`);
      connected = true;
    },
    disconnect() {
      console.info("[Collaboration] Disconnected");
      connected = false;
    },
    get isConnected() {
      return connected;
    },
  };
}
