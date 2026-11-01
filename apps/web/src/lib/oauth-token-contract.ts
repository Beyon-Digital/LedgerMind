export interface OAuthCallbackBinding {
  issuer: string;
  client: string;
  resource: string;
}

const invalidSession =
  "The sign-in service returned a session that does not match this workspace. Sign in again.";
const uuid = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

function reject(): never {
  throw new Error(invalidSession);
}

function object(value: unknown): Record<string, unknown> {
  if (!value || typeof value !== "object" || Array.isArray(value)) reject();
  return value as Record<string, unknown>;
}

function decode(segment: string): Record<string, unknown> {
  try {
    const bytes = Uint8Array.from(atob(segment.replaceAll("-", "+").replaceAll("_", "/")), (c) =>
      c.charCodeAt(0),
    );
    return object(JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(bytes)));
  } catch {
    return reject();
  }
}

function claims(token: unknown): Record<string, unknown> {
  if (typeof token !== "string") reject();
  const parts = token.split(".");
  if (parts.length !== 3 || parts.some((part) => !/^[A-Za-z0-9_-]+$/.test(part))) reject();
  const [header, payload] = parts;
  if (!header || !payload || decode(header).alg !== "RS256") reject();
  return decode(payload);
}

function audience(value: unknown, expected: string): boolean {
  return (
    value === expected ||
    (Array.isArray(value) &&
      value.every((item) => typeof item === "string") &&
      value.includes(expected))
  );
}

function check(
  value: Record<string, unknown>,
  issuer: string,
  expectedAudience: string,
  purpose: "access" | "id",
  now: number,
): void {
  if (
    value.iss !== issuer ||
    !audience(value.aud, expectedAudience) ||
    value.type !== purpose ||
    typeof value.sub !== "string" ||
    !uuid.test(value.sub) ||
    typeof value.exp !== "number" ||
    !Number.isFinite(value.exp) ||
    value.exp <= now
  )
    reject();
}

/** Check consistency of the JWTs received directly from the configured
 * token endpoint before publishing a browser session. This does not verify
 * signatures: the core remains the authoritative JWT/JWKS verifier and
 * enforces all API authorization. ID subjects use the public access-token
 * `sub`, which can differ from its legacy canonical-identity aliases. */
export function validateOAuthCallback(tokens: unknown, binding: OAuthCallbackBinding): void {
  const value = object(tokens);
  const issuer = binding.issuer.replace(/\/+$/, "");
  if (!issuer || !binding.client || !binding.resource) reject();
  const now = Date.now() / 1000;
  const access = claims(value.access_token);
  check(access, issuer, binding.resource, "access", now);
  if (value.id_token !== undefined) {
    const id = claims(value.id_token);
    check(id, issuer, binding.client, "id", now);
    if (id.sub !== access.sub) reject();
  }
}
