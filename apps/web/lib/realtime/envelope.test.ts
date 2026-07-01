import { describe, expect, it } from "vitest";

import { buildBridgeEnvelope, buildDmEnvelope, type BridgeBody } from "./envelope";

/**
 * Unit tests for the `ChatEnvelope` builders (Requirements 12.2, 12.5, 13.1,
 * 13.3). These cover scope/routing correctness, the token riding
 * `authentication_token`, the DM ciphertext-only payload, and the absence of
 * any client-supplied sender identity. The exhaustive property lives in task
 * 14.5.
 */

const TOKEN = "eyJhbGciOiJIUzI1NiJ9.header.signature";

// Identity-bearing keys a client must never inject into the envelope.
const IDENTITY_KEYS = ["sender", "sender_id", "user_id", "from", "userId", "senderId"];

describe("buildBridgeEnvelope", () => {
  it("sets scope=bridge, routing.tenant_id, and carries the token in authentication_token", () => {
    const env = buildBridgeEnvelope(TOKEN, "tenant-42", { message_body: "hi" });

    expect(env.scope).toBe("bridge");
    expect(env.routing.tenant_id).toBe("tenant-42");
    expect(env.routing.recipient_user_id).toBeUndefined();
    expect(env.authentication_token).toBe(TOKEN);
    expect(env.action).toBeTypeOf("string");
  });

  it("copies the message body and optional associations into the payload", () => {
    const body: BridgeBody = {
      message_body: "see txn",
      associated_entity_type: "transaction",
      associated_entity_id: "txn-7",
    };

    const env = buildBridgeEnvelope(TOKEN, "tenant-1", body);

    expect(env.payload).toEqual({
      message_body: "see txn",
      associated_entity_type: "transaction",
      associated_entity_id: "txn-7",
    });
  });

  it("omits optional association keys when not provided", () => {
    const env = buildBridgeEnvelope(TOKEN, "tenant-1", { message_body: "plain" });

    expect(env.payload).toEqual({ message_body: "plain" });
    expect(env.payload).not.toHaveProperty("associated_entity_type");
    expect(env.payload).not.toHaveProperty("associated_entity_id");
  });

  it("includes no client-supplied sender identity anywhere in the envelope", () => {
    const env = buildBridgeEnvelope(TOKEN, "tenant-1", { message_body: "hi" });
    const serialized = JSON.stringify(env);

    for (const key of IDENTITY_KEYS) {
      expect(serialized).not.toContain(`"${key}"`);
    }
  });
});

describe("buildDmEnvelope", () => {
  it("sets scope=dm, routing.recipient_user_id, and carries the token", () => {
    const env = buildDmEnvelope(TOKEN, "user-99", "BASE64CIPHERTEXT==");

    expect(env.scope).toBe("dm");
    expect(env.routing.recipient_user_id).toBe("user-99");
    expect(env.routing.tenant_id).toBeUndefined();
    expect(env.authentication_token).toBe(TOKEN);
  });

  it("places only the ciphertext in payload.encrypted_payload", () => {
    const env = buildDmEnvelope(TOKEN, "user-99", "CIPHER==");

    expect(env.payload).toEqual({ encrypted_payload: "CIPHER==" });
    expect(Object.keys(env.payload)).toEqual(["encrypted_payload"]);
  });

  it("includes no client-supplied sender identity anywhere in the envelope", () => {
    const env = buildDmEnvelope(TOKEN, "user-99", "CIPHER==");
    const serialized = JSON.stringify(env);

    for (const key of IDENTITY_KEYS) {
      expect(serialized).not.toContain(`"${key}"`);
    }
  });
});
