import { describe, expect, it } from "vitest";

import { stripBase, withBase } from "./base";

describe("base path", () => {
  it("is invisible at the root", () => {
    expect(withBase("/users", "")).toBe("/users");
    expect(stripBase("/users", "")).toBe("/users");
  });

  it("prefixes and removes a sub-path", () => {
    expect(withBase("/users?q=a", "/platform")).toBe("/platform/users?q=a");
    expect(withBase("/", "/platform")).toBe("/platform/");
    expect(stripBase("/platform/users", "/platform")).toBe("/users");
    expect(stripBase("/platform", "/platform")).toBe("/");
    expect(stripBase("/platform/", "/platform")).toBe("/");
  });

  it("does not strip a path that only starts with the same letters", () => {
    expect(stripBase("/platforms", "/platform")).toBe("/platforms");
  });
});
