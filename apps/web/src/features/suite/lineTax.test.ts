import { describe, expect, it } from "vitest";

import {
  GST_STATES,
  carriedLineFields,
  choiceModel,
  choiceValue,
  codeWithRates,
  codeWordsOf,
  describeTaxRefusal,
  findTaxRefusal,
  headerPlace,
  lineSetPayload,
  parseChoiceValue,
  parseTaxRefusal,
  placeWords,
  ratesInWords,
  reasonError,
  reasonRequired,
  refusalAction,
  refusalSentence,
  stateLabel,
  taxDateLabel,
  taxSourceLabel,
  unresolvedWords,
} from "./lineTax";
import {
  ALL_CODES,
  EXP0,
  GST18,
  GST5,
  IGST18,
  docLine,
  draftPreview,
  taxLine,
} from "./lineTaxFixtures";

describe("dates and rates", () => {
  it("writes a tax date as day, month name and year from the text", () => {
    expect(taxDateLabel("2025-08-14")).toBe("14 Aug 2025");
    expect(taxDateLabel("2026-01-01")).toBe("1 Jan 2026");
    expect(taxDateLabel("not a date")).toBe("not a date");
  });

  it("puts a code's components in words and trims trailing zeros of a rate", () => {
    expect(ratesInWords(GST18.components ?? [])).toBe("CGST 9% + SGST 9%");
    expect(ratesInWords(GST5.components ?? [])).toBe("CGST 2.5% + SGST 2.5%");
    expect(ratesInWords([])).toBe("");
    expect(codeWithRates(IGST18)).toBe("IGST18 (IGST 18%)");
    expect(codeWithRates({ code: "NIL" })).toBe("NIL");
  });
});

describe("tax source", () => {
  it("has a label for every source a person sees and none for an undetermined line", () => {
    expect(taxSourceLabel("DETERMINED")).toBe("Set from item and place of supply");
    expect(taxSourceLabel("OVERRIDE")).toBe("Changed by you");
    expect(taxSourceLabel("MANUAL")).toBe("Chosen by you");
    expect(taxSourceLabel("UNRESOLVED")).toBe("Choose a tax code for this line");
    expect(taxSourceLabel("NOT_TAXABLE")).toBe("No tax");
    expect(taxSourceLabel("ORIGINAL")).toBe("Same as the original document");
    expect(taxSourceLabel("NOT_DETERMINED")).toBeNull();
    expect(taxSourceLabel(null)).toBeNull();
  });

  it("says why a line could not be settled", () => {
    expect(unresolvedWords("missing_fact:item_category")).toBe("The item has no tax category.");
    expect(unresolvedWords("missing_fact:place_of_supply")).toBe(
      "The place of supply is not known.",
    );
    expect(unresolvedWords("no_candidate")).toBe("No tax code is in force for it on the tax date.");
    expect(unresolvedWords("ambiguous:GST5,GST18")).toBe("More than one tax code fits.");
    expect(unresolvedWords(null)).toBe("The books could not settle this line.");
  });
});

describe("reverse charge refusals", () => {
  it("says what to do about a bill charged both ways", () => {
    expect(refusalSentence("reverse_charge_mixed")).toBe(
      "This bill has reverse-charge lines and lines the supplier charges tax on. A supplier bills one way or the other: split it into two bills.",
    );
    expect(describeTaxRefusal("[FORBIDDEN] reverse_charge_mixed (403)")?.action).toBeNull();
  });

  it("refuses a reverse-charge line priced including tax", () => {
    expect(refusalSentence("reverse_charge_inclusive")).toBe(
      "A reverse-charge line cannot be priced including tax. Enter the amount the supplier billed.",
    );
  });

  it("names the sale line that carries a reverse-charge purchase code", () => {
    const described = describeTaxRefusal("issue refused: reverse_charge_on_sale:2.");
    expect(described?.sentence).toBe(
      "Line 2 uses a reverse-charge purchase code, which cannot go on a sale. Choose another code.",
    );
    expect(described?.action).toEqual({
      kind: "choose_code",
      label: "Choose a tax code",
      ordinal: 2,
    });
  });
});

