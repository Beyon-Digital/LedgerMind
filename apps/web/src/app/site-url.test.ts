import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { siteUrl } from "./site-url";

function configure(value: unknown): void {
  window.__LEDGERMIND_CONFIG__ = { siteUrl: value } as typeof window.__LEDGERMIND_CONFIG__;
}

beforeEach(() => vi.stubEnv("VITE_SITE_URL", ""));
afterEach(() => {
  vi.unstubAllEnvs();
  delete window.__LEDGERMIND_CONFIG__;
});

describe("siteUrl", () => {
  it("is absent when the deployment names no site", () => {
    expect(siteUrl()).toBeNull();
  });

  it("prefers the runtime value over the build-time one", () => {
    vi.stubEnv("VITE_SITE_URL", "https://build.example");
    expect(siteUrl()).toBe("https://build.example/");
    configure("https://site.example");
    expect(siteUrl()).toBe("https://site.example/");
  });

  it.each(["javascript:alert(1)", "/relative", "site.example", 7])(
    "ignores %s, which is not a web address",
    (value) => {
      configure(value);
      expect(siteUrl()).toBeNull();
    },
  );
});
