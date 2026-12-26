// The saved server sign-in, sealed with the key the shell keeps in the operating
// system's keychain. The local runtime seals its own the same way
// (`apps/core/src/local/tokens.rs`): AES-256-GCM, bound to the file's name.

import { createCipheriv, createDecipheriv, randomBytes } from "node:crypto";
import { readFile, rename, rm, writeFile } from "node:fs/promises";
import { basename } from "node:path";

const TAG = 16;
const bound = (name: string) => Buffer.from(`ledgermind/saved-sign-in/v1\0${name}`);

/** The key as the shell sends it, or null when this computer has no keychain. */
export function parseKey(raw: unknown): Buffer | null {
  if (typeof raw !== "string") return null;
  const key = Buffer.from(raw, "base64");
  return key.length === 32 ? key : null;
}

/** The text of a saved file. Null when there is none, or it does not open. */
export async function readSaved(path: string, key: Buffer | null): Promise<string | null> {
  const text = await readFile(path, "utf8").catch(() => null);
  if (text === null) return null;
  let file: { sealed?: unknown; nonce?: unknown; data?: unknown };
  try {
    file = JSON.parse(text) as typeof file;
  } catch {
    return null;
  }
  if (file.sealed !== 1) {
    // From before there was a key: sealed now, once. If that fails the readable
    // one stays, and the next start tries again.
    if (key) await writeSaved(path, text, key).catch(() => undefined);
    return text;
  }
  if (!key || typeof file.nonce !== "string" || typeof file.data !== "string") return null;
  try {
    const data = Buffer.from(file.data, "base64");
    const open = createDecipheriv("aes-256-gcm", key, Buffer.from(file.nonce, "base64"), {
      authTagLength: TAG,
    });
    open.setAAD(bound(basename(path)));
    open.setAuthTag(data.subarray(-TAG));
    return Buffer.concat([open.update(data.subarray(0, -TAG)), open.final()]).toString("utf8");
  } catch {
    return null;
  }
}

/** Written beside it and renamed over it, readable by the person alone. */
export async function writeSaved(path: string, text: string, key: Buffer | null): Promise<void> {
  let contents = text;
  if (key) {
    const nonce = randomBytes(12);
    const seal = createCipheriv("aes-256-gcm", key, nonce, { authTagLength: TAG });
    seal.setAAD(bound(basename(path)));
    const data = Buffer.concat([seal.update(text, "utf8"), seal.final(), seal.getAuthTag()]);
    contents = JSON.stringify({
      sealed: 1,
      nonce: nonce.toString("base64"),
      data: data.toString("base64"),
    });
  }
  const fresh = `${path}.new`;
  await rm(fresh, { force: true });
  await writeFile(fresh, contents, { mode: 0o600, flush: true });
  await rename(fresh, path);
}
