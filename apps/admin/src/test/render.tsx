import type { ReactElement } from "react";

import { render } from "@testing-library/react";

import { App, configureApi, createQueryClient } from "@/app/App";
import { clearLocalSession, setLocationAssign } from "@/lib/auth";

import { type FakeBackend, createFakeBackend, fakeFetch } from "./fake-backend";

export interface Harness {
  backend: FakeBackend;
  fetchSpy: ReturnType<typeof vi.fn>;
  /** Navigations away from the app (the end-session redirect), in order. */
  navigations: string[];
}

/**
 * Mount the full app against an in-memory backend with a signed-in session.
 * `path` sets the initial URL. Pass `token: null` to start signed out.
 */
export function renderApp(
  options: {
    path?: string;
    token?: string | null;
    backend?: FakeBackend;
    /** Runs after the session is reset and before mounting, to seed storage or stub fetch. */
    before?: () => void;
  } = {},
): Harness & ReturnType<typeof render> {
  const backend = options.backend ?? createFakeBackend();
  const serveApi = fakeFetch(backend);
  // Admin API calls hit the fake backend; the authorization server's revoke endpoint just
  // answers 200, as RFC 7009 says it does. Nothing here touches the network.
  const fetchSpy = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) =>
    String(input).includes("/oauth/") ? new Response(null, { status: 200 }) : serveApi(input, init),
  );
  vi.stubGlobal("fetch", fetchSpy);
  const navigations: string[] = [];
  setLocationAssign((url) => void navigations.push(url));
  clearLocalSession();
  if (options.token !== null) {
    window.sessionStorage.setItem("ledgermind.admin.access_token", options.token ?? "test-token");
  }
  options.before?.();
  window.history.replaceState(null, "", options.path ?? "/");
  configureApi(fetchSpy as unknown as typeof fetch);
  const queryClient = createQueryClient({ retry: false });
  const view = render((<App queryClient={queryClient} />) as ReactElement);
  return { ...view, backend, fetchSpy, navigations };
}
