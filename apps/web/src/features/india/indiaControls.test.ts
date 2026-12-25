import fc from "fast-check";
import { describe, expect, it } from "vitest";
import { indiaControlsVisible, type TaxRegistration } from "@finops/api-client";

const registration = (pack_id: string, is_active: boolean) =>
  ({ pack_id, is_active }) as TaxRegistration;

const india = fc.constantFrom("in-gst", "in-tds");
const foreign = fc
  .oneof(fc.constantFrom("uk-vat", "us-sales-tax", "in", "IN-GST", "in-gst-old"), fc.string())
  .filter((pack) => pack !== "in-gst" && pack !== "in-tds");
/** Registrations that must never show India's controls. */
const others = fc.array(
  fc.oneof(
    fc.tuple(foreign, fc.boolean()).map(([pack, active]) => registration(pack, active)),
    india.map((pack) => registration(pack, false)),
  ),
  { maxLength: 6 },
);
/** The same, with one active India registration somewhere among them. */
const withIndia = fc.tuple(others, india, fc.nat()).map(([list, pack, at]) => {
  const cut = at % (list.length + 1);
  return [...list.slice(0, cut), registration(pack, true), ...list.slice(cut)];
});

const settled = (registrations: TaxRegistration[]) => ({
  isSuccess: true,
  data: { registrations },
});
/** Loading or failed, with nothing yet or with what an earlier answer said. */
const unsettled = fc
  .option(fc.oneof(others, withIndia), { nil: undefined })
  .map((registrations) => ({
    isSuccess: false,
    data: registrations && { registrations },
  }));

const state = fc.oneof(
  unsettled.map((query) => ({ query, visible: false })),
  others.map((list) => ({ query: settled(list), visible: false })),
  withIndia.map((list) => ({ query: settled(list), visible: true })),
);

describe("Property 26: India-only surfaces", () => {
  /**
   * Property 26: India-only surfaces.
   *
   * For any registrations state (none, loading, error, non-India only, India
   * active, India inactive), `indiaControlsVisible` is true iff an India
   * registration is active and the query has settled.
   *
   * Validates: Requirements 15.2
   */
  it("shows India's controls iff an India registration is active and the answer is in", () => {
    fc.assert(
      fc.property(state, ({ query, visible }) => {
        expect(indiaControlsVisible(query)).toBe(visible);
      }),
      { numRuns: 500 },
    );
  });
});
