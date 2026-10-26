/** Development-only sign-in seam. Production uses configured OIDC PKCE.
 * No verification email is sent: development previews explicitly accept any
 * six digits and mint a token through the opt-in `/dev/token` issuer. This
 * seam stays unavailable in deployed builds and packaged local runtimes. */

import { readAccessToken } from "./auth";
import { acceptLegacyAccessToken } from "./auth-session";
import { isLocalRuntime, runtimeConfig } from "./runtime-config";

export interface EmailCodeResult {
  delivered: boolean;
  /** Honest reason when delivery is impossible. */
  reason?: string;
}

export interface EmailVerifyResult {
  /** Access token to persist as the session when verification succeeds. */
  token: string;
}

export class EmailAuthUnavailable extends Error {
  constructor(readonly reason: string) {
    super(reason);
    this.name = "EmailAuthUnavailable";
  }
}

const CODE_PATTERN = /^\d{6}$/;

let devProbe: Promise<boolean> | null = null;

/** Whether the dev-auth issuer (`/dev/token`, CORE_DEV_AUTH=1) is mounted.
 * Probed once per load — the route exists only on dev stacks. */
export function devAuthAvailable(): Promise<boolean> {
  // Never mint a development bearer just to discover methods in a deployed
  // client or the packaged local runtime.
  if (!import.meta.env.DEV || isLocalRuntime()) return Promise.resolve(false);
  devProbe ??= (async () => {
    try {
      const response = await fetch(`${runtimeConfig().apiBaseUrl}/dev/token`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: "{}",
      });
      return response.ok;
    } catch {
      return false;
    }
  })();
  return devProbe;
}

/** Ask for a sign-in code. No email transport is configured; the development
 * preview accepts a code entered by the tester and labels it accordingly. */
export async function requestEmailCode(email: string): Promise<EmailCodeResult> {
  void email; // the seam has no transport yet — a real code endpoint will need it
  if (await devAuthAvailable()) return { delivered: true };
  return {
    delivered: false,
    reason:
      "Email sign-in is not configured on this LedgerMind server. Continue with single sign-on instead.",
  };
}

/** Verify a typed code. Dev-auth path: `POST /dev/token` mints the session
 * bearer — any 6-digit code passes, matching the dev issuer's contract. In
 * production the seam throws `EmailAuthUnavailable` (never a fake token). */
export async function verifyEmailCode(email: string, code: string): Promise<EmailVerifyResult> {
  if (!CODE_PATTERN.test(code)) {
    throw new Error("Enter the 6-digit code.");
  }
  if (!(await devAuthAvailable())) {
    throw new EmailAuthUnavailable(
      "Email sign-in is not configured on this LedgerMind server. Continue with single sign-on instead.",
    );
  }
  const response = await fetch(`${runtimeConfig().apiBaseUrl}/dev/token`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({}),
  });
  if (!response.ok) {
    throw new Error(`Sign-in failed (${response.status})`);
  }
  const body = (await response.json()) as { token?: string; access_token?: string };
  const token = body.token ?? body.access_token;
  if (!token) throw new Error("The dev issuer returned no token");
  return { token };
}

/** Persist a minted token — same slot the OIDC callback writes. */
export function acceptToken(token: string): void {
  acceptLegacyAccessToken(token);
}

export { readAccessToken };
