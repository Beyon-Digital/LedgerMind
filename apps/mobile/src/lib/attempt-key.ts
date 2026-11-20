//! A fresh idempotency key for each confirmed attempt of a command that is not
//! keyed by its content (undo, "Looks right", marking notifications seen, a
//! decision on a Needs-you row): a receipt is refused to anyone but the person
//! who made it, and a retry after a refusal is a new attempt, so a content key
//! would be shared where it must not be.

/** RFC4122 v4 uuid without `crypto.randomUUID` (not guaranteed on Hermes). */
export function uuid(): string {
  const bytes = new Uint8Array(16);
  for (let i = 0; i < 16; i++) bytes[i] = Math.floor(Math.random() * 256);
  bytes[6] = (bytes[6]! & 0x0f) | 0x40;
  bytes[8] = (bytes[8]! & 0x3f) | 0x80;
  const hex = Array.from(bytes, (b) => b.toString(16).padStart(2, "0"));
  return `${hex.slice(0, 4).join("")}-${hex.slice(4, 6).join("")}-${hex.slice(6, 8).join("")}-${hex.slice(8, 10).join("")}-${hex.slice(10, 16).join("")}`;
}

/** `prefix-<uuid>`: one per confirmed attempt. */
export function attemptKey(prefix: string): string {
  return `${prefix}-${uuid()}`;
}
