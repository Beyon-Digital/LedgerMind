//! UX v2.0.1 lifecycle lane — the email-code sign-in transport seam.
//!
//! LedgerMind's SPA signs in via OIDC PKCE (`beginSignIn`); there is no
//! production email/OTP endpoint — and the lane is forbidden from inventing
//! auth APIs in `apps/core`. This module is the mocked seam the sign-in /
//! verify-code screens bind to:
//!
//!   * `requestEmailCode` / `verifyEmailCode` go through a narrow transport
//!     interface so a real code endpoint can drop in later;
//!   * in dev (`CORE_DEV_AUTH=1` exposing `POST /dev/token`), the seam is
//!     REAL: request always "delivers", and any 6-digit code verifies by
//!     minting a dev bearer — the designed flow demos end-to-end locally;
//!   * everywhere else both calls report `unavailable` — the screens render
//!     an honest "email sign-in isn't configured" state instead of a fake
//!     success or a 404 mystery.

import { readAccessToken } from "./auth";
import { runtimeConfig } from "./runtime-config";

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

/** Ask for a sign-in code. Real transport does not exist yet — in dev this
 * is a no-op success (the code is whatever the tester types next); anywhere
 * else it reports the gap verbatim. */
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
  localStorage.setItem("ledgermind.access_token", token);
}

export { readAccessToken };
