import * as Y from "yjs";
import { HocuspocusProvider } from "@hocuspocus/provider";

const HOCUSPOCUS_URL = import.meta.env.VITE_HOCUSPOCUS_URL ?? "ws://jae.local:1234";
const COLLABORATION_NAMESPACE = "collaboration";

type Listener = (state: Record<string, unknown>) => void;
type MetaListener = (meta: { status: string; presence: number }) => void;

export interface CollaborationProvider {
  connect: (documentId: string, readOnly?: boolean) => void;
  disconnect: () => void;
  subscribe: (listener: Listener) => () => void;
  subscribeMeta: (listener: MetaListener) => () => void;
  getState: () => Record<string, unknown>;
  setState: (state: Record<string, unknown>) => void;
  setUser: (name: string) => void;
  readonly isConnected: boolean;
  readonly presence: number;
  readonly status: string;
}

function toCollaborationDocumentName(documentId: string): string {
  return `${COLLABORATION_NAMESPACE}:${documentId}`;
}

export function createCollaborationProvider(): CollaborationProvider {
  let ydoc: Y.Doc | null = null;
  let provider: HocuspocusProvider | null = null;
  let formMap: Y.Map<string> | null = null;
  let connected = false;
  let presence = 1;
  let status = "disconnected";
  const listeners = new Set<Listener>();
  const metaListeners = new Set<MetaListener>();

  const emitState = () => {
    const raw = formMap?.get("state");
    if (!raw) return;
    try {
      const parsed = JSON.parse(raw) as Record<string, unknown>;
      listeners.forEach((listener) => listener(parsed));
    } catch {
      // ignore malformed shared payloads
    }
  };

  const emitMeta = () => {
    metaListeners.forEach((listener) => listener({ status, presence }));
  };

  return {
    connect(documentId: string, readOnly = false) {
      ydoc = new Y.Doc();
      formMap = ydoc.getMap<string>("form");
      provider = new HocuspocusProvider({
        url: HOCUSPOCUS_URL,
        name: toCollaborationDocumentName(documentId),
        document: ydoc,
      });
      formMap.observe(() => emitState());
      provider.on("status", (event: { status: string }) => {
        status = event.status;
        connected = status === "connected";
        emitMeta();
      });
      const awareness = provider.awareness;
      awareness?.on("change", () => {
        presence = awareness.getStates().size ?? 1;
        emitMeta();
      });
      provider.on("synced", () => emitState());
      provider.setAwarenessField("readonly", readOnly);
      emitMeta();
    },
    disconnect() {
      provider?.destroy();
      ydoc?.destroy();
      provider = null;
      ydoc = null;
      formMap = null;
      connected = false;
      presence = 0;
      status = "disconnected";
      emitMeta();
    },
    subscribe(listener: Listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    subscribeMeta(listener: MetaListener) {
      metaListeners.add(listener);
      listener({ status, presence });
      return () => metaListeners.delete(listener);
    },
    getState() {
      const raw = formMap?.get("state");
      if (!raw) return {};
      try {
        return JSON.parse(raw) as Record<string, unknown>;
      } catch {
        return {};
      }
    },
    setState(state: Record<string, unknown>) {
      if (!formMap) return;
      formMap.set("state", JSON.stringify(state));
      emitState();
    },
    setUser(name: string) {
      provider?.setAwarenessField("user", { name });
    },
    get isConnected() {
      return connected;
    },
    get presence() {
      return presence;
    },
    get status() {
      return status;
    },
  };
}
