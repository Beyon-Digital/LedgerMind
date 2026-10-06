import type { AiuxSessionLike, AiuxSnapshot } from "./types";

/**
 * Host-driven `AiuxSessionLike`: the app builds an `AiuxSnapshot` from its own
 * state (react-query data, SSE buffers) and pushes each revision through
 * `update`; subscribers (the vendored `useSessionSnapshot`) republish to React.
 */
export class EmitterSession implements AiuxSessionLike {
  private current: AiuxSnapshot;
  private readonly listeners = new Set<(snapshot: unknown) => void>();

  constructor(initial: AiuxSnapshot = {}) {
    this.current = initial;
  }

  snapshot(): unknown {
    return this.current;
  }

  update(next: AiuxSnapshot): void {
    this.current = next;
    for (const listener of this.listeners) listener(next);
  }

  subscribe(listener: (snapshot: unknown) => void): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }
}
