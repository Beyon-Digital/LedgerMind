import { nextStep, type NextFacts } from "../src/screens/home/next-step";

const yes = () => true;
const facts = (over: Partial<NextFacts> = {}): NextFacts => ({
  toSort: 0,
  needs: 0,
  bankStarted: true,
  documents: true,
  ...over,
});
const id = (over: Partial<NextFacts>, can: (op: string) => boolean = yes) =>
  nextStep(facts(over), can)?.id;

describe("the next step on Home", () => {
  it("goes in order: sort, decide, statement, invoice, nothing", () => {
    const all = { toSort: 42, needs: 3, bankStarted: false, documents: false };
    expect(id(all)).toBe("sort");
    expect(id({ ...all, toSort: 0 })).toBe("needs");
    expect(id({ ...all, toSort: 0, needs: 0 })).toBe("statement");
    expect(id({ documents: false })).toBe("invoice");
    expect(nextStep(facts(), yes)).toBeNull();
  });

  it("says the count in plain words and opens where it is done", () => {
    expect(nextStep(facts({ toSort: 42 }), yes)).toMatchObject({
      title: "42 payments to sort",
      route: "/banking/review",
    });
    expect(nextStep(facts({ toSort: 1 }), yes)?.title).toBe(
      "1 payment to sort",
    );
    expect(nextStep(facts({ needs: 1 }), yes)).toMatchObject({
      title: "1 thing needs you",
      route: "/tasks",
    });
    expect(nextStep(facts({ bankStarted: false }), yes)).toMatchObject({
      title: "Add a bank statement",
      detail: "PDF, photo, Excel or CSV",
      route: "/banking/import",
    });
    expect(nextStep(facts({ documents: false }), yes)).toMatchObject({
      title: "Send your first invoice",
      route: "/money/invoices/new",
    });
  });

  it("waits for a read that comes before the answer, and not for one after it", () => {
    expect(nextStep(facts({ toSort: undefined, needs: 3 }), yes)).toBe(
      undefined,
    );
    expect(id({ toSort: 2, needs: undefined, documents: undefined })).toBe(
      "sort",
    );
  });

  it("passes over what could not be read, and what the role may not do", () => {
    const failed = { toSort: null, bankStarted: null };
    expect(id({ ...failed, needs: 2 })).toBe("needs");
    expect(nextStep(facts({ ...failed, documents: null }), yes)).toBeNull();
    const noBank = (op: string) => !op.startsWith("banking.");
    expect(
      id({ toSort: 9, bankStarted: false, documents: false }, noBank),
    ).toBe("invoice");
  });
});