describe("refusal sentences", () => {
  it("names the lines that need a tax code", () => {
    expect(refusalSentence("tax_unresolved:2,3")).toBe(
      "Lines 2 and 3 need a tax code before you can issue.",
    );
    expect(refusalSentence("tax_unresolved:2")).toBe(
      "Line 2 needs a tax code before you can issue.",
    );
    expect(refusalSentence("tax_unresolved:1,2,3")).toBe(
      "Lines 1, 2 and 3 need a tax code before you can issue.",
    );
    expect(refusalSentence("tax_unresolved:1", { action: "register" })).toBe(
      "Line 1 needs a tax code before you can register.",
    );
  });

  it("gives the changed tax for the issue date with both outcomes in words", () => {
    const codeWords = (code: string) =>
      ({ GST18: "CGST 9% + SGST 9%", IGST18: "IGST 18%" })[code] ?? null;
    expect(
      refusalSentence("tax_determination_changed:2:GST18:IGST18:2025-08-14", { codeWords }),
    ).toBe(
      "Line 2's tax for 14 Aug 2025 is IGST 18%, not CGST 9% + SGST 9%. Review the tax for that date before issuing.",
    );
    expect(
      refusalSentence("tax_determination_changed:1:GST18:not_taxable:2026-02-01", { codeWords }),
    ).toBe(
      "Line 1's tax for 1 Feb 2026 is no tax, not CGST 9% + SGST 9%. Review the tax for that date before issuing.",
    );
    expect(
      refusalSentence("tax_determination_changed:3:GST18:unresolved:2026-02-01", { codeWords }),
    ).toBe(
      "Line 3's tax for 1 Feb 2026 can no longer be worked out automatically (it was CGST 9% + SGST 9%). Review the tax for that date before issuing.",
    );
    expect(refusalSentence("tax_determination_changed:3:unresolved:GST5:2026-02-01")).toBe(
      "Line 3's tax for 1 Feb 2026 is GST5. Review the tax for that date before issuing.",
    );
  });

  it("falls back to the codes when the screen does not know their rates", () => {
    expect(refusalSentence("tax_determination_changed:2:GST18:IGST18:2025-08-14")).toBe(
      "Line 2's tax for 14 Aug 2025 is IGST18, not GST18. Review the tax for that date before issuing.",
    );
  });

  it("explains each other refusal in words naming the line", () => {
    expect(refusalSentence("tax_override_reason_required:2:GST18")).toBe(
      "Line 2 needs a reason. The books suggest GST18, so a different choice has to say why.",
    );
    expect(refusalSentence("tax_override_reason_required:2:not_taxable")).toContain(
      "No tax applies to this line",
    );
    expect(refusalSentence("tax_code_not_applicable:2:GST9")).toBe(
      "GST9 cannot be used on line 2 here. Choose one of the codes offered for it.",
    );
    expect(refusalSentence("tax_choice_conflict:4")).toBe(
      "Line 4 has both a tax code and no tax. Choose one of them.",
    );
    expect(refusalSentence("tax_code_unknown:1:ZZZ")).toContain("ZZZ");
    expect(refusalSentence("tax_code_inactive:1:OLD5")).toBe(
      "Tax code OLD5 on line 1 is no longer active. Choose another code.",
    );
    expect(refusalSentence("tax_code_not_in_force:1:GST12:2026-01-05")).toBe(
      "Tax code GST12 on line 1 was not in force on 5 Jan 2026. Choose another code or change the tax date.",
    );
    expect(refusalSentence("tax_original_unreadable:2:GST18")).toContain("line 2");
    expect(refusalSentence("place_of_supply_invalid")).toBe(
      "That place of supply is not valid. Choose a state or Outside India.",
    );
    expect(refusalSentence("place_of_supply_reason_required")).toBe(
      "Say why you are changing the place of supply.",
    );
  });

  it("reads nothing else as a refusal", () => {
    for (const text of [
      "",
      "VERSION_CONFLICT",
      "tax_unresolved",
      "tax_unresolved:x",
      "tax_unresolved:0",
      "tax_determination_changed:2:GST18",
      "constructor:1",
      "tax_unknown_thing:1:A",
    ]) {
      expect(parseTaxRefusal(text)).toBeNull();
      expect(refusalSentence(text)).toBeNull();
    }
  });

  it("finds a token inside a longer message and ignores trailing punctuation", () => {
    expect(findTaxRefusal("Forbidden: tax_unresolved:2,3.")).toMatchObject({
      kind: "unresolved",
      ordinals: [2, 3],
    });
    expect(findTaxRefusal("tax_code_not_in_force:1:GST5:2026-01-05)")).toMatchObject({
      kind: "code_not_in_force",
      date: "2026-01-05",
    });
    expect(findTaxRefusal("The command did not complete.")).toBeNull();
    expect(findTaxRefusal(null)).toBeNull();
  });

  it("offers the action that fixes each refusal", () => {
    const action = (token: string) => {
      const refusal = parseTaxRefusal(token);
      return refusal ? refusalAction(refusal) : "not a refusal";
    };
    expect(action("tax_unresolved:2,3")).toEqual({
      kind: "choose_code",
      label: "Choose a tax code",
      ordinal: 2,
    });
    expect(action("tax_code_inactive:4:OLD")).toMatchObject({ kind: "choose_code", ordinal: 4 });
    expect(action("tax_determination_changed:2:GST18:IGST18:2025-08-14")).toEqual({
      kind: "review_date",
      label: "Review tax for 14 Aug 2025",
      date: "2025-08-14",
    });
    expect(action("tax_override_reason_required:2:GST18")).toBeNull();
    expect(action("place_of_supply_reason_required")).toBeNull();
  });

  it("describes a failure message with its sentence and action, or not at all", () => {
    const described = describeTaxRefusal("tax_unresolved:3", { action: "issue" });
    expect(described?.sentence).toBe("Line 3 needs a tax code before you can issue.");
    expect(described?.action).toMatchObject({ kind: "choose_code", ordinal: 3 });
    expect(describeTaxRefusal("Period closed")).toBeNull();
  });
});

