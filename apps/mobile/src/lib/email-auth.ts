/** Development-only sign-in seam. No verification email is sent: preview
 * clients explicitly accept any six digits through the opt-in `/dev/token`
 * issuer. Release builds use configured OIDC PKCE and never probe this seam. */

import { fetch as expoFetch } from "expo/fetch";

import { runtimeConfig } from "./config";

export interface EmailCodeResult {
  delivered: boolean;
  reason?: string;
}

export interface EmailVerifyResult {
  token: string;
}

export class EmailAuthUnavailable extends Error {
  constructor(readonly reason: string) {
    super(reason);
    this.name = "EmailAuthUnavailable";
  }
}

const CODE_PATTERN = /^\d{6}$/;

let devProbe: { endpoint: string; result: Promise<boolean> } | null = null;

export function devAuthAvailable(): Promise<boolean> {
  if (!__DEV__) return Promise.resolve(false);
  const endpoint = runtimeConfig().apiBaseUrl;
  if (devProbe?.endpoint === endpoint) return devProbe.result;
  const result = (async () => {
    try {
      const response = await expoFetch(`${endpoint}/dev/token`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: "{}",
      });
      return response.ok;
    } catch {
      return false;
    }
  })();
  devProbe = { endpoint, result };
  return result;
}

export async function requestEmailCode(
  email: string,
): Promise<EmailCodeResult> {
  void email; // the seam has no transport yet — a real endpoint will need it
  if (await devAuthAvailable()) return { delivered: true };
  return {
    delivered: false,
    reason:
      "Email sign-in is not configured on this LedgerMind server. Continue with single sign-on instead.",
  };
}

export async function verifyEmailCode(
  email: string,
  code: string,
): Promise<EmailVerifyResult> {
  void email;
  if (!CODE_PATTERN.test(code)) {
    throw new Error("Enter the 6-digit code.");
  }
  if (!(await devAuthAvailable())) {
    throw new EmailAuthUnavailable(
      "Email sign-in is not configured on this LedgerMind server. Continue with single sign-on instead.",
    );
  }
  const response = await expoFetch(`${runtimeConfig().apiBaseUrl}/dev/token`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: "{}",
  });
  if (!response.ok) {
    throw new Error(`Sign-in failed (${response.status})`);
  }
  const body = (await response.json()) as {
    token?: string;
    access_token?: string;
  };
  const token = body.token ?? body.access_token;
  if (!token) throw new Error("The dev issuer returned no token");
  return { token };
}
