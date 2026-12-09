import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

import { motion } from "./motion";

describe("spring presets (ADR-0013)", () => {
  it("keeps snappy and smooth free of overshoot", () => {
    expect(motion.spring.snappy.overshoot).toBe(0);
    expect(motion.spring.smooth.overshoot).toBe(0);
  });

  it("limits overshoot to the documented bands", () => {
    expect(motion.spring.lively.overshoot).toBeGreaterThan(0.02);
    expect(motion.spring.lively.overshoot).toBeLessThanOrEqual(0.05);
    expect(motion.spring.celebrate.overshoot).toBeGreaterThan(0.06);
    expect(motion.spring.celebrate.overshoot).toBeLessThanOrEqual(0.1);
  });

  it("settles within about 400ms", () => {
    for (const s of Object.values(motion.spring)) {
      expect(s.durationMs).toBeLessThanOrEqual(420);
    }
  });

  it("ends every easing at exactly 1", () => {
    for (const s of Object.values(motion.spring)) {
      expect(s.easing.endsWith(", 1)")).toBe(true);
    }
  });

  it("matches the generated motion.css", () => {
    const css = readFileSync(new URL("../motion.css", import.meta.url), "utf8");
    for (const [name, s] of Object.entries(motion.spring)) {
      expect(css).toContain(`--motion-spring-${name}: ${s.easing};`);
      expect(css).toContain(`--motion-spring-${name}-dur: ${s.durationMs}ms;`);
    }
  });
});