describe("place of supply", () => {
  it("lists India's state codes and words a state as name and code", () => {
    expect(GST_STATES.find((s) => s.code === "27")?.name).toBe("Maharashtra");
    expect(new Set(GST_STATES.map((s) => s.code)).size).toBe(GST_STATES.length);
    expect(stateLabel("27")).toBe("Maharashtra (27)");
    expect(stateLabel("25")).toBe("25");
    expect(placeWords({ country: "IN", region: "29" })).toBe("Karnataka (29)");
    expect(placeWords({ country: "US", region: null })).toBe("Outside India");
    expect(placeWords({ country: "IN", region: null })).toBeNull();
  });

  it("shows the override, the one place every line shares, a difference, or nothing", () => {
    const header = draftPreview([]).tax;
    expect(
      headerPlace(
        { ...header, place_of_supply_override: { value: "export", reason: "LUT", set_by: "user" } },
        [],
      ),
    ).toEqual({
      kind: "known",
      words: "Outside India",
      source: "set by you",
      reason: "LUT",
      override: true,
    });
    expect(headerPlace(header, [taxLine(), taxLine({ line_key: "line-2" })])).toMatchObject({
      kind: "known",
      words: "Maharashtra (27)",
      source: "from the shipping address",
      override: false,
    });
    expect(
      headerPlace(header, [
        taxLine(),
        taxLine({
          line_key: "line-2",
          place_of_supply: { country: "IN", region: "29", source: "gstin" },
        }),
      ]),
    ).toEqual({ kind: "varies" });
    expect(headerPlace(header, [taxLine({ place_of_supply: null })])).toEqual({ kind: "unknown" });
  });
});

