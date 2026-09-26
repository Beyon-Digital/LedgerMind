"use client";

/**
 * Minimal browser-side OIDC PKCE client used by LedgerMind.
 *
 * This deliberately lives in the application so the web workspace and its
 * Docker build do not depend on a sibling repository for generated SDK files.
 */

export interface TokenResponse {
  access_token: string;
  token_type?: string;
  expires_in?: number;
  refresh_token?: string;
  id_token?: string;
  scope?: string;
}

function normalizeIssuer(value: string): string {
  return value.replace(/\/$/, "");
}

function base64UrlEncode(bytes: Uint8Array): string {
  let binary = "";
  for (const byte of bytes) binary += String.fromCharCode(byte);
  return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/g, "");
}

export function browserGenerateCodeVerifier(): string {
  const bytes = new Uint8Array(32);
  crypto.getRandomValues(bytes);
  return base64UrlEncode(bytes);
}

export async function browserGenerateCodeChallengeAsync(verifier: string): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(verifier));
  return base64UrlEncode(new Uint8Array(digest));
}

export function parseCallbackParams(callbackUrl: string): {
  code: string;
  state?: string;
  iss?: string;
} {
  const url = new URL(callbackUrl);
  const code = url.searchParams.get("code");
  if (code === null || code.length === 0) {
    throw new Error("Missing code in callback URL");
  }
  return {
    code,
    state: url.searchParams.get("state") ?? undefined,
    iss: url.searchParams.get("iss") ?? undefined,
  };
}

async function requireSuccess(response: Response): Promise<void> {
  if (response.ok) return;
  let detail = `request failed (${response.status})`;
  try {
    const body: unknown = await response.json();
    if (typeof body === "object" && body !== null && "error_description" in body) {
      const description = (body as { error_description?: unknown }).error_description;
      if (typeof description === "string" && description.length > 0) detail = description;
    }
  } catch {
    // Keep the status-based error when the issuer did not return JSON.
  }
  throw new Error(detail);
}

export class BrowserAuthClient {
  private readonly issuerUrl: string;
  private readonly clientId: string;
  private readonly redirectUri: string;
  private readonly scopes: string;

  public constructor(config: {
    issuerUrl: string;
    clientId: string;
    redirectUri: string;
    scopes?: string[];
  }) {
    if (config.issuerUrl.trim() === "") throw new Error("issuerUrl is required");
    if (config.clientId.trim() === "") throw new Error("clientId is required");
    if (config.redirectUri.trim() === "") throw new Error("redirectUri is required");
    this.issuerUrl = normalizeIssuer(config.issuerUrl);
    this.clientId = config.clientId;
    this.redirectUri = config.redirectUri;
    this.scopes = config.scopes?.join(" ") ?? "";
  }

  public createAuthorizationUrl(options: {
    codeChallenge: string;
    state?: string;
    resource?: string | string[];
  }): string {
    const url = new URL(`${this.issuerUrl}/oauth/authorize`);
    url.searchParams.set("response_type", "code");
    url.searchParams.set("client_id", this.clientId);
    url.searchParams.set("redirect_uri", this.redirectUri);
    if (this.scopes !== "") url.searchParams.set("scope", this.scopes);
    if (options.state !== undefined) url.searchParams.set("state", options.state);
    url.searchParams.set("code_challenge", options.codeChallenge);
    url.searchParams.set("code_challenge_method", "S256");
    for (const resource of options.resource === undefined
      ? []
      : Array.isArray(options.resource)
        ? options.resource
        : [options.resource]) {
      url.searchParams.append("resource", resource);
    }
    return url.toString();
  }

  public async exchangeCode(options: {
    code: string;
    codeVerifier: string;
    resource?: string | string[];
  }): Promise<TokenResponse> {
    const body = new URLSearchParams({
      grant_type: "authorization_code",
      client_id: this.clientId,
      code: options.code,
      code_verifier: options.codeVerifier,
      redirect_uri: this.redirectUri,
    });
    for (const resource of options.resource === undefined
      ? []
      : Array.isArray(options.resource)
        ? options.resource
        : [options.resource]) {
      body.append("resource", resource);
    }
    const response = await fetch(`${this.issuerUrl}/oauth/token`, {
      method: "POST",
      headers: { "Content-Type": "application/x-www-form-urlencoded" },
      body: body.toString(),
    });
    await requireSuccess(response);
    return (await response.json()) as TokenResponse;
  }

  public async refresh(options: {
    refreshToken: string;
    resource?: string | string[];
  }): Promise<TokenResponse> {
    const body = new URLSearchParams({
      grant_type: "refresh_token",
      client_id: this.clientId,
      refresh_token: options.refreshToken,
    });
    for (const resource of options.resource === undefined
      ? []
      : Array.isArray(options.resource)
        ? options.resource
        : [options.resource]) {
      body.append("resource", resource);
    }
    const response = await fetch(`${this.issuerUrl}/oauth/token`, {
      method: "POST",
      headers: { "Content-Type": "application/x-www-form-urlencoded" },
      body: body.toString(),
    });
    await requireSuccess(response);
    return (await response.json()) as TokenResponse;
  }
}
