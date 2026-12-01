//! Where a new chat can start. Which ones show, and in what order, follows what
//! the loaded data says and which ones this person tends to choose.

import {
  BadgePercent,
  CalendarClock,
  ChartPie,
  FileText,
  HandCoins,
  Landmark,
  ListChecks,
  Sparkles,
  type LucideIcon,
} from "lucide-react";

import { habitScore, SHOW_AT } from "../../lib/adaptive/rank";
import type { Facts, Visit } from "../../lib/adaptive/store";
import type { RunMode } from "../../lib/copilot-api";

export interface Prompt {
  id: string;
  title: string;
  icon: LucideIcon;
  mode: RunMode;
  prompt: string;
  /** How much it matters now; `SHOW_AT` or more is shown. */
  signal: (facts: Facts) => number;
}

/** What choosing a prompt is remembered as. */
export const promptTarget = (id: string): string => `prompt:${id}`;

export const PROMPTS: Prompt[] = [
  {
    id: "attention",
    title: "What needs attention?",
    icon: ListChecks,
    mode: "ask",
    prompt: "What needs my attention today? Show the records and the next step.",
    signal: (f) => (f.needsYou ? 4 : SHOW_AT),
  },
  {
    id: "start",
    title: "Set up my books",
    icon: Sparkles,
    mode: "ask",
    prompt: "Help me set up my books. Check what is missing and give me the first step.",
    signal: (f) => (f.postings === 0 ? 3 : 0),
  },
  {
    id: "owed",
    title: "Who owes me money?",
    icon: HandCoins,
    mode: "analyze",
    prompt: "Who owes me money right now? Show overdue invoices and their source records.",
    signal: (f) => (f.overdueReceivables ? 3.5 : f.receivables === 0 ? 0 : SHOW_AT),
  },
  {
    id: "bills",
    title: "What bills are due?",
    icon: CalendarClock,
    mode: "analyze",
    prompt: "Which bills are due soon? Show each one with its due date and source record.",
    signal: (f) => (f.billsDue ? 3.2 : 0),
  },
  {
    id: "bank",
    title: "Match my bank transactions",
    icon: Landmark,
    mode: "ask",
    prompt: "Help me match my bank transactions. Show what is still unmatched.",
    signal: (f) => (f.expectedStatements ? 3 : 0),
  },
  {
    id: "invoice",
    title: "Draft an invoice",
    icon: FileText,
    mode: "act",
    prompt: "Draft a new invoice. Ask me for the customer and the lines.",
    signal: (f) => (f.customers ? SHOW_AT : 0),
  },
  {
    id: "spending",
    title: "Understand my spending",
    icon: ChartPie,
    mode: "analyze",
    prompt: "Help me understand my spending this month, using my bills and expense records.",
    signal: (f) => (f.postings === 0 ? 0 : SHOW_AT),
  },
  {
    id: "tax",
    title: "Get ready for tax",
    icon: BadgePercent,
    mode: "ask",
    prompt:
      "Help me prepare for tax. Check my configured country and tax profile, identify missing information, and show the records I need to review.",
    signal: () => SHOW_AT,
  },
];

export function rankPrompts(facts: Facts, visits: Visit[], now: number): Prompt[] {
  return PROMPTS.map((prompt) => ({
    prompt,
    score: prompt.signal(facts) + habitScore(visits, promptTarget(prompt.id), "/app/ask", now),
  }))
    .filter((item) => item.score >= SHOW_AT)
    .sort((a, b) => b.score - a.score)
    .map((item) => item.prompt);
}
