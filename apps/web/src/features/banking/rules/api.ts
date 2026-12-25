//! Bank rules on the wire (`.kiro/specs/bank-rules/`): what a rule is, the lines
//! it would match, and the four commands. Money is text both ways.

import type { CallOptions, JsonRecord, RuleCredit } from "@finops/api-client";

import { workspaceKeys } from "../../../lib/query";
import { read } from "../../suite/api";

export type Direction = "IN" | "OUT";
export type TextOp = "CONTAINS" | "EQUALS" | "STARTS_WITH";
export type RuleStatus = "ACTIVE" | "ARCHIVED";

export interface BankRule {
  rule_id: string;
  name: string;
  status: RuleStatus;
  priority: number;
  direction: Direction;
  text_op: TextOp;
  text_value: string;
  amount_min: string | null;
  amount_max: string | null;
  bank_account_id: string | null;
  bank_account_name: string | null;
  account_id: string;
  account_number: string | null;
  account_name: string | null;
  tax_code: string | null;
  /** What was bought: an item or a code, never both. */
  catalog_item_id?: string | null;
  catalog_item_label?: string | null;
  hsn_sac?: string | null;
  party_id: string | null;
  party_name: string | null;
  memo: string | null;
  auto_apply: boolean;
  /** Switched off for now: it keeps its place and does nothing. */
  paused: boolean;
  row_version: number;
  applied_count: number;
}

/** The rule that would categorise a line, as `review_queue` and the preview
 * name it. */
export interface RuleSuggestion {
  /** Null for a rule being previewed before it is saved. */
  rule_id: string | null;
  name: string;
  row_version: number;
  auto_apply: boolean;
  /** Null in the preview of a rule with no account yet. */
  account_id: string | null;
  tax_code: string | null;
  party_id: string | null;
  memo: string | null;
}

export interface PreviewLine {
  bank_line_id: string;
  bank_account_id: string;
  bank_account_name: string;
  booking_date: string;
  amount: string;
  currency: string;
  direction: Direction;
  description: string | null;
  payee: string | null;
  reference: string | null;
  winner: RuleSuggestion;
}

export interface PreviewPage {
  items: PreviewLine[];
  /** Lines looked at, matching or not. */
  scanned: number;
  next_cursor: string | null;
  /** What becomes of the tax on a line filed by the rule; null when it makes no
   * bill. */
  input_credit?: RuleCredit | null;
}

export const ruleKeys = {
  all: (tenant: string) => [...workspaceKeys.banking(tenant), "rules"] as const,
  list: (tenant: string, status: RuleStatus) => [...ruleKeys.all(tenant), status] as const,
  preview: (tenant: string, ruleId: string | null, candidate: string) =>
    [...ruleKeys.all(tenant), "preview", ruleId ?? "new", candidate] as const,
};

/** Every rule of one status, first to last: the server does not page them. */
export async function listRules(
  status: RuleStatus,
  options: CallOptions = {},
): Promise<BankRule[]> {
  const page = await read<{ items?: BankRule[] }>("banking", "list_rules", { status }, options);
  return page?.items ?? [];
}

/** The lines waiting for review that an unsaved rule would match. `ruleId` is
 * the saved rule it would replace. */
export async function previewRule(
  params: { candidate: string; ruleId: string | null; cursor?: string },
  options: CallOptions = {},
): Promise<PreviewPage> {
  const page = await read<Partial<PreviewPage>>(
    "banking",
    "preview_rules",
    {
      candidate: params.candidate,
      rule_id: params.ruleId ?? undefined,
      cursor: params.cursor,
      limit: 100,
    },
    options,
  );
  return {
    items: page.items ?? [],
    scanned: page.scanned ?? 0,
    next_cursor: page.next_cursor ?? null,
    input_credit: page.input_credit ?? null,
  };
}

export interface ApplyLine {
  bank_line_id: string;
  rule: Pick<RuleSuggestion, "rule_id" | "row_version">;
}

/** `banking.rule.apply`: at most 100 lines, each by the rule the person saw. */
export const applyPayload = (bookId: string, lines: readonly ApplyLine[]): JsonRecord => ({
  book_id: bookId,
  lines: lines.map(({ bank_line_id, rule }) => ({
    bank_line_id,
    rule_id: rule.rule_id,
    expected_rule_version: rule.row_version,
  })),
});
