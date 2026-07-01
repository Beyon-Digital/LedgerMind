import fc from "fast-check";

import { describe, expect, it } from "vitest";

import { buildBridgeEnvelope, buildDmEnvelope, type BridgeBody } from "./envelope";

/**
 * Property test for the `ChatEnvelope` builders (Requirements 12.2, 12.5, 13.1,
 * 13.3). Exhaustively exercises scope/routing correctness, the DM
 * ciphertext-only payload, and the absence of any client-supplied sender
 * identity across arbitrary tokens, tenant ids, recipient ids, bodies, and
 * ciphertexts.
 */

// Identity-bearing keys a client must never inject into the envelope. The
// server derives the sender from `authentication_token`, so none of these may
// appear anywhere in the serialized wire message.
const IDENTITY_KEYS = [
  "sender",
  "sender_id",
  "senderId",
  "user_id",
  "userId",
  "from",
  "from_user",
  "from_user_id",
  "author",
  "author_id",
];

// Arbitrary UTF-8 text; `fc.fullUnicodeString` was removed in fast-check 4.x,
// so grapheme-unit strings stand in for arbitrary human-typed content.
const textArb = fc.string({ unit: "grapheme" });

const bridgeBodyArb: fc.Arbitrary<BridgeBody> = fc.record(
  {
    message_body: textArb,
    associated_entity_type: textArb,
    associated_entity_id: textArb,
  },
  { requiredKeys: ["message_body"] },
);

// Collect every object key present anywhere in the envelope. We check keys
// (not serialized substrings) so an arbitrary string *value* that happens to
// equal an identity word — e.g. `message_body: "sender"` — never triggers a
// false failure; only a structural identity *field* would.
function collectKeys(value: unknown, keys: Set<string> = new Set()): Set<string> {
  if (Array.isArray(value)) {
    for (const item of value) collectKeys(item, keys);
  } else if (value !== null && typeof value === "object") {
    for (const [k, v] of Object.entries(value as Record<string, unknown>)) {
      keys.add(k);
      collectKeys(v, keys);
    }
  }
  return keys;
}

function assertNoSenderIdentity(envelope: unknown): void {
  const keys = collectKeys(envelope);
  for (const key of IDENTITY_KEYS) {
    expect(keys.has(key)).toBe(false);
  }
}

describe("# Feature: web-application, Property 15: Realtime envelopes carry correct scope/routing and no client sender identity", () => {
  it("builds bridge/DM envelopes with correct scope/routing, DM ciphertext-only payload, and no client sender identity", () => {
    fc.assert(
      fc.property(
        textArb, // token
        textArb, // tenantId
        textArb, // recipientUserId
        bridgeBodyArb,
        textArb, // ciphertext
        (token, tenantId, recipientUserId, body, ciphertext) => {
          // --- Bridge send (Requirements 12.2, 12.5) ---
          const bridge = buildBridgeEnvelope(token, tenantId, body);

          expect(bridge.scope).toBe("bridge");
          expect(bridge.authentication_token).toBe(token);
          // Routing carries the active tenant and no DM recipient.
          expect(bridge.routing.tenant_id).toBe(tenantId);
          expect(bridge.routing.recipient_user_id).toBeUndefined();
          // The body rides the payload verbatim.
          expect(bridge.payload.message_body).toBe(body.message_body);
          if (body.associated_entity_type !== undefined) {
            expect(bridge.payload.associated_entity_type).toBe(
              body.associated_entity_type,
            );
          }
          if (body.associated_entity_id !== undefined) {
            expect(bridge.payload.associated_entity_id).toBe(
              body.associated_entity_id,
            );
          }
          assertNoSenderIdentity(bridge);

          // --- DM send (Requirements 13.1, 13.3) ---
          const dm = buildDmEnvelope(token, recipientUserId, ciphertext);

          expect(dm.scope).toBe("dm");
          expect(dm.authentication_token).toBe(token);
          // Routing carries the recipient and no bridge tenant.
          expect(dm.routing.recipient_user_id).toBe(recipientUserId);
          expect(dm.routing.tenant_id).toBeUndefined();
          // Payload contains only the ciphertext — nothing else.
          expect(dm.payload).toEqual({ encrypted_payload: ciphertext });
          expect(Object.keys(dm.payload)).toEqual(["encrypted_payload"]);
          assertNoSenderIdentity(dm);
        },
      ),
      { numRuns: 200 },
    );
  });
});
