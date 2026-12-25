//! A stand-in for the server: canned reads by the end of their path, and every
//! command that was sent, answered as the test says.

import {
  configureClientEnvironment,
  resetClientEnvironment,
} from "@finops/api-client";

export interface Sent {
  operation: string;
  key: string;
  payload: Record<string, unknown>;
}

export const receipt = (
  state: string,
  extra: Record<string, unknown> = {},
) => ({ receipt: { state, error_code: null, error_reason: null, ...extra } });

export const page = (items: unknown[]) => ({ items, next_cursor: null });

export class StandIn {
  sent: Sent[] = [];
  /** An answer, or a function of what was asked. */
  reads: Record<string, unknown> = {};
  /** An `Error` is a lost answer; a `Response` is one with its own status. */
  answer: (command: Sent) => unknown = () =>
    receipt("SUCCEEDED", { result: {} });

  /** `asked` collects every read, with its query. */
  start(asked?: string[]): void {
    configureClientEnvironment({
      apiBaseUrl: () => "https://books.test",
      getAccessToken: () => "token",
      getTenantId: () => "t1",
      registerAbortController: () => undefined,
      releaseAbortController: () => undefined,
      fetchImpl: (async (input: unknown, init?: RequestInit) => {
        const path = new URL(String(input)).pathname;
        const operation = /\/commands\/([^/?]+)$/.exec(path)?.[1];
        if (!operation) asked?.push(String(input));
        const json = (body: unknown, status = 200) =>
          new Response(JSON.stringify(body), { status });
        if (operation) {
          const body = JSON.parse(String(init?.body)) as {
            idempotency_key: string;
            payload: Record<string, unknown>;
          };
          const command = {
            operation,
            key: body.idempotency_key,
            payload: body.payload,
          };
          this.sent.push(command);
          const out = this.answer(command);
          if (out instanceof Response) return out;
          if (out instanceof Error) throw out;
          return json(out);
        }
        // As the server says it for a command it has no record of.
        if (path.includes("/outcomes/"))
          return json({ found: false, status: "unknown_or_ambiguous" });
        const name = Object.keys(this.reads).find((key) => path.endsWith(key));
        if (!name) return json({ error: { message: `no ${path}` } }, 404);
        const read = this.reads[name];
        // A read that is asked something answers what it was asked.
        const out =
          typeof read === "function"
            ? (read as (body: unknown, url: URL) => unknown)(
                init?.body ? JSON.parse(String(init.body)) : null,
                new URL(String(input)),
              )
            : read;
        return out instanceof Response ? out : json(out);
      }) as unknown as typeof fetch,
    });
  }

  stop(): void {
    resetClientEnvironment();
  }
}
