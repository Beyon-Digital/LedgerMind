//! The words of the Autonomy section (AI-first surface, requirements 5.1 to
//! 5.5): who changed it and when, what a preset change will start and stop, the
//! cap a person typed, and what a refused change means. Pure, so each state is
//! tested without a screen. A cap is text from the keyboard to the server: it is
//! checked and made canonical with string operations only, never parsed to a
//! number.

import type { Autonomy, AutonomyPreset } from "./autonomy";
import { formatAmount, relativeWords } from "./surface-words";

/** A cap has at most 24 whole digits (the column holds under 10^24) and at most
 * four decimals. */
const CAP = /^(\d{1,24})(?:\.(\d{1,4}))?$/;

/** The cap as the server will store it: whole part without leading zeros, then
 * exactly four decimals ("5000" is "5000.0000"). `null` when the text is not a
 * positive amount of at most four decimals. */
export function canonicalCap(text: string): string | null {
  const match = CAP.exec(text.trim());
  if (!match) return null;
  const whole = (match[1] as string).replace(/^0+(?=\d)/, "");
  const fraction = (match[2] ?? "").padEnd(4, "0");
  if (!/[1-9]/.test(whole + fraction)) return null;
  return `${whole}.${fraction}`;
}

/** What is wrong with the cap a person typed, or `null` when it is fine or still
 * empty (an empty field is not an error until they try to save). */
export function capError(text: string, currency: string): string | null {
  const trimmed = text.trim();
  if (!trimmed) return null;
  if (canonicalCap(trimmed) !== null) return null;
  if (/^-/.test(trimmed) || /^[0.]+$/.test(trimmed)) {
    return `Enter an amount above zero, in ${currency}.`;
  }
  if (/^\d+\.\d{5,}$/.test(trimmed)) {
    return "Use at most four digits after the decimal point.";
  }
  if (/^\d{25,}/.test(trimmed)) return "That amount is too large.";
  return `Enter digits only, like 5000 or 5000.50, in ${currency}.`;
}

/** A workspace that once had a policy set and has none active. The server
 * reads it as "custom" with no set and no rules, and Copilot's changes are
 * refused until a preset is chosen: it is not a custom rule set, and it is not
 * the starting setting. */
export function hasNoActivePolicy(
  autonomy: Pick<Autonomy, "preset" | "policy_set_id">,
): boolean {
  return autonomy.preset === "custom" && autonomy.policy_set_id === null;
}

/** Who changed the setting last and when, in one line; `null` when no policy is
 * active, as there is then nothing that was changed. */
export function changedLine(
  autonomy: Pick<
    Autonomy,
    "preset" | "policy_set_id" | "changed_by_name" | "changed_at"
  >,
): string | null {
  if (hasNoActivePolicy(autonomy)) return null;
  const when = relativeWords(autonomy.changed_at);
  if (!autonomy.changed_at)
    return "This is the starting setting. Nobody has changed it.";
  const who = autonomy.changed_by_name?.trim();
  if (who) return `Last changed by ${who}${when ? `, ${when}` : ""}.`;
  return `Set up automatically${when ? `, ${when}` : ""}.`;
}

export interface PresetChoice {
  preset: "review_everything" | "routine_on_its_own";
  /** The cap as typed; used only for "routine_on_its_own". */
  cap: string;
}

/** What the Save confirmation tells a person before anything changes: what will
 * start happening on its own and what will not. `cap` is the canonical cap. */
export function confirmWords(
  choice: PresetChoice["preset"],
  cap: string | null,
  currency: string,
  replacesCustom: boolean,
): { title: string; willStart: string; willNot: string; note: string | null } {
  const note = replacesCustom
    ? "This replaces the custom rules now in place."
    : null;
  if (choice === "routine_on_its_own") {
    const amount = formatAmount(cap, currency);
    return {
      title: "Let Copilot do routine work on its own?",
      willStart: `From now on, Copilot posts journals up to ${amount} on its own when they are dated in an open period. No one approves them first. You can undo each one from Done for you. Journals dated outside an open period are refused.`,
      willNot:
        "Everything else still waits for a person: journals over the cap, bills, invoices and every other change. Paying and filing always need a person, and Copilot can never change these settings.",
      note,
    };
  }
  return {
    title: "Review everything Copilot proposes?",
    willStart:
      "From now on, every change Copilot proposes waits for a person to approve it. Nothing is done on its own.",
    willNot:
      "Changes Copilot already made are not touched, and you can still undo them from Done for you. Changes already waiting for a decision keep waiting.",
    note,
  };
}

