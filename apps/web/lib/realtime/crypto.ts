/**
 * Direct_Message client-side encryption — the WebCrypto AES-256-GCM primitives
 * the `Realtime_Client` uses to encrypt a DM before it leaves the browser and
 * to decrypt a received DM (Requirements 13.1, 13.2, 13.4, 13.5).
 *
 * The load-bearing guarantees are:
 *
 * - **Only ciphertext crosses the wire.** `encryptDm` produces a single base64
 *   string; the caller places it in `payload.encrypted_payload` and transmits
 *   nothing else derived from the plaintext (Requirement 13.2).
 * - **Exact round-trip.** `decryptDm(key, encryptDm(key, m)) === m` for any
 *   UTF-8 plaintext `m`, because the 12-byte random IV is packed alongside the
 *   ciphertext and recovered on decrypt (Requirement 13.4).
 * - **Failure is explicit.** `decryptDm` throws on any malformed input,
 *   authentication-tag mismatch, or wrong key rather than returning partial or
 *   arbitrary plaintext, so the caller can surface an undecryptable-message
 *   indicator (Requirement 13.5).
 *
 * Key exchange/derivation is out of scope; the caller is assumed to already
 * hold the per-channel AES-256 `CryptoKey`. Encryption uses the browser-native
 * `crypto.subtle` (WebCrypto).
 */

/** AES-GCM initialization vector length, in bytes. GCM's standard IV is 96 bits. */
const IV_LENGTH = 12;

/** The WebCrypto algorithm name used for every DM operation. */
const ALGORITHM = "AES-GCM";

/**
 * Resolves the ambient WebCrypto implementation. In the browser and in modern
 * Node this is the global `crypto` (which exposes `getRandomValues` and
 * `subtle`). Isolating the lookup keeps the rest of the module free of
 * environment guards.
 */
function webcrypto(): Crypto {
  const c = globalThis.crypto;
  if (!c || !c.subtle) {
    throw new Error("WebCrypto (crypto.subtle) is not available in this environment");
  }
  return c;
}

/** Encodes bytes as a standard (non-URL) base64 string. */
function bytesToBase64(bytes: Uint8Array): string {
  let binary = "";
  for (const byte of bytes) {
    binary += String.fromCharCode(byte);
  }
  return btoa(binary);
}

/**
 * Decodes a standard base64 string back to bytes. Throws if `value` is not
 * valid base64 (so a corrupt `encrypted_payload` surfaces as a decrypt
 * failure).
 */
function base64ToBytes(value: string): Uint8Array {
  const binary = atob(value);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) {
    bytes[i] = binary.charCodeAt(i);
  }
  return bytes;
}

/**
 * Encrypts `plaintext` under the channel `key` with AES-256-GCM and returns a
 * single base64 string packing `iv || ciphertext` (the 12-byte random IV
 * followed by the GCM ciphertext-with-tag).
 *
 * A fresh random IV is generated per call, so encrypting the same plaintext
 * twice yields different outputs. The returned string is the only value the
 * caller transmits for the DM (Requirements 13.1, 13.2).
 */
export async function encryptDm(key: CryptoKey, plaintext: string): Promise<string> {
  const crypto = webcrypto();
  const iv = crypto.getRandomValues(new Uint8Array(IV_LENGTH));
  const encoded = new TextEncoder().encode(plaintext);

  const cipherBuffer = await crypto.subtle.encrypt({ name: ALGORITHM, iv }, key, encoded);
  const cipherBytes = new Uint8Array(cipherBuffer);

  const packed = new Uint8Array(iv.length + cipherBytes.length);
  packed.set(iv, 0);
  packed.set(cipherBytes, iv.length);

  return bytesToBase64(packed);
}

/**
 * Decrypts a base64 `ciphertext` produced by {@link encryptDm} under the same
 * channel `key`, returning the original UTF-8 plaintext.
 *
 * Throws on any failure — malformed base64, a payload shorter than the IV, a
 * wrong key, or an authentication-tag mismatch — and never returns partial or
 * arbitrary plaintext, so the caller can render an undecryptable-message
 * indicator (Requirement 13.5).
 */
export async function decryptDm(key: CryptoKey, ciphertext: string): Promise<string> {
  const crypto = webcrypto();

  const packed = base64ToBytes(ciphertext);
  if (packed.length <= IV_LENGTH) {
    throw new Error("Ciphertext is too short to contain an IV and payload");
  }

  const iv = packed.subarray(0, IV_LENGTH);
  const body = packed.subarray(IV_LENGTH);

  const plainBuffer = await crypto.subtle.decrypt({ name: ALGORITHM, iv }, key, body);
  return new TextDecoder().decode(plainBuffer);
}
