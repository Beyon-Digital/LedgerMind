/**
 * Wires the shared @finops/api-client environment to the mobile platform:
 * expo/fetch (RN fetch lacks streaming bodies — SSE needs expo/fetch),
 * SecureStore token, AsyncStorage-backed tenant choice, workspace-switch
 * abort registry.
 */

import { fetch as expoFetch } from "expo/fetch";
import { configureClientEnvironment } from "@finops/api-client";

import {
  freshAccessToken,
  readAccessToken,
  renewSession,
  signOut,
} from "./auth";
import { runtimeConfig } from "./config";
import {
  activeTenantId,
  registerRequestController,
  releaseRequestController,
} from "./workspace";

let configured = false;

/** The same request carrying `to` where it carried `from`. */
function withToken(
  init: RequestInit | undefined,
  from: string | null,
  to: string | null,
): RequestInit | undefined {
  if (!from || !to || from === to) return init;
  const headers = new Headers(init?.headers);
  if (headers.get("authorization") === `Bearer ${from}`)
    headers.set("authorization", `Bearer ${to}`);
  return { ...init, headers };
}

async function reach(
  input: Parameters<typeof fetch>[0],
  init: RequestInit | undefined,
): Promise<Response> {
  try {
    // RN's built-in fetch can't stream response bodies — expo/fetch can, which
    // is what the copilot SSE event feed needs.
    return await (expoFetch as unknown as typeof fetch)(input, init);
  } catch (error) {
    // The platform's own text names a Swift file; say what happened instead.
    if (init?.signal?.aborted) throw error;
    throw new TypeError("Can't reach the server.");
  }
}

/** Sends with a session that is still good, renewing it as needed. Only a read
 * is repeated after a rejection: a 401 is not permission to send a money
 * command, upload or run twice. A session that cannot be renewed goes back to
 * sign-in. */
export const sessionFetch: typeof fetch = async (input, init) => {
  const asked = readAccessToken();
  const sent = asked ? await freshAccessToken() : null;
  const response = await reach(input, withToken(init, asked, sent));
  if (response.status !== 401 || !sent) return response;
  let current = readAccessToken();
  if (current === sent) current = await renewSession();
  if (!current) {
    if (readAccessToken() === sent) void signOut();
    return response;
  }
  if (!/^(GET|HEAD)$/i.test(init?.method ?? "GET")) return response;
  return reach(input, withToken(init, asked, current));
};

export function configureApiClient(): void {
  if (configured) return;
  configured = true;
  configureClientEnvironment({
    apiBaseUrl: () => runtimeConfig().apiBaseUrl,
    getAccessToken: () => readAccessToken(),
    getTenantId: () => activeTenantId(),
    registerAbortController: registerRequestController,
    releaseAbortController: releaseRequestController,
    fetchImpl: sessionFetch,
  });
}

export { accountingApi } from "@finops/api-client";
export type * from "@finops/api-client";
