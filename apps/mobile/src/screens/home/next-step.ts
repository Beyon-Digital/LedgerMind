//! What Home says to do now: the first of these that is true, from the reads the
//! app already has. A step waits for the reads it rests on, so it never states a
//! number the server has not given, and one that failed is passed over rather
//! than guessed at.

import type { IconName } from "@finops/icons";

/** A read's answer: what it says, `undefined` until it has said it, or `null`
 * when it could not be read. */
export type Known<T> = T | null | undefined;

export interface NextFacts {
  /** Bank payments nobody has sorted yet. */
  toSort: Known<number>;
  /** What waits in the Inbox under Needs you. */
  needs: Known<number>;
  /** Whether any bank account has money or lines in it. */
  bankStarted: Known<boolean>;
  /** Whether there is any invoice or bill, drafts included. */
  documents: Known<boolean>;
}

export interface NextStep {
  id: "sort" | "needs" | "statement" | "invoice";
  icon: IconName;
  title: string;
  detail?: string;
  action: string;
  route: string;
  /** The server operation it leads to; passed over when the person may not. */
  operation?: string;
}

const things = (count: number, one: string, many: string) =>
  `${count} ${count === 1 ? one : many}`;

/** The step, `null` when there is nothing to do, `undefined` while a read that
 * comes before the answer is still out. */
export function nextStep(
  facts: NextFacts,
  can: (operation: string) => boolean,
): NextStep | null | undefined {
  const { toSort, needs, bankStarted, documents } = facts;
  const order: { fact: Known<unknown>; when: boolean; step: NextStep }[] = [
    {
      fact: toSort,
      when: Boolean(toSort),
      step: {
        id: "sort",
        icon: "bank",
        title: `${things(toSort ?? 0, "payment", "payments")} to sort`,
        detail: "Say what each one was for",
        action: "Sort payments",
        route: "/banking/review",
        operation: "banking.line.categorize",
      },
    },
    {
      fact: needs,
      when: Boolean(needs),
      step: {
        id: "needs",
        icon: "inbox",
        title: `${things(needs ?? 0, "thing needs", "things need")} you`,
        detail: "Waiting for your OK",
        action: "Open Inbox",
        route: "/tasks",
      },
    },
    {
      fact: bankStarted,
      when: bankStarted === false,
      step: {
        id: "statement",
        icon: "upload",
        title: "Add a bank statement",
        detail: "PDF, photo, Excel or CSV",
        action: "Choose a file",
        route: "/banking/import",
        operation: "banking.import.stage",
      },
    },
    {
      fact: documents,
      when: documents === false,
      step: {
        id: "invoice",
        icon: "money-in",
        title: "Send your first invoice",
        action: "Make an invoice",
        route: "/money/invoices/new",
        operation: "commercial.document.draft",
      },
    },
  ];
  for (const { fact, when, step } of order) {
    if (step.operation && !can(step.operation)) continue;
    if (fact === undefined) return undefined;
    if (when) return step;
  }
  return null;
}
