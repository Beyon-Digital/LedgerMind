import {
  actCopy,
  applyRefusal,
  canonicalCap,
  capError,
  changedLine,
  confirmWords,
  hasNoActivePolicy,
} from "@finops/api-client";
import fc from "fast-check";
import { describe, expect, it } from "vitest";

import { autonomyRead, routineRead } from "../home/surfaceWorld";

describe("canonicalCap", () => {
  it.each([
    ["5000", "5000.0000"],
    ["5000.5", "5000.5000"],
    ["5000.50", "5000.5000"],
    ["0.0001", "0.0001"],
    ["007.25", "7.2500"],
    [" 12 ", "12.0000"],
    ["999999999999999999999999.9999", "999999999999999999999999.9999"],
  ])("makes %s canonical as %s", (typed, canonical) => {
    expect(canonicalCap(typed)).toBe(canonical);
  });

  it.each([
    "",
    "0",
    "0.0000",
    "-5",
    "+5",
    "5000.12345",
    "1,000",
    "1e3",
    ".5",
    "5.",
    "ten",
    "1000000000000000000000000000",
  ])("refuses %j", (typed) => {
    expect(canonicalCap(typed)).toBeNull();
  });

  // A cap is exact text from the keyboard to the server. Generated amounts of
  // up to 24 whole digits and 4 decimals keep every digit, which a binary float
  // would not, and the canonical form is what the server's format_money gives.
  it("keeps every digit of any valid amount and never goes through a number", () => {
    const digits = (min: number, max: number) =>
      fc
        .array(fc.constantFrom(..."0123456789".split("")), { minLength: min, maxLength: max })
        .map((d) => d.join(""));
    fc.assert(
      fc.property(digits(1, 24), fc.option(digits(1, 4), { nil: undefined }), (whole, fraction) => {
        const typed = fraction === undefined ? whole : `${whole}.${fraction}`;
        const canonical = canonicalCap(typed);
        const nonzero = /[1-9]/.test(whole + (fraction ?? ""));
        if (!nonzero) {
          expect(canonical).toBeNull();
          return;
        }
        expect(canonical).toBe(
          `${whole.replace(/^0+(?=\d)/, "")}.${(fraction ?? "").padEnd(4, "0")}`,
        );
        // Canonical text is already canonical.
        expect(canonicalCap(canonical as string)).toBe(canonical);
      }),
      { numRuns: 300 },
    );
  });
});

describe("capError", () => {
  it("is quiet for an empty field and a good amount", () => {
    expect(capError("", "INR")).toBeNull();
    expect(capError("  ", "INR")).toBeNull();
    expect(capError("5000.50", "INR")).toBeNull();
  });

  it("names what is wrong, with the workspace currency", () => {
    expect(capError("0", "INR")).toBe("Enter an amount above zero, in INR.");
    expect(capError("-3", "INR")).toBe("Enter an amount above zero, in INR.");
    expect(capError("5.12345", "INR")).toBe("Use at most four digits after the decimal point.");
    expect(capError("1".repeat(25), "INR")).toBe("That amount is too large.");
    expect(capError("1,000", "INR")).toBe("Enter digits only, like 5000 or 5000.50, in INR.");
  });
});

const SET = { preset: "review_everything", policy_set_id: "set-1" } as const;

describe("changedLine", () => {
  it("says nothing when no policy is active, as nothing was changed", () => {
    expect(
      changedLine({
        preset: "custom",
        policy_set_id: null,
        changed_by_name: null,
        changed_at: null,
      }),
    ).toBeNull();
  });

  it("names the person and when", () => {
    const at = new Date(Date.now() - 2 * 3_600_000).toISOString();
    expect(changedLine({ ...SET, changed_by_name: "Asha Rao", changed_at: at })).toBe(
      "Last changed by Asha Rao, 2 hours ago.",
    );
  });

  it("says a setting nobody chose is the starting one, and an automatic one is automatic", () => {
    expect(changedLine({ ...SET, changed_by_name: null, changed_at: null })).toBe(
      "This is the starting setting. Nobody has changed it.",
    );
    const at = new Date(Date.now() - 3 * 24 * 3_600_000).toISOString();
    expect(changedLine({ ...SET, changed_by_name: null, changed_at: at })).toBe(
      "Set up automatically, 3 days ago.",
    );
  });
});

