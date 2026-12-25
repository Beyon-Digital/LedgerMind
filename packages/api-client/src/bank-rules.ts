//! Switching a bank rule off and on (spec `.kiro/specs/bank-rules/` 3.6). A rule
//! that is off keeps its place, name and content, and suggests and posts
//! nothing. The rule as returned, and every rule in `banking/list_rules`, has
//! `paused`.

import { financeV2Api } from "./finance-v2";
import type { UuidString } from "./finance-v2.generated";
import type { CallOptions } from "./http";
import { recordedResult } from "./receipt";

export interface PausableBankRule {
  rule_id: UuidString;
  name: string;
  status: "ACTIVE" | "ARCHIVED";
  paused: boolean;
  priority: number;
  auto_apply: boolean;
  /** Whom a rule set to auto-apply posts as: whoever last saved it that way or
   * switched it on again. */
  auto_apply_set_by_id: UuidString | null;
  row_version: number;
}

/** `banking.rule.set_paused`. Switching on a rule set to auto-apply needs the
 * right to turn auto-apply on, and makes this person the one it posts as. */
export async function setBankRulePaused(
  input: { rule_id: UuidString; expected_version: number; paused: boolean },
  key: string,
  options: CallOptions = {},
): Promise<PausableBankRule> {
  const done = await financeV2Api.commandWithRecovery(
    "banking.rule.set_paused",
    { ...input },
    key,
    options,
  );
  return recordedResult<PausableBankRule>(done);
}
