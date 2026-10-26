import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { validateOAuthCallback } from "./oauth-token-contract";

const now = 1_800_000_000_000;
const subject = "11111111-1111-4111-8111-111111111111";
const otherSubject = "22222222-2222-4222-8222-222222222222";
const binding = {
  issuer: "https://identity.example",
  client: "ledger-web",
  resource: "ledger-api",
};
const access = {
  iss: binding.issuer,
  aud: binding.resource,
  type: "access",
  sub: subject,
  exp: now / 1000 + 600,
};
const identity = { ...access, aud: binding.client, type: "id" };
const error =
  "The sign-in service returned a session that does not match this workspace. Sign in again.";

function encode(value: unknown): string {
  const bytes = new TextEncoder().encode(JSON.stringify(value));
  return btoa(String.fromCharCode(...bytes))
    .replaceAll("+", "-")
    .replaceAll("/", "_")
    .replace(/=+$/, "");
}

function jwt(
  payload: unknown,
  header: unknown = { alg: "RS256", typ: "JWT", kid: "synthetic" },
): string {
  // Shape/claim fixture only; real core tests cover cryptographic verification.
  return `${encode(header)}.${encode(payload)}.${encode("synthetic-signature")}`;
}

beforeEach(() => {
  vi.spyOn(Date, "now").mockReturnValue(now);
});
afterEach(() => {
  vi.restoreAllMocks();
});

describe("callback JWT claim consistency", () => {
  it("accepts a matching access token with an optional matching ID token", () => {
    expect(() => validateOAuthCallback({ access_token: jwt(access) }, binding)).not.toThrow();
    expect(() =>
      validateOAuthCallback({ access_token: jwt(access), id_token: jwt(identity) }, binding),
    ).not.toThrow();
  });

  it("accepts audience arrays and normalizes only the configured issuer's trailing slash", () => {
    expect(() =>
      validateOAuthCallback(
        {
          access_token: jwt({ ...access, aud: ["another-resource", binding.resource] }),
          id_token: jwt({ ...identity, aud: [binding.client, "another-client"] }),
        },
        { ...binding, issuer: binding.issuer + "/" },
      ),
    ).not.toThrow();
  });

  it("uses the access token's raw public subject rather than its legacy identity aliases", () => {
    expect(() =>
      validateOAuthCallback(
        {
          access_token: jwt({
            ...access,
            central_user_id: otherSubject,
            auth_user_id: otherSubject,
          }),
          id_token: jwt(identity),
        },
        binding,
      ),
    ).not.toThrow();
  });

  it.each([
    ["wrong issuer", { iss: "https://another-issuer.example" }],
    ["missing issuer", { iss: undefined }],
    ["non-exact issuer", { iss: binding.issuer + "/" }],
    ["wrong audience", { aud: "another-resource" }],
    ["missing audience", { aud: undefined }],
    ["malformed audience array", { aud: [binding.resource, 7] }],
    ["identity purpose", { type: "id" }],
    ["refresh purpose", { type: "refresh" }],
    ["missing purpose", { type: undefined }],
    ["non-UUID subject", { sub: "not-a-uuid" }],
    ["missing subject", { sub: undefined }],
    ["expired token", { exp: now / 1000 - 1 }],
    ["expiry boundary", { exp: now / 1000 }],
    ["missing expiry", { exp: undefined }],
    ["non-numeric expiry", { exp: "1800000600" }],
    ["non-finite expiry", { exp: Infinity }],
  ])("rejects an access token with %s", (_name, invalid) => {
    expect(() =>
      validateOAuthCallback({ access_token: jwt({ ...access, ...(invalid as object) }) }, binding),
    ).toThrow(error);
  });

  it.each([
    ["issuer mismatch", { iss: "https://another-issuer.example" }],
    ["resource audience instead of client", { aud: binding.resource }],
    ["access purpose", { type: "access" }],
    ["different public subject", { sub: otherSubject }],
    ["expired ID token", { exp: now / 1000 - 1 }],
    ["malformed ID subject", { sub: 12 }],
  ])("rejects an ID token with %s", (_name, invalid) => {
    expect(() =>
      validateOAuthCallback(
        { access_token: jwt(access), id_token: jwt({ ...identity, ...(invalid as object) }) },
        binding,
      ),
    ).toThrow(error);
  });

  it.each(["HS256", "none", undefined])("rejects a non-RS256 access token (%s)", (alg) => {
    expect(() => validateOAuthCallback({ access_token: jwt(access, { alg }) }, binding)).toThrow(
      error,
    );
  });

  it("also rejects a non-RS256 ID token", () => {
    expect(() =>
      validateOAuthCallback(
        { access_token: jwt(access), id_token: jwt(identity, { alg: "HS256" }) },
        binding,
      ),
    ).toThrow(error);
  });

  it.each([
    "opaque-token",
    "header.payload.signature.extra",
    ".payload.signature",
    "header..signature",
    `${encode({ alg: "RS256" })}.${encode(access)}.`,
    `invalid!.${encode(access)}.signature`,
    `${encode({ alg: "RS256" })}.invalid!.signature`,
    jwt(null),
    jwt([access]),
    jwt("payload"),
    jwt(access, null),
    jwt(access, []),
  ])("rejects malformed JWT shape without returning credential contents (%#)", (token) => {
    let cause: unknown;
    try {
      validateOAuthCallback({ access_token: token }, binding);
    } catch (failure) {
      cause = failure;
    }
    expect(cause).toBeInstanceOf(Error);
    expect((cause as Error).message).toBe(error);
    expect((cause as Error).message).not.toContain(token);
  });

  it.each([null, undefined, [], {}, { access_token: 12 }])(
    "rejects a malformed token response (%#)",
    (tokens) => {
      expect(() => validateOAuthCallback(tokens, binding)).toThrow(error);
    },
  );

  it("rejects a present but unusable ID token instead of treating it as omitted", () => {
    expect(() =>
      validateOAuthCallback({ access_token: jwt(access), id_token: null }, binding),
    ).toThrow(error);
  });
});