describe("confirmWords", () => {
  it("says what Routine will start and what stays with a person", () => {
    const words = confirmWords("routine_on_its_own", "5000.5000", "INR", false);
    expect(words.willStart).toContain("journals up to INR 5000.5000 on its own");
    expect(words.willStart).toContain("No one approves them first");
    expect(words.willNot).toContain("Paying and filing always need a person");
    expect(words.note).toBeNull();
  });

  it("says Review everything stops everything and leaves past work alone", () => {
    const words = confirmWords("review_everything", null, "INR", false);
    expect(words.willStart).toContain("Nothing is done on its own");
    expect(words.willNot).toContain("already made are not touched");
  });

  it("says a preset replaces custom rules", () => {
    expect(confirmWords("review_everything", null, "INR", true).note).toBe(
      "This replaces the custom rules now in place.",
    );
  });
});

describe("applyRefusal", () => {
  it("treats a stale or missing revision as someone else's change", () => {
    for (const reason of ["stale_policy_revision", "policy_revision_required"]) {
      const refusal = applyRefusal(reason, "INR");
      expect(refusal.stale).toBe(true);
      expect(refusal.words).toContain("Someone else changed these settings");
    }
  });

  it("puts every cap and currency reason in words naming the base currency", () => {
    for (const reason of [
      "cap_invalid",
      "cap_required",
      "cap_not_positive",
      "cap_too_precise",
      "cap_too_large",
      "currency_not_base",
    ]) {
      const refusal = applyRefusal(reason, "INR");
      expect(refusal.stale).toBe(false);
      expect(refusal.words).not.toMatch(/[a-z]+_[a-z]+/);
    }
    expect(applyRefusal("currency_not_base", "INR").words).toContain("INR");
  });

  it("says a missing permission and never shows a code", () => {
    expect(applyRefusal("capability:policy:manage", "INR").words).toContain("permission");
    expect(applyRefusal("something_unexpected", "INR").words).toBe(
      "The change did not go through. Nothing was changed.",
    );
  });
});

describe("actCopy", () => {
  it("keeps the review-first words under Review everything", () => {
    const copy = actCopy(autonomyRead());
    expect(copy.intro).toContain("never executed without your approval");
    expect(copy.act).toBe("Stages a proposal you review first — nothing posts until you approve.");
  });

  it("says what runs on its own under Routine, with the exact cap", () => {
    const copy = actCopy(routineRead("5000.5000"));
    expect(copy.act).toContain("Journals up to INR 5000.5000 in an open period post on their own");
    expect(copy.intro).not.toContain("never executed without your approval");
  });

  it("points at the custom rules under a custom set, and at Autonomy while unknown", () => {
    expect(actCopy(autonomyRead({ preset: "custom", label: "Custom" })).act).toContain(
      "custom rules",
    );
    expect(actCopy(undefined).act).toContain("set under Autonomy");
  });
});

describe("hasNoActivePolicy", () => {
  it("is only a custom read with no policy set behind it", () => {
    expect(hasNoActivePolicy({ preset: "custom", policy_set_id: null })).toBe(true);
    expect(hasNoActivePolicy({ preset: "custom", policy_set_id: "set-1" })).toBe(false);
    expect(hasNoActivePolicy({ preset: "review_everything", policy_set_id: null })).toBe(false);
  });

  it("is said by Act as refused, not as custom rules", () => {
    const copy = actCopy(autonomyRead({ preset: "custom", label: "Custom", policy_set_id: null }));
    expect(copy.act).toContain("No policy is active");
    expect(copy.act).not.toContain("custom rules");
    expect(copy.intro).not.toContain("custom rules");
  });
});
