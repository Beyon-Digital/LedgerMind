import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

import { describe, expect, it } from "vitest";

import { commandIdempotencyKey, keyedByContent } from "./idempotency";

const SOURCE = fileURLToPath(new URL(".", import.meta.url));

describe("the keys this client makes for a caller", () => {
  it("keeps the same key the content had, and wants a reason", () => {
    expect(keyedByContent("a.b", { id: 1 }, "names one thing")).toBe(
      commandIdempotencyKey("a.b", { id: 1 }),
    );
    expect(() => keyedByContent("a.b", { id: 1 }, " ")).toThrow(/why/i);
  });

  // The server answers a repeated key with the first receipt, so a key made
  // from the content alone turns a second, deliberate entry into nothing.
  it("never makes one from the content without saying so", () => {
    const unnamed = readdirSync(SOURCE)
      .filter((name) => name.endsWith(".ts") && !name.endsWith(".test.ts"))
      .filter((name) => name !== "idempotency.ts")
      .filter((name) =>
        readFileSync(join(SOURCE, name), "utf8").includes(
          "commandIdempotencyKey(",
        ),
      );
    expect(unnamed).toEqual([]);
  });
});
