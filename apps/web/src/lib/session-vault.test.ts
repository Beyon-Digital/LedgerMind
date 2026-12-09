import "fake-indexeddb/auto";

import { beforeEach, describe, expect, it, vi } from "vitest";

type Vault = typeof import("./session-vault");

async function freshVault(): Promise<Vault> {
  vi.resetModules();
  return import("./session-vault");
}

function resetDatabase(): Promise<void> {
  return new Promise((resolve) => {
    const request = indexedDB.deleteDatabase("ledgermind.vault");
    request.onsuccess = () => resolve();
    request.onerror = () => resolve();
    request.onblocked = () => resolve();
  });
}

beforeEach(async () => {
  vi.unstubAllGlobals();
  await resetDatabase();
});

describe("session vault", () => {
  it("returns the text that was sealed and never stores it readable", async () => {
    const vault = await freshVault();
    const sealed = await vault.protect('{"accessToken":"synthetic-token-1"}', "record");
    expect(vault.isSealed(sealed)).toBe(true);
    expect(sealed).not.toContain("synthetic-token-1");
    expect(sealed).not.toContain("accessToken");
    expect(await vault.unprotect(sealed, "record")).toBe('{"accessToken":"synthetic-token-1"}');
  });

  it("seals the same text differently every time", async () => {
    const vault = await freshVault();
    const first = await vault.protect("same", "record");
    const second = await vault.protect("same", "record");
    expect(first).not.toBe(second);
    expect(await vault.unprotect(second, "record")).toBe("same");
  });

  it("refuses a value moved to another place, altered, or not sealed at all", async () => {
    const vault = await freshVault();
    const sealed = await vault.protect("secret", "record");
    await expect(vault.unprotect(sealed, "verifier")).rejects.toThrow(vault.VaultError);
    // A character inside the data, never the last one, which can carry only padding bits.
    const at = 20;
    const altered = sealed.slice(0, at) + (sealed[at] === "A" ? "B" : "A") + sealed.slice(at + 1);
    await expect(vault.unprotect(altered, "record")).rejects.toThrow(vault.VaultError);
    await expect(vault.unprotect("plain text", "record")).rejects.toThrow(vault.VaultError);
    await expect(vault.unprotect("lm1.", "record")).rejects.toThrow(vault.VaultError);
  });

  it("opens a value after the page was reloaded, with a key that cannot be exported", async () => {
    const before = await freshVault();
    const sealed = await before.protect("kept across reloads", "record");
    const after = await freshVault();
    expect(await after.unprotect(sealed, "record")).toBe("kept across reloads");

    const stored = await new Promise<CryptoKey>((resolve, reject) => {
      const opening = indexedDB.open("ledgermind.vault", 1);
      opening.onerror = () => reject(opening.error);
      opening.onsuccess = () => {
        const read = opening.result.transaction("keys").objectStore("keys").get("session-v1");
        read.onsuccess = () => {
          opening.result.close();
          resolve(read.result as CryptoKey);
        };
        read.onerror = () => reject(read.error);
      };
    });
    expect(stored.extractable).toBe(false);
    await expect(crypto.subtle.exportKey("raw", stored)).rejects.toThrow();
  });

  it("gives two tabs that start at once the same key", async () => {
    const [tabA, tabB] = [await freshVault(), await freshVault()];
    const [fromA, fromB] = await Promise.all([
      tabA.protect("written by tab a", "record"),
      tabB.protect("written by tab b", "record"),
    ]);
    expect(await tabB.unprotect(fromA, "record")).toBe("written by tab a");
    expect(await tabA.unprotect(fromB, "record")).toBe("written by tab b");
  });

  it("cannot open anything after a reload when the browser has no key store", async () => {
    vi.stubGlobal("indexedDB", undefined);
    const before = await freshVault();
    const sealed = await before.protect("lives only in this page", "record");
    expect(await before.unprotect(sealed, "record")).toBe("lives only in this page");
    const after = await freshVault();
    await expect(after.unprotect(sealed, "record")).rejects.toThrow(after.VaultError);
  });
});