describe("the choice a person makes", () => {
  it("puts the determined code first as the recommended choice, then the others", () => {
    const model = choiceModel(taxLine());
    expect(model.recommended).toEqual({ kind: "auto" });
    expect(model.options.map((o) => o.label)).toEqual([
      "Recommended: GST18 (CGST 9% + SGST 9%)",
      "IGST18 (IGST 18%)",
      "GST5 (CGST 2.5% + SGST 2.5%)",
      "EXP0 (IGST 0%)",
      "No tax",
    ]);
    expect(model.current).toEqual({ kind: "auto" });
  });

  it("recommends no tax when no document tax applies and offers no second 'No tax'", () => {
    const model = choiceModel(
      taxLine({
        outcome: "not_taxable",
        tax_source: "NOT_TAXABLE",
        tax_code: null,
        candidates: [],
        determined_tax_code: null,
      }),
    );
    expect(model.options[0]).toEqual({ value: "auto", label: "Recommended: no tax" });
    expect(model.options.filter((o) => o.label === "No tax")).toHaveLength(0);
  });

  it("offers the suggested codes of an unresolved line and picks none for the person", () => {
    const model = choiceModel(
      taxLine({
        outcome: "unresolved",
        tax_source: "UNRESOLVED",
        tax_code: null,
        candidates: [GST5, GST18],
        other_codes: [IGST18, EXP0],
        determined_tax_code: null,
      }),
    );
    expect(model.recommended).toBeNull();
    expect(model.current).toBeNull();
    expect(model.options.map((o) => o.value)).toEqual([
      "code:GST5",
      "code:GST18",
      "code:IGST18",
      "code:EXP0",
      "no_tax",
    ]);
    expect(model.options[0]?.label.startsWith("Suggested: ")).toBe(true);
  });

  it("opens an overridden line on its own choice, and offers to keep an original", () => {
    const overridden = choiceModel(
      taxLine({ tax_source: "OVERRIDE", tax_code: "IGST18", tax_reason: "Customer is in Goa" }),
    );
    expect(overridden.current).toEqual({ kind: "code", code: "IGST18" });
    const noTax = choiceModel(taxLine({ tax_source: "MANUAL", tax_code: null }));
    expect(noTax.current).toEqual({ kind: "no_tax" });
    const original = choiceModel(
      taxLine({ tax_source: "ORIGINAL", outcome: "original", candidates: [] }),
    );
    expect(original.options[0]?.label).toBe("Same as the original: GST18");
    expect(original.recommended).toEqual({ kind: "auto" });
  });

  it("asks for a reason exactly when a determined outcome exists and the choice differs", () => {
    const determined = choiceModel(taxLine());
    expect(reasonRequired(determined, { kind: "auto" })).toBe(false);
    expect(reasonRequired(determined, { kind: "code", code: "IGST18" })).toBe(true);
    expect(reasonRequired(determined, { kind: "no_tax" })).toBe(true);
    const unresolved = choiceModel(taxLine({ outcome: "unresolved", tax_source: "UNRESOLVED" }));
    expect(reasonRequired(unresolved, { kind: "code", code: "GST5" })).toBe(false);
    expect(reasonRequired(unresolved, { kind: "no_tax" })).toBe(false);
  });

  it("checks a reason's length and round-trips a choice through a select value", () => {
    expect(reasonError("   ")).toBe("Say why you are changing this line's tax.");
    expect(reasonError("a".repeat(501))).toBe("Keep the reason to 500 characters or fewer.");
    expect(reasonError("a".repeat(500))).toBeNull();
    for (const choice of [
      { kind: "auto" } as const,
      { kind: "no_tax" } as const,
      { kind: "code", code: "GST18" } as const,
    ]) {
      expect(parseChoiceValue(choiceValue(choice))).toEqual(choice);
    }
  });
});

