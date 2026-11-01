import {
  accountingApi as sharedAccountingApi,
  configureClientEnvironment,
  type MediaObject,
  type TenantsPayload,
} from "@finops/api-client";

import {
  activeTenantId,
  registerRequestController,
  releaseRequestController,
  resolveActiveWorkspace,
} from "./active-workspace";
import { getValidAccessToken } from "./auth-session";
import { runtimeConfig } from "./runtime-config";
import { sessionFetch } from "./session-fetch";

// Wire the shared REST client to the web environment: lazy runtime-config
// base URL, session-aware access token, explicit active-tenant header, and
// the workspace-switch abort registry (a switch aborts every in-flight read).
configureClientEnvironment({
  apiBaseUrl: () => runtimeConfig().apiBaseUrl,
  getAccessToken: getValidAccessToken,
  getTenantId: () => activeTenantId(),
  registerAbortController: registerRequestController,
  releaseAbortController: releaseRequestController,
  fetchImpl: sessionFetch,
});

export {
  ApiError,
  errorKind,
  requestJson,
  apiFetch,
  scaledMoney,
  formatScaled,
  sumMoney,
} from "@finops/api-client";
export type { CallOptions, StreamedResponse, ApiErrorKind } from "@finops/api-client";
export type * from "@finops/api-client";

/** Web adapter: the shared API surface plus web-only details — the workspace
 * resolver on `tenants()` (localStorage persistence) and File/Blob media
 * helpers. */
export const accountingApi = {
  ...sharedAccountingApi,
  tenants: async (options: Parameters<typeof sharedAccountingApi.tenants>[0] = {}) => {
    const payload = (await sharedAccountingApi.tenants(options)) as TenantsPayload;
    // resolveActiveWorkspace MUST run here — it persists the choice and
    // sets the tenant for subsequent requests. The returned `workspace` is a
    // fetch-time snapshot: live label/id belong to `activeWorkspace()` —
    // do not render the snapshot across workspace switches.
    const workspace = resolveActiveWorkspace(payload);
    return { ...payload, workspace };
  },
  uploadMedia: async (file: File): Promise<MediaObject> =>
    sharedAccountingApi.uploadMedia({
      name: file.name,
      contentType: file.type || "application/octet-stream",
      body: file,
    }),
  downloadMedia: async (id: string): Promise<{ blob: Blob; name: string }> => {
    const { bytes, name } = await sharedAccountingApi.downloadMedia(id);
    return { blob: new Blob([bytes]), name };
  },
};
