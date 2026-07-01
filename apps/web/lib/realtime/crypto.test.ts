import { describe, expect, it } from "vitest";

import { decryptDm, encryptDm } from "./crypto";

/**
 * Unit tests for the DM AES-256-GCM primitives (Requirements 13.1, 13.2, 13.4,
 * 13.5). These cover the exact round-trip, per-call IV randomness, the
 * ciphertext-only guarantee, and explicit failure on tampering/wrong key. The
 * exhaustive round-trip + no-plaintext property lives in task 14.4.
 *
 * A per-channel AES-256 key is generated here via `crypto.subtle.generateKey`;
 * real key exchange is out of scope for the Web_App.
 */

async function newChannelKey(): Promise<CryptoKey> {
  return crypto.subtle.generateKey({ name: "AES-GCM", length: 256 }, true, [
    "encrypt",
    "decrypt",
  ]);
}

describe("encryptDm / decryptDm", () => {
  it("round-trips UTF-8 plaintext exactly", async () => {
    const key = await newChannelKey();
    const message = "Balance check: ₹1,200.0000 — approve? 🧾";

    const ciphertext = await encryptDm(key, message);
    const recovered = await decryptDm(key, ciphertext);

    expect(recovered).toBe(message);
  });

  it("round-trips the empty string", async () => {
    const key = await newChannelKey();

    const ciphertext = await encryptDm(key, "");
    expect(await decryptDm(key, ciphertext)).toBe("");
  });

  it("produces a different ciphertext each call (random IV) but decrypts to the same plaintext", async () => {
    const key = await newChannelKey();
    const message = "same message";

    const a = await encryptDm(key, message);
    const b = await encryptDm(key, message);

    expect(a).not.toBe(b);
    expect(await decryptDm(key, a)).toBe(message);
    expect(await decryptDm(key, b)).toBe(message);
  });

  it("emits base64 that does not contain the plaintext", async () => {
    const key = await newChannelKey();
    const message = "top secret marker";

    const ciphertext = await encryptDm(key, message);

    expect(ciphertext).not.toContain(message);
  });

  it("throws when decrypting with the wrong key", async () => {
    const key = await newChannelKey();
    const otherKey = await newChannelKey();
    const ciphertext = await encryptDm(key, "hello");

    await expect(decryptDm(otherKey, ciphertext)).rejects.toThrow();
  });

  it("throws when the ciphertext has been tampered with", async () => {
    const key = await newChannelKey();
    const ciphertext = await encryptDm(key, "hello");

    // Flip the final base64 character to corrupt the authentication tag.
    const last = ciphertext.at(-1) === "A" ? "B" : "A";
    const tampered = ciphertext.slice(0, -1) + last;

    await expect(decryptDm(key, tampered)).rejects.toThrow();
  });

  it("throws when the payload is too short to contain an IV", async () => {
    const key = await newChannelKey();

    await expect(decryptDm(key, "AAAA")).rejects.toThrow();
  });
});
