//! AI credits in words and short numbers. Amounts arrive as exact decimal
//! strings; nothing here does arithmetic on them.

import { formatAmount } from "@finops/ui/ai-elements";

import type { AiCreditEntry, AiCreditKind, CopilotModel } from "../../lib/copilot-api";

/** What a person reads when a run is refused for lack of credits. */
export const OUT_OF_CREDITS_TEXT = "You're out of AI credits.";

const isNumber = (value: string | null | undefined): value is string =>
  value != null && value.trim() !== "" && Number.isFinite(Number(value));

/** A balance as a short number: `123.5`, `1.2K`. */
export function shortCredits(value: string): string {
  return isNumber(value) ? formatAmount(value, null, "compact") : value;
}

/** An amount with its sign, for the ledger: `+10`, `-1.25`. */
export function signedCredits(value: string): string {
  if (!isNumber(value)) return value;
  const sign = Number(value) > 0 ? "+" : "";
  return `${sign}${formatAmount(value, null)}`;
}

/** The quiet line under an answer; nothing when the run used none. */
export function creditsCaption(charged: string | null | undefined): string | null {
  if (!isNumber(charged)) return null;
  const used = Math.abs(Number(charged));
  if (used === 0) return null;
  const amount = formatAmount(String(charged).replace(/^-/, ""), null);
  return `${amount} ${used === 1 ? "credit" : "credits"}`;
}

const KIND_WORDS: Record<AiCreditKind, string> = {
  GRANT: "Credits added",
  DEBIT: "Used",
  REFUND: "Refunded",
  ADJUST: "Adjustment",
  SIGNUP: "Welcome credits",
};

/** What a ledger row was for: its own note, else its purpose, else its kind. */
export function ledgerLabel(entry: Pick<AiCreditEntry, "kind" | "memo" | "purpose">): string {
  const memo = entry.memo?.trim();
  if (memo) return memo;
  const purpose = entry.purpose?.replace(/[._]+/g, " ").trim();
  if (purpose) return purpose.charAt(0).toUpperCase() + purpose.slice(1);
  return KIND_WORDS[entry.kind] ?? entry.kind;
}

/** A model's name in the picker, with its price when it is not the standard one:
 * `claude-x · 2×`. */
export function modelOptionLabel(model: Pick<CopilotModel, "model_id" | "credit_multiplier">) {
  const multiplier = model.credit_multiplier;
  if (!isNumber(multiplier)) return model.model_id;
  const factor = Number(multiplier);
  if (factor === 1 || factor <= 0) return model.model_id;
  return `${model.model_id} · ${Number(factor.toFixed(2))}×`;
}
