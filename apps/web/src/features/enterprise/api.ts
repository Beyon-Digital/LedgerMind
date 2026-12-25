//! Query keys, who may see the enterprise controls, and the words for what the
//! server refuses.

import { useQuery } from "@tanstack/react-query";
import { ApiError, enterpriseRefusal } from "@finops/api-client";

import { getCapabilityScope } from "../../lib/preferences";
import { stale, workspaceKeys } from "../../lib/query";
import { isLocalRuntime } from "../../lib/runtime-config";
import { useActiveTenant } from "../../lib/ui-hooks";

export const enterpriseKeys = {
  all: (tenant: string) => [...workspaceKeys.tenant(tenant), "enterprise"] as const,
  roles: (tenant: string) => [...enterpriseKeys.all(tenant), "roles"] as const,
  duties: (tenant: string) => [...enterpriseKeys.all(tenant), "duties"] as const,
  exports: (tenant: string) => [...enterpriseKeys.all(tenant), "exports"] as const,
  apiKeys: (tenant: string) => [...enterpriseKeys.all(tenant), "api-keys"] as const,
  webhooks: (tenant: string) => [...enterpriseKeys.all(tenant), "webhooks"] as const,
  deliveries: (tenant: string) => [...enterpriseKeys.all(tenant), "deliveries"] as const,
};

/** What the signed-in person may open here. Nothing until the answer is in, and
 * nothing in the local app, which has one person and no address of its own. */
export function useEnterpriseAccess(): { owner: boolean; duties: boolean } {
  const tenant = useActiveTenant();
  const scope = useQuery({
    queryKey: workspaceKeys.capabilities(tenant),
    queryFn: ({ signal }) => getCapabilityScope({ signal }),
    staleTime: stale.tenants,
  });
  const owner = !isLocalRuntime() && scope.data?.role === "COMPANY_OWNER";
  return {
    owner,
    duties:
      owner ||
      (!isLocalRuntime() && (scope.data?.granted_capabilities.includes("audit:read") ?? false)),
  };
}

const GENERIC = "Something went wrong. Try again.";

const WORDS: ReadonlyArray<readonly [RegExp, string]> = [
  [/changed; reload/i, "This changed since you opened it. Close it and try again."],
  [
    /(holds|offers) this role/i,
    "People or open invitations still use this role. Give them another first.",
  ],
  [/role with this name/i, "A role with this name exists. Choose another name."],
  [/built-in role/i, "That is the name of a built-in role. Choose another name."],
  [/already being prepared/i, "An export is already being prepared."],
  [/resume the address/i, "Resume this address first."],
];

/** Why a call was refused, as a sentence. Never a code. */
export function enterpriseMessage(error: unknown): string {
  if (!(error instanceof ApiError)) return GENERIC;
  switch (enterpriseRefusal(error)) {
    case "capabilityNotGrantable":
      return "Something chosen here can never be given this way. Remove it.";
    case "capabilityNotHeld":
      return "You can only give what you have yourself.";
    case "secretsKeyUnavailable":
      return "This server can’t keep a signing secret yet. Ask whoever runs it to set ADMIN_SECRETS_KEY.";
    default:
  }
  const reason = error.message
    .replace(/^\[[A-Z_]+\]\s*/, "")
    .replace(/\s*\(\d{3}\)\s*$/, "")
    .trim();
  const known = WORDS.find(([pattern]) => pattern.test(reason))?.[1];
  if (known && error.status === 409) return known;
  if (error.status === 403) return "Only the workspace owner can do that.";
  if (error.status === 404) return "That is no longer here. Reload and try again.";
  if ((error.status === 400 || error.status === 409 || error.status === 422) && reason) {
    if (known) return known;
    return reason.charAt(0).toUpperCase() + reason.slice(1) + (/[.!?]$/.test(reason) ? "" : ".");
  }
  return GENERIC;
}
