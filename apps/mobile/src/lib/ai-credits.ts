//! AI credits in words, as the web says them. Amounts are exact decimal text;
//! nothing here does arithmetic on them. Credits are bought on the web: selling
//! them inside the app would need the stores' own purchase systems.

import {
  formatAmount,
  isInsufficientCredits,
  type AiCreditEntry,
  type AiCredits,
} from "@finops/api-client";

import { queryError } from "./ui-hooks";

export const OUT_OF_CREDITS = "You are out of AI credits.";

const positive = (text: string) => !text.startsWith("-") && /[1-9]/.test(text);

/** A run would be refused: the balance is empty and that is enforced. */
export const isOut = (credits: Pick<AiCredits, "balance" | "enforced">) =>
  credits.enforced && !positive(credits.balance.trim());

export const signedCredits = (text: string): string =>
  `${positive(text.trim()) ? "+" : ""}${formatAmount(text, null)}`;

const KIND_WORDS: Record<string, string> = {
  GRANT: "Credits added",
  DEBIT: "Used",
  REFUND: "Refunded",
  ADJUST: "Adjustment",
  SIGNUP: "Welcome credits",
};

/** What a row was for: its own note, else its purpose, else its kind. */
export function creditLabel(
  entry: Pick<AiCreditEntry, "kind" | "memo" | "purpose">,
): string {
  const words =
    entry.memo?.trim() || entry.purpose?.replace(/[._]+/g, " ").trim();
  return words
    ? words.charAt(0).toUpperCase() + words.slice(1)
    : (KIND_WORDS[entry.kind] ?? "Credits");
}

/** Why Copilot did not start, in words. */
export const askError = (error: unknown): string =>
  isInsufficientCredits(error) ? OUT_OF_CREDITS : queryError(error);
