//! Content-derived idempotency keys for v2 commands.
//!
//! The key for a logical operation is `sha256` of its canonical payload —
//! the same payload always derives the same key, so retries (manual,
//! TanStack, or `commandWithRecovery` same-key replays) all carry ONE key
//! without any storage plumbing, and changed content derives a fresh key.
//! This also gives crash persistence for free: the key is recomputed, not
//! remembered.
//!
//! Pure-TS SHA-256 — no `crypto.subtle` dependency (Hermes/Expo runtimes
//! don't guarantee it) and no async boundary in callers.

// ---------------------------------------------------------------------------
// Canonical JSON — stable object-key ordering so the digest is payload-
// semantic, not field-order-sensitive. Mirrors `JSON.stringify` semantics for
// undefined object fields (dropped) and array holes (null).
// ---------------------------------------------------------------------------

function canonicalize(value: unknown): string {
  if (value === null || typeof value === "number" || typeof value === "boolean") {
    return JSON.stringify(value);
  }
  if (typeof value === "string") return JSON.stringify(value);
  if (Array.isArray(value)) {
    return `[${value.map((item) => (item === undefined ? "null" : canonicalize(item))).join(",")}]`;
  }
  if (typeof value === "object") {
    const record = value as Record<string, unknown>;
    const keys = Object.keys(record)
      .filter((k) => record[k] !== undefined && typeof record[k] !== "function")
      .sort();
    return `{${keys.map((k) => `${JSON.stringify(k)}:${canonicalize(record[k])}`).join(",")}}`;
  }
  // undefined / functions / symbols at top level serialize as null.
  return "null";
}

// ---------------------------------------------------------------------------
// UTF-8 encoder (manual — TextEncoder is not guaranteed on Hermes/Expo).
// ---------------------------------------------------------------------------

function utf8Encode(message: string): Uint8Array {
  const out: number[] = [];
  for (let i = 0; i < message.length; i++) {
    let code = message.charCodeAt(i);
    if (code >= 0xd800 && code <= 0xdbff && i + 1 < message.length) {
      const low = message.charCodeAt(i + 1);
      if (low >= 0xdc00 && low <= 0xdfff) {
        code = 0x10000 + ((code - 0xd800) << 10) + (low - 0xdc00);
        i += 1;
      }
    }
    if (code < 0x80) {
      out.push(code);
    } else if (code < 0x800) {
      out.push(0xc0 | (code >> 6), 0x80 | (code & 0x3f));
    } else if (code < 0x10000) {
      out.push(0xe0 | (code >> 12), 0x80 | ((code >> 6) & 0x3f), 0x80 | (code & 0x3f));
    } else {
      out.push(
        0xf0 | (code >> 18),
        0x80 | ((code >> 12) & 0x3f),
        0x80 | ((code >> 6) & 0x3f),
        0x80 | (code & 0x3f),
      );
    }
  }
  return new Uint8Array(out);
}

// ---------------------------------------------------------------------------
// SHA-256 (FIPS 180-4).
// ---------------------------------------------------------------------------

const K = new Uint32Array([
  0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
  0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
  0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
  0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
  0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
  0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
  0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
  0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
]);

const INITIAL = new Uint32Array([
  0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
]);

/** SHA-256 hex digest of `message` (UTF-8). */
export function sha256Hex(message: string): string {
  const bytes = utf8Encode(message);
  const bitLength = bytes.length * 8;
  const paddedLength = (((bytes.length + 8 + 64) >> 6) << 6) - 8;
  const buffer = new ArrayBuffer(paddedLength + 8);
  const padded = new Uint8Array(buffer);
  padded.set(bytes);
  padded[bytes.length] = 0x80;
  const view = new DataView(buffer);
  // Message length as a 64-bit big-endian count of bits (JS-safe < 2^53).
  view.setUint32(paddedLength, Math.floor(bitLength / 0x100000000));
  view.setUint32(paddedLength + 4, bitLength >>> 0);

  const h = new Uint32Array(INITIAL);
  const w = new Uint32Array(64);

  for (let offset = 0; offset < padded.length; offset += 64) {
    for (let t = 0; t < 16; t++) {
      w[t] = view.getUint32(offset + t * 4);
    }
    for (let t = 16; t < 64; t++) {
      const w15 = w[t - 15]!;
      const w2 = w[t - 2]!;
      const s0 =
        ((w15 >>> 7) | (w15 << 25)) ^ ((w15 >>> 18) | (w15 << 14)) ^ (w15 >>> 3);
      const s1 =
        ((w2 >>> 17) | (w2 << 15)) ^ ((w2 >>> 19) | (w2 << 13)) ^ (w2 >>> 10);
      w[t] = (w[t - 16]! + s0 + w[t - 7]! + s1) >>> 0;
    }

    let a = h[0]!,
      b = h[1]!,
      c = h[2]!,
      d = h[3]!,
      e = h[4]!,
      f = h[5]!,
      g = h[6]!,
      hh = h[7]!;

    for (let t = 0; t < 64; t++) {
      const s1 = ((e >>> 6) | (e << 26)) ^ ((e >>> 11) | (e << 21)) ^ ((e >>> 25) | (e << 7));
      const ch = (e & f) ^ (~e & g);
      const t1 = (hh + s1 + ch + K[t]! + w[t]!) >>> 0;
      const s0 = ((a >>> 2) | (a << 30)) ^ ((a >>> 13) | (a << 19)) ^ ((a >>> 22) | (a << 10));
      const maj = (a & b) ^ (a & c) ^ (b & c);
      const t2 = (s0 + maj) >>> 0;
      hh = g;
      g = f;
      f = e;
      e = (d + t1) >>> 0;
      d = c;
      c = b;
      b = a;
      a = (t1 + t2) >>> 0;
    }

    h[0] = (h[0]! + a) >>> 0;
    h[1] = (h[1]! + b) >>> 0;
    h[2] = (h[2]! + c) >>> 0;
    h[3] = (h[3]! + d) >>> 0;
    h[4] = (h[4]! + e) >>> 0;
    h[5] = (h[5]! + f) >>> 0;
    h[6] = (h[6]! + g) >>> 0;
    h[7] = (h[7]! + hh) >>> 0;
  }

  let hex = "";
  for (let i = 0; i < 8; i++) {
    hex += h[i]!.toString(16).padStart(8, "0");
  }
  return hex;
}

/** Persistent idempotency key for one logical command: derived from the
 * canonical payload, so every retry of the same operation reuses the key and
 * any content change mints a new one. `scope` namespaces the digest
 * (e.g. `journal.post:<tenant>`). */
export function commandIdempotencyKey(scope: string, payload: unknown): string {
  return `${scope}-${sha256Hex(canonicalize(payload))}`;
}

/** A key made from what the command says and nothing else, for the few
 * commands where saying the same thing twice must do it once.
 *
 * The server answers a repeated key with the first receipt, so for anything a
 * person may do twice on purpose (the same contact, the same amount again)
 * this key records nothing the second time while reporting success. Those take
 * the caller's own key. Use this one only when `payload` names the single thing
 * being acted on, or the version it is acted on at, and say in `why` what makes
 * a second identical command the same command. */
export function keyedByContent(scope: string, payload: unknown, why: string): string {
  if (!why.trim()) throw new Error("Say why this command is keyed by its content.");
  return commandIdempotencyKey(scope, payload);
}
