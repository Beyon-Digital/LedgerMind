import { describe, expect, it } from "vitest";

import { describeProposal, postingProblem, type BookNames } from "./proposalWords";

const names: BookNames = {
  accounts: new Map([
    ["1000", "Cash"],
    ["2300", "GST payable"],
  ]),
  currency: "INR",
};
const lines = (view: ReturnType<typeof describeProposal>) =>
  view?.accounts?.kind === "touched" ? view.accounts.lines : [];

describe("a proposal in words", () => {
  it("sums amounts exactly and reads arguments stored as text", () => {
    const view = describeProposal(
      "submit_journal_entry",
      JSON.stringify({
        lines: [
          { account_number: "1000", debit_amount: "0.1" },
          { account_number: "1000", debit_amount: "0.2" },
          { account_number: "2300", credit_amount: "0.3000" },
        ],
      }),
      names,
    );
    expect(view?.headline).toBe("Post a journal of 0.3000 INR");
    expect(view?.accounts).toMatchObject({ total_debit: "0.3000", total_credit: "0.3000" });
  });

  it.each(["1.00001", "-5", "1,000", "abc", 12])(
    "describes nothing rather than show an amount unfaithfully: %s",
    (bad) => {
      expect(
        describeProposal(
          "submit_journal_entry",
          { lines: [{ account_number: "1000", debit_amount: bad }] },
          names,
        ),
      ).toBeNull();
    },
  );

  it("shows a taxed journal's lines with their codes, marked as before tax", () => {
    const view = describeProposal(
      "post_taxed_entry",
      { lines: [{ account_number: "1000", amount: "100", side: "debit", tax_code: "GST18" }] },
      names,
    );
    expect(view?.headline).toBe("Post a taxed journal of 100.0000 INR before tax");
    expect(lines(view)[0]).toMatchObject({ name: "Cash · GST18", debit: "100.0000" });
  });

  it("does not claim an account is missing when the chart could not be read", () => {
    const view = describeProposal(
      "submit_journal_entry",
      { lines: [{ account_number: "1000", debit_amount: "1" }] },
      { ...names, accounts: null },
    );
    expect(lines(view)[0]?.name).toBe("(name unavailable)");
  });

  it("says why a journal cannot post: no date, or accounts the chart lacks", () => {
    const dated = { value_date: "2026-11-30" };
    const lines = [{ account_number: "2200" }, { account_number: "2400" }];
    expect(postingProblem("submit_journal_entry", { ...dated, lines }, names)).toBe(
      "This can’t post yet: accounts 2200 and 2400 are not in your chart.",
    );
    expect(postingProblem("submit_journal_entry", { lines: [lines[0]] }, names)).toBe(
      "This can’t post yet: it has no date, and account 2200 is not in your chart.",
    );
    // An unread chart says nothing about accounts.
    const unread = { ...names, accounts: null };
    expect(postingProblem("submit_journal_entry", { ...dated, lines }, unread)).toBeNull();
    expect(postingProblem("delete_media", { lines }, names)).toBeNull();
  });

  it("names tax codes and files, and says nothing about writes it does not know", () => {
    expect(
      describeProposal(
        "create_tax_code",
        {
          code: "GST18",
          name: "GST 18%",
          jurisdiction: "IN",
          inclusive: false,
          components: [{ name: "IGST", rate: "18", account_number: "2300" }],
        },
        names,
      ),
    ).toMatchObject({
      headline: "Create tax code GST18: GST 18%",
      changes: [{ subject: "IGST", field: "2300 GST payable", after: "18%" }],
    });
    expect(describeProposal("deactivate_tax_code", { code: "GST5" }, names)?.headline).toBe(
      "Turn off tax code GST5",
    );
    expect(describeProposal("delete_media", { id: "x" }, names)).toBeNull();
    expect(
      describeProposal("delete_media", { id: "x" }, { ...names, fileName: "bill.pdf" })?.headline,
    ).toBe("Delete the file “bill.pdf”");
    expect(describeProposal("something_else", {}, names)).toBeNull();
  });
});
