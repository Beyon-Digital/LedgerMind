/** Seals what the browser keeps about a sign-in (tokens, the PKCE verifier) so
 * that the stored text is never readable on its own.
 *
 * The key is a non-extractable AES-GCM key that lives in IndexedDB, so the
 * bytes of it never reach script, and a copy of localStorage or of a profile
 * folder without the key store opens nothing. Script running in this page can
 * still ask the browser to open a sealed value; this protects what is at rest,
 * not the page itself.
 *
 * Without IndexedDB the key lives only in this page's memory: a sealed value
 * then cannot be opened after a reload and the person signs in again. */

const DATABASE = "ledgermind.vault";
const STORE = "keys";
const KEY_NAME = "session-v1";
const PREFIX = "lm1.";
const IV_BYTES = 12;

export class VaultError extends Error {
  /** "key": the key could not be loaded now, so the value may still be fine.
   * "data": the value cannot be opened with the key, and never will be. */
  readonly reason: "key" | "data";
  constructor(message: string, reason: "key" | "data" = "data") {
    super(message);
    this.name = "VaultError";
    this.reason = reason;
  }
}

let loading: Promise<CryptoKey> | null = null;

function request<T>(source: IDBRequest<T>): Promise<T> {
  return new Promise((resolve, reject) => {
    source.onsuccess = () => resolve(source.result);
    source.onerror = () => reject(source.error ?? new Error("IndexedDB request failed"));
  });
}

function opened(): Promise<IDBDatabase | null> {
  if (typeof indexedDB === "undefined") return Promise.resolve(null);
  return new Promise((resolve) => {
    try {
      const opening = indexedDB.open(DATABASE, 1);
      opening.onupgradeneeded = () => opening.result.createObjectStore(STORE);
      opening.onsuccess = () => resolve(opening.result);
      opening.onerror = () => resolve(null);
      opening.onblocked = () => resolve(null);
    } catch {
      resolve(null);
    }
  });
}

function generate(): Promise<CryptoKey> {
  return crypto.subtle.generateKey({ name: "AES-GCM", length: 256 }, false, ["encrypt", "decrypt"]);
}

async function load(): Promise<CryptoKey> {
  const database = await opened();
  // No key store at all (or it cannot be opened): a key for this page only.
  if (!database) return generate();
  try {
    const existing = await request<CryptoKey | undefined>(
      database.transaction(STORE, "readonly").objectStore(STORE).get(KEY_NAME),
    );
    if (existing) return existing;
    // Two tabs can reach this at once. The write transaction keeps whichever
    // key was stored first and every tab then uses that one.
    const fresh = await generate();
    const store = database.transaction(STORE, "readwrite").objectStore(STORE);
    const winner = await request<CryptoKey | undefined>(store.get(KEY_NAME));
    if (winner) return winner;
    await request(store.put(fresh, KEY_NAME));
    return fresh;
  } finally {
    database.close();
  }
}

function key(): Promise<CryptoKey> {
  loading ??= load().catch((error: unknown) => {
    loading = null;
    throw error;
  });
  return loading;
}

function bytesToText(bytes: Uint8Array): string {
  let text = "";
  for (const byte of bytes) text += String.fromCharCode(byte);
  return btoa(text).replaceAll("+", "-").replaceAll("/", "_").replace(/=+$/, "");
}

function textToBytes(text: string): Uint8Array {
  const padded = text.replaceAll("-", "+").replaceAll("_", "/");
  const raw = atob(padded + "=".repeat((4 - (padded.length % 4)) % 4));
  return Uint8Array.from(raw, (character) => character.charCodeAt(0));
}

/** True for text that `protect` produced. */
export function isSealed(value: string): boolean {
  return value.startsWith(PREFIX);
}

/** Encrypts `plain`. `context` names where the result is kept; a value sealed
 * for one place cannot be opened as if it came from another. */
export async function protect(plain: string, context: string): Promise<string> {
  try {
    const iv = crypto.getRandomValues(new Uint8Array(IV_BYTES));
    const encrypted = await crypto.subtle.encrypt(
      { name: "AES-GCM", iv, additionalData: new TextEncoder().encode(context) },
      await key(),
      new TextEncoder().encode(plain),
    );
    const out = new Uint8Array(IV_BYTES + encrypted.byteLength);
    out.set(iv, 0);
    out.set(new Uint8Array(encrypted), IV_BYTES);
    return PREFIX + bytesToText(out);
  } catch {
    throw new VaultError("The browser could not protect the saved sign-in.", "key");
  }
}

/** The text `protect` was given, or a VaultError when it cannot be opened (the key
 * is gone, the value was altered, or it belongs to another place). */
export async function unprotect(sealed: string, context: string): Promise<string> {
  let usable: CryptoKey;
  try {
    usable = await key();
  } catch {
    throw new VaultError("The saved sign-in could not be opened.", "key");
  }
  try {
    if (!isSealed(sealed)) throw new Error("not sealed");
    const bytes = textToBytes(sealed.slice(PREFIX.length));
    const plain = await crypto.subtle.decrypt(
      {
        name: "AES-GCM",
        iv: bytes.slice(0, IV_BYTES),
        additionalData: new TextEncoder().encode(context),
      },
      usable,
      bytes.slice(IV_BYTES),
    );
    return new TextDecoder().decode(plain);
  } catch {
    throw new VaultError("The saved sign-in could not be opened.", "data");
  }
}

/** Test seam: forget the loaded key so the next call loads it again. */
export function forgetLoadedKey(): void {
  loading = null;
}