export interface PresetRefusal {
  words: string;
  /** Someone else changed the setting first, or the revision was not sent: the
   * section shows what is in force now and asks the person to choose again. */
  stale: boolean;
}

/** A refused change in words. `reason` is what the server said (a receipt's
 * reason or the reason of an HTTP error); the words never show a code. */
export function applyRefusal(
  reason: string,
  baseCurrency: string,
): PresetRefusal {
  switch (reason) {
    case "stale_policy_revision":
    case "policy_revision_required":
      return {
        words:
          "Someone else changed these settings while you were looking. Nothing was changed. The settings now show what is in force; choose again if you still want to change it.",
        stale: true,
      };
    case "cap_invalid":
    case "cap_required":
      return {
        words: `Enter digits only, like 5000 or 5000.50, in ${baseCurrency}.`,
        stale: false,
      };
    case "cap_not_positive":
      return {
        words: `Enter an amount above zero, in ${baseCurrency}.`,
        stale: false,
      };
    case "cap_too_precise":
      return {
        words: "Use at most four digits after the decimal point.",
        stale: false,
      };
    case "cap_too_large":
      return { words: "That amount is too large.", stale: false };
    case "currency_not_base":
    case "currency_invalid":
    case "currency_required":
      return {
        words: `The cap has to be in ${baseCurrency}, the workspace currency.`,
        stale: false,
      };
  }
  if (/^(capability|scope):|forbidden|permission|policy:manage/i.test(reason)) {
    return {
      words:
        "You don’t have permission to change this. Ask a workspace owner to change it or to change your access. Nothing was changed.",
      stale: false,
    };
  }
  return {
    words: "The change did not go through. Nothing was changed.",
    stale: false,
  };
}

/** The sentence under "Act" and above the modes, by what the workspace lets
 * Copilot do on its own. `null` autonomy (still loading, or unreadable) says only
 * where the answer lives. */
export function actCopy(autonomy: Autonomy | null | undefined): {
  intro: string;
  act: string;
} {
  const reads = "Ask and Analyze only read.";
  if (!autonomy) {
    return {
      intro: `${reads} Act stages a proposal. What can run without a person is set under Autonomy.`,
      act: "Stages a proposal. What can run without a person is set under Autonomy.",
    };
  }
  const preset: AutonomyPreset = autonomy.preset;
  if (preset === "routine_on_its_own" && autonomy.cap) {
    const amount = formatAmount(autonomy.cap, autonomy.currency);
    return {
      intro: `${reads} Act stages a proposal. Under Routine on its own, journals up to ${amount} dated in an open period post on their own; everything else waits for your approval, and the backend records who approved it.`,
      act: `Stages a proposal. Journals up to ${amount} in an open period post on their own; everything else waits for your approval.`,
    };
  }
  if (hasNoActivePolicy(autonomy)) {
    return {
      intro: `${reads} Act stages a proposal. No policy is active, so nothing Copilot proposes goes ahead until a preset is chosen under Autonomy.`,
      act: "Stages a proposal. No policy is active, so it is refused until a preset is chosen under Autonomy.",
    };
  }
  if (preset === "custom") {
    return {
      intro: `${reads} Act stages a proposal. Which changes run on their own is set by this workspace’s custom rules, listed under Autonomy. Paying and filing always need a person.`,
      act: "Stages a proposal. Your custom rules, listed under Autonomy, decide what runs on its own.",
    };
  }
  return {
    intro: `${reads} Act stages a proposal — it is never executed without your approval, and the backend records who approved it.`,
    act: "Stages a proposal you review first — nothing posts until you approve.",
  };
}
