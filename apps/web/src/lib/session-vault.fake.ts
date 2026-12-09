/** A stand-in for session-vault in tests that care about the order of storage
 * writes and lock admission, not about encryption: it resolves in a fixed
 * number of microtasks, so tests that count them stay exact. What it returns
 * is an opaque handle, like ciphertext, never the text itself.
 *
 * The real vault has its own tests (session-vault.test.ts) and is also used by
 * auth-session.vault.test.ts, which signs in end to end. Use it with:
 *   vi.mock("./session-vault", () => import("./session-vault.fake")); */

const PREFIX = "lm1.";
// Shared across module resets, so a "reloaded page" can still open what the
// page before it sealed.
const held = ((
  globalThis as { __lmFakeVault?: Map<string, { plain: string; context: string }> }
).__lmFakeVault ??= new Map());

export class VaultError extends Error {
  readonly reason: "key" | "data";
  constructor(message: string, reason: "key" | "data" = "data") {
    super(message);
    this.name = "VaultError";
    this.reason = reason;
  }
}

export function isSealed(value: string): boolean {
  return value.startsWith(PREFIX);
}

export function protect(plain: string, context: string): Promise<string> {
  return Promise.resolve(protectedForTest(plain, context));
}

export function unprotect(sealed: string, context: string): Promise<string> {
  try {
    return Promise.resolve(unprotectedForTest(sealed, context));
  } catch (error) {
    return Promise.reject(error);
  }
}

export function forgetLoadedKey(): void {}

/** What `protect` returns, without waiting. */
export function protectedForTest(plain: string, context: string): string {
  const handle = `${PREFIX}${held.size + 1}.${Math.random().toString(36).slice(2)}`;
  held.set(handle, { plain, context });
  return handle;
}

/** What `unprotect` returns, without waiting. */
export function unprotectedForTest(sealed: string, context?: string): string {
  const entry = held.get(sealed);
  if (!entry || (context !== undefined && entry.context !== context))
    throw new VaultError("The saved sign-in could not be opened.");
  return entry.plain;
}