describe("the update payload", () => {
  const lines = [
    docLine({ line_id: "line-2", ordinal: 2, description: "Hosting", source_line_ref: "orig-2" }),
    docLine({ line_id: "line-1", ordinal: 1, discount_percent: "10" }),
    docLine({
      line_id: "line-3",
      ordinal: 3,
      tax_code: null,
      account_id: "acct-1",
      tax_mode: "EXCLUSIVE",
    }),
    docLine({ line_id: "line-4", ordinal: 4, tax_code: "IGST18" }),
    docLine({ line_id: "line-5", ordinal: 5, tax_code: null }),
  ];
  const preview = draftPreview([
    taxLine({ line_key: "line-1" }),
    taxLine({ line_key: "line-2", tax_source: "ORIGINAL", outcome: "original" }),
    taxLine({
      line_key: "line-3",
      tax_source: "UNRESOLVED",
      outcome: "unresolved",
      tax_code: null,
    }),
    taxLine({
      line_key: "line-4",
      tax_source: "OVERRIDE",
      tax_code: "IGST18",
      tax_reason: "Customer in Goa",
    }),
    taxLine({
      line_key: "line-5",
      tax_source: "MANUAL",
      tax_code: null,
      tax_reason: "Exempt sale",
    }),
  ]);

  it("sends the whole line set in order, keeping each line's own fields and stored choice", () => {
    const set = lineSetPayload(lines, preview);
    expect(set.map((l) => l.description)).toEqual([
      "Consulting services",
      "Hosting",
      "Consulting services",
      "Consulting services",
      "Consulting services",
    ]);
    // Determined, original and unresolved lines are settled again; the original keeps its reference.
    expect(set[0]).toMatchObject({ tax_code: null, discount_percent: "10", source_line_ref: null });
    expect(set[1]).toMatchObject({ tax_code: null, source_line_ref: "orig-2" });
    expect(set[2]).toMatchObject({ tax_code: null, account_id: "acct-1", tax_mode: "EXCLUSIVE" });
    // An override keeps its code and its reason; a manual "no tax" keeps both too.
    expect(set[3]).toMatchObject({ tax_code: "IGST18", tax_reason: "Customer in Goa" });
    expect(set[3]).not.toHaveProperty("tax_choice");
    expect(set[4]).toMatchObject({
      tax_code: null,
      tax_choice: "NO_TAX",
      tax_reason: "Exempt sale",
    });
    // A zero discount is sent as no discount, as the screens always have.
    expect(lineSetPayload([docLine()], draftPreview([taxLine()]))[0]).toMatchObject({
      discount_percent: null,
    });
  });

  it("applies a code with its reason to one line only", () => {
    const set = lineSetPayload(lines, preview, {
      ordinal: 2,
      choice: { kind: "code", code: "GST5" },
      reason: "  Reduced rate applies  ",
    });
    expect(set[1]).toMatchObject({
      tax_code: "GST5",
      tax_reason: "Reduced rate applies",
      source_line_ref: "orig-2",
    });
    expect(set[0]).toMatchObject({ tax_code: null });
    expect(set[3]).toMatchObject({ tax_code: "IGST18", tax_reason: "Customer in Goa" });
  });

  it("sends 'no tax' as an explicit choice, and 'recommended' as the books deciding again", () => {
    const noTax = lineSetPayload(lines, preview, {
      ordinal: 1,
      choice: { kind: "no_tax" },
      reason: "Zero-rated by LUT",
    });
    expect(noTax[0]).toMatchObject({
      tax_code: null,
      tax_choice: "NO_TAX",
      tax_reason: "Zero-rated by LUT",
    });
    const auto = lineSetPayload(lines, preview, {
      ordinal: 4,
      choice: { kind: "auto" },
      reason: "left over",
    });
    expect(auto[3]).toEqual(expect.objectContaining({ tax_code: null }));
    expect(auto[3]).not.toHaveProperty("tax_reason");
    expect(auto[3]).not.toHaveProperty("tax_choice");
  });

  it("keeps the code of a line saved before determination and of an undetermined workspace", () => {
    const legacy = lineSetPayload(
      [docLine({ tax_code: "VAT" })],
      draftPreview([taxLine({ tax_source: null, tax_code: "VAT" })]),
    );
    expect(legacy[0]).toMatchObject({ tax_code: "VAT" });
    const undetermined = lineSetPayload(
      [docLine({ tax_code: "VAT" })],
      draftPreview([taxLine({ tax_source: "NOT_DETERMINED", tax_code: "VAT" })], {
        engaged: false,
      }),
    );
    expect(undetermined[0]).toMatchObject({ tax_code: "VAT" });
  });

  it("carries what a form does not edit, so a saved edit keeps each line's choice", () => {
    // The same fields, line for line, as the full line set sends.
    const set = lineSetPayload(lines, preview);
    [...lines]
      .sort((a, b) => a.ordinal - b.ordinal)
      .forEach((line, index) => {
        const carried = carriedLineFields(line, preview);
        expect(carried).toMatchObject({
          discount_percent: set[index]!.discount_percent,
          tax_mode: set[index]!.tax_mode,
          account_id: set[index]!.account_id,
          dimension_set_id: set[index]!.dimension_set_id,
          source_line_ref: set[index]!.source_line_ref,
          tax_code: set[index]!.tax_code,
        });
        expect(carried).not.toHaveProperty("description");
        expect(carried).not.toHaveProperty("quantity");
      });
    expect(carriedLineFields(lines[3]!, preview)).toMatchObject({
      tax_code: "IGST18",
      tax_reason: "Customer in Goa",
    });
    expect(carriedLineFields(lines[4]!, preview)).toMatchObject({
      tax_code: null,
      tax_choice: "NO_TAX",
      tax_reason: "Exempt sale",
    });
  });

  it("knows a code's rates in words from everything the preview names", () => {
    const words = codeWordsOf(
      draftPreview([taxLine({ candidates: [GST18], other_codes: ALL_CODES.slice(1) })]),
    );
    expect(words("GST18")).toBe("CGST 9% + SGST 9%");
    expect(words("IGST18")).toBe("IGST 18%");
    expect(words("NOPE")).toBeNull();
  });
});
