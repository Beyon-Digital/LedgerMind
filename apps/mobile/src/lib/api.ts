/**
 * Wires the shared @finops/api-client environment to the mobile platform:
 * expo/fetch (RN fetch lacks streaming bodies — SSE needs expo/fetch),
 * SecureStore token, AsyncStorage-backed tenant choice, workspace-switch
 * abort registry.
 */

import { fetch as expoFetch } from "expo/fetch";
import { configureClientEnvironment } from "@finops/api-client";

import { readAccessToken, signOut } from "./auth";
import { runtimeConfig } from "./config";
import {
  activeTenantId,
  registerRequestController,
  releaseRequestController,
} from "./workspace";

let configured = false;

/** An expired or revoked session goes back to sign-in instead of leaving every
 * read failing: there is no refresh token to renew it with. The rejected request
 * is not repeated, and a 401 for an older token changes nothing. */
export const sessionFetch: typeof fetch = async (input, init) => {
  const token = readAccessToken();
  // RN's built-in fetch can't stream response bodies — expo/fetch can, which is
  // what the copilot SSE event feed needs.
  let response: Response;
  try {
    response = await (expoFetch as unknown as typeof fetch)(input, init);
  } catch (error) {
    // The platform's own text names a Swift file; say what happened instead.
    if (init?.signal?.aborted) throw error;
    throw new TypeError("Can't reach the server.");
  }
  if (response.status === 401 && token && token === readAccessToken())
    void signOut();
  return response;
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
