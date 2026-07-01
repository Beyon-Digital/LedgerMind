import fc from "fast-check";

import { describe, expect, it } from "vitest";

import { decryptDm, encryptDm } from "./crypto";
import { buildDmEnvelope } from "./envelope";

/**
 * # Feature: web-application, Property 14: Direct messages transmit only
 * ciphertext and round-trip; failures are flagged
 *
 * *For any* plaintext encrypted with a channel AES-256 key, the serialized DM
 * envelope contains no occurrence of the plaintext (only ciphertext),
 * `decryptDm(key, encryptDm(key, m)) = m`, and a ciphertext that fails to
 * decrypt yields an undecryptable indicator (a rejection) with no partial or
 * arbitrary plaintext returned.
 *
 * Validates: Requirements 13.1, 13.2, 13.4, 13.5
 *
 * A per-channel AES-256 key is generated via `crypto.subtle.generateKey`; real
 * key exchange/derivation is out of scope for the Web_App. Keys are generated
 * once and reused across iterations — `encryptDm` draws a fresh random IV per
 * call, so this does not weaken the round-trip or ciphertext-only guarantees.
 */

// Fixed, purely-ASCII routing constants for the DM envelope. Keeping these free
// of non-ASCII characters means the literal-leak check below can never trip on
// the token or recipient id — only on the ciphertext payload.
const TOKEN = "eyJhbGciOiJIUzI1NiJ9.header.signature";
const RECIPIENT = "recipient-user-01";

// Arbitrary UTF-8 message text. `fc.fullUnicodeString` was removed in
// fast-check 4.x, so grapheme-unit strings stand in for human-typed content and
// include the empty string, pure ASCII, punctuation, and emoji.
const textArb = fc.string({ unit: "grapheme" });

// Distinctive message text for the literal-leak assertion: at least one
// non-ASCII code point. AES-GCM ciphertext is indistinguishable from random, so
// a plaintext made only of base64/JSON characters could, by pure coincidence,
// appear as a substring of the base64 ciphertext without being a real leak. A
// non-ASCII character cannot appear in the ASCII base64 payload, the JSON
// framing, or the alphanumeric routing constants, so its presence makes
// "the envelope does not contain the plaintext" a meaningful, non-flaky check.
const distinctiveTextArb = textArb.filter((s) =>
  Array.from(s).some((ch) => (ch.codePointAt(0) ?? 0) > 0x7f),
);

async function newChannelKey(): Promise<CryptoKey> {
  return crypto.subtle.generateKey({ name: "AES-GCM", length: 256 }, true, [
    "encrypt",
    "decrypt",
  ]);
}

describe("# Feature: web-application, Property 14: Direct messages transmit only ciphertext and round-trip; failures are flagged", () => {
  it("round-trips any plaintext exactly and rejects undecryptable ciphertext without yielding partial plaintext", async () => {
    const key = await newChannelKey();
    const wrongKey = await newChannelKey();

    await fc.assert(
      fc.asyncProperty(textArb, async (message) => {
        // --- Exact round-trip (Requirement 13.4) ---
        const ciphertext = await encryptDm(key, message);
        expect(await decryptDm(key, ciphertext)).toBe(message);

        // --- Wrong key: undecryptable, no plaintext produced (Requirement 13.5) ---
        let wrongKeyResult: string | undefined;
        let wrongKeyThrew = false;
        try {
          wrongKeyResult = await decryptDm(wrongKey, ciphertext);
        } catch {
          wrongKeyThrew = true;
        }
        expect(wrongKeyThrew).toBe(true);
        expect(wrongKeyResult).toBeUndefined();

        // --- Tampered ciphertext: undecryptable, no plaintext produced (Requirement 13.5) ---
        // Flip the first base64 character (an IV byte) so the payload stays
        // valid base64 but the GCM authentication tag no longer verifies.
        const flipped = ciphertext[0] === "A" ? "B" : "A";
        const tampered = flipped + ciphertext.slice(1);

        let tamperedResult: string | undefined;
        let tamperedThrew = false;
        try {
          tamperedResult = await decryptDm(key, tampered);
        } catch {
          tamperedThrew = true;
        }
        expect(tamperedThrew).toBe(true);
        expect(tamperedResult).toBeUndefined();
      }),
      { numRuns: 100 },
    );
  });

  it("transmits only ciphertext: the serialized DM envelope never contains the plaintext", async () => {
    const key = await newChannelKey();

    await fc.assert(
      fc.asyncProperty(distinctiveTextArb, async (message) => {
        const ciphertext = await encryptDm(key, message);
        const envelope = buildDmEnvelope(TOKEN, RECIPIENT, ciphertext);

        // The payload carries only the ciphertext — nothing plaintext-derived
        // beyond it (Requirements 13.1, 13.2).
        expect(envelope.payload).toEqual({ encrypted_payload: ciphertext });

        // No occurrence of the plaintext anywhere in the serialized wire
        // message (Requirement 13.2).
        const serialized = JSON.stringify(envelope);
        expect(serialized.includes(message)).toBe(false);

        // And the transmitted ciphertext still decrypts back to the plaintext,
        // so "only ciphertext" does not cost correctness (Requirement 13.4).
        expect(await decryptDm(key, ciphertext)).toBe(message);
      }),
      { numRuns: 100 },
    );
  });
});
