/**
 * Wires the shared @finops/api-client environment to the mobile platform:
 * expo/fetch (RN fetch lacks streaming bodies — SSE needs expo/fetch),
 * SecureStore token, AsyncStorage-backed tenant choice, workspace-switch
 * abort registry.
 */

import { fetch as expoFetch } from "expo/fetch";
import { configureClientEnvironment } from "@finops/api-client";

import { readAccessToken } from "./auth";
import { runtimeConfig } from "./config";
import {
  activeTenantId,
  registerRequestController,
  releaseRequestController,
} from "./workspace";

let configured = false;

export function configureApiClient(): void {
  if (configured) return;
  configured = true;
  configureClientEnvironment({
    apiBaseUrl: () => runtimeConfig().apiBaseUrl,
    getAccessToken: () => readAccessToken(),
    getTenantId: () => activeTenantId(),
    registerAbortController: registerRequestController,
    releaseAbortController: releaseRequestController,
    // RN's built-in fetch can't stream response bodies — expo/fetch can,
    // which is what the copilot SSE event feed needs.
    fetchImpl: expoFetch as unknown as typeof fetch,
  });
}

export { accountingApi } from "@finops/api-client";
export type * from "@finops/api-client";
