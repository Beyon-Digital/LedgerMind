/**
 * Tenant-scoped query cache (the approved "REST query cache + frozen GraphQL
 * client" architecture — NOT Relay).
 *
 * Every tenant-scoped key starts `["lm", tenantId, ...]`, so a workspace
 * switch can never let tenant-A records satisfy a tenant-B query. The
 * hierarchy is deliberate:
 *
 *   ["lm", t, "accounts"]            chart list
 *   ["lm", t, "accounts", num]       one account
 *   ["lm", t, "accounts", num, "ledger"]  its keyset pages
 *
 * so `invalidateQueries(["lm", t, "accounts"])` hits all three while leaving
 * media, tax, settings, and unrelated routes untouched.
 */

import { haptic, toast } from "@finops/ui-native";
import { MutationCache, QueryClient } from "@tanstack/react-query";
import { setBusinessZoneSource } from "@finops/api-client";

import { activeTenantId, onWorkspaceChange } from "./workspace";

const tenant = (): string => activeTenantId() ?? "default";

export const workspaceKeys = {
  /** Root of every tenant-scoped entry — wiped on workspace switch/sign-out. */
  all: () => ["lm"] as const,
  /** Root of session-scoped entries — wiped ONLY on sign-out. */
  sessionAll: () => ["session"] as const,
  /** Membership list — session-scoped: survives workspace switches (the
   * same login's tenants don't change), cleared on sign-out so membership
   * never leaks across authentication sessions. */
  tenants: () => [...workspaceKeys.sessionAll(), "tenants"] as const,
  tenant: (t: string = tenant()) => ["lm", t] as const,
  /** The entity's active primary book — resolved via
   * `context/active_primary_book`; every book-scoped v2 read keys on it so a
   * book switch can never serve another book's rows. */
  financeBook: (t: string = tenant()) =>
    [...workspaceKeys.tenant(t), "finance-book"] as const,
  overview: (t: string = tenant()) =>
    [...workspaceKeys.tenant(t), "overview"] as const,
  /** Root of every book-scoped finance entry — invalidated wholesale on
   * ledger writes (the v2 surface has no finer signal). */
  books: (t: string = tenant()) =>
    [...workspaceKeys.tenant(t), "books"] as const,
  accounts: (t: string = tenant(), bookId?: string) =>
    bookId
      ? ([...workspaceKeys.books(t), bookId, "accounts"] as const)
      : ([...workspaceKeys.tenant(t), "accounts"] as const),
  account: (number: string, t: string = tenant(), bookId?: string) =>
    bookId
      ? ([...workspaceKeys.accounts(t, bookId), number] as const)
      : ([...workspaceKeys.accounts(t), number] as const),
  accountLedger: (number: string, t: string = tenant(), bookId?: string) =>
    [...workspaceKeys.account(number, t, bookId), "ledger"] as const,
  ledger: (t: string = tenant()) =>
    [...workspaceKeys.tenant(t), "ledger"] as const,
  reports: (t: string = tenant()) =>
    [...workspaceKeys.tenant(t), "reports"] as const,
  trialBalance: (t: string = tenant()) =>
    [...workspaceKeys.reports(t), "trial-balance"] as const,
  incomeStatement: (t: string = tenant()) =>
    [...workspaceKeys.reports(t), "income-statement"] as const,
  balanceSheet: (t: string = tenant()) =>
    [...workspaceKeys.reports(t), "balance-sheet"] as const,
  contacts: (t: string = tenant()) =>
    [...workspaceKeys.tenant(t), "contacts"] as const,
  /** UX v2 money-in lane — receivables/documents/settlements + the customer
   * pick-list (v2 `list_contacts`, not the v1 contacts page). */
  moneyIn: (t: string = tenant()) =>
    [...workspaceKeys.tenant(t), "money-in"] as const,
  moneyIncoming: (bookId: string | null, t: string = tenant()) =>
    [...workspaceKeys.moneyIn(t), "incoming", bookId ?? "none"] as const,
  moneyDocument: (headerId: string, t: string = tenant()) =>
    [...workspaceKeys.moneyIn(t), "document", headerId] as const,
  moneyOpenItems: (partyId: string | null, t: string = tenant()) =>
    [...workspaceKeys.moneyIn(t), "open-items", partyId ?? "all"] as const,
  moneyOpenItem: (openItemId: string, t: string = tenant()) =>
    [...workspaceKeys.moneyIn(t), "open-item", openItemId] as const,
  moneySettlement: (settlementId: string, t: string = tenant()) =>
    [...workspaceKeys.moneyIn(t), "settlement", settlementId] as const,
  moneyCustomers: (t: string = tenant()) =>
    [...workspaceKeys.moneyIn(t), "customers"] as const,
  entityProfile: (t: string = tenant()) =>
    [...workspaceKeys.tenant(t), "entity-profile"] as const,
  media: (t: string = tenant()) =>
    [...workspaceKeys.tenant(t), "media"] as const,
  mediaStats: (t: string = tenant()) =>
    [...workspaceKeys.media(t), "stats"] as const,
  tax: (t: string = tenant()) => [...workspaceKeys.tenant(t), "tax"] as const,
  taxCodes: (t: string = tenant()) =>
    [...workspaceKeys.tax(t), "codes"] as const,
  taxPacks: (t: string = tenant()) =>
    [...workspaceKeys.tax(t), "packs"] as const,
  taxRegistrations: (t: string = tenant()) =>
    [...workspaceKeys.tax(t), "registrations"] as const,
  suggestions: (t: string = tenant()) =>
    [...workspaceKeys.tenant(t), "suggestions"] as const,
  automations: (t: string = tenant()) =>
    [...workspaceKeys.tenant(t), "automations"] as const,
  /** The Tasks tab badge: unseen Needs-you count and the newest items. */
  inboxState: (t: string = tenant()) =>
    [...workspaceKeys.tenant(t), "inbox-state"] as const,
  /** Root of Needs you: Home's first rows and Tasks' pages. One invalidation
   * after a decision refreshes both. */
  needsYou: (t: string = tenant()) =>
    [...workspaceKeys.tenant(t), "needs-you"] as const,
  needsYouHome: (t: string = tenant()) =>
    [...workspaceKeys.needsYou(t), "home"] as const,
  needsYouPages: (t: string = tenant()) =>
    [...workspaceKeys.needsYou(t), "pages"] as const,
  /** What the policy let Copilot do on its own in the last 30 days. */
  doneForYou: (t: string = tenant()) =>
    [...workspaceKeys.tenant(t), "done-for-you"] as const,
  /** Dated things ahead: dues, expiries, period end, expected documents. */
  comingUp: (t: string = tenant()) =>
    [...workspaceKeys.tenant(t), "coming-up"] as const,
  /** What the workspace policy lets Copilot do on its own, in words. */
  autonomy: (t: string = tenant()) =>
    [...workspaceKeys.tenant(t), "autonomy"] as const,
  /** The AI activity log: every page of every filter. */
  aiActivity: (t: string = tenant()) =>
    [...workspaceKeys.tenant(t), "ai-activity"] as const,
  copilotConversations: (t: string = tenant()) =>
    [...workspaceKeys.tenant(t), "copilot", "conversations"] as const,
  copilotConversation: (conversationId: string, t: string = tenant()) =>
    [...workspaceKeys.copilotConversations(t), conversationId] as const,
  copilotRun: (runId: string, t: string = tenant()) =>
    [...workspaceKeys.tenant(t), "copilot", "runs", runId] as const,
  copilotCredits: (t: string = tenant()) =>
    [...workspaceKeys.tenant(t), "copilot", "credits"] as const,
  copilotCatalogs: (t: string = tenant()) =>
    [...workspaceKeys.tenant(t), "copilot", "catalogs"] as const,
  /** Payments + approvals — book-scoped where the wire needs a book; the
   * `books` root means ledger writes invalidate them wholesale. */
  payments: (t: string = tenant()) =>
    [...workspaceKeys.books(t), "payments"] as const,
  paymentIntent: (intentId: string, t: string = tenant()) =>
    [...workspaceKeys.payments(t), "intent", intentId] as const,
  paymentRecord: (paymentId: string, t: string = tenant()) =>
    [...workspaceKeys.payments(t), "record", paymentId] as const,
  approvals: (state: string, t: string = tenant()) =>
    [...workspaceKeys.tenant(t), "approvals", state] as const,
  approval: (approvalId: string, t: string = tenant()) =>
    [...workspaceKeys.tenant(t), "approvals", "id", approvalId] as const,
  /** Bank recon — session-scoped reads for the bank-match lane. */
  banking: (t: string = tenant()) =>
    [...workspaceKeys.tenant(t), "banking"] as const,
  reconSession: (sessionId: string, t: string = tenant()) =>
    [...workspaceKeys.banking(t), "recon-session", sessionId] as const,
  reconLines: (sessionId: string, t: string = tenant()) =>
    [...workspaceKeys.reconSession(sessionId, t), "lines"] as const,
  reconMatches: (
    sessionId: string,
    state: string | null,
    t: string = tenant(),
  ) =>
    [
      ...workspaceKeys.reconSession(sessionId, t),
      "matches",
      state ?? "open",
    ] as const,
  reconMatch: (matchId: string, t: string = tenant()) =>
    [...workspaceKeys.banking(t), "recon-match", matchId] as const,
  bankLine: (bankLineId: string, t: string = tenant()) =>
    [...workspaceKeys.banking(t), "bank-line", bankLineId] as const,
  /** Shared by banking/payments/treasury — book-scoped so a switch or
   * a fresh link refetches everywhere, not just on one screen. */
  cashAccounts: (t: string = tenant(), bookId: string | null = null) =>
    [...workspaceKeys.tenant(t), "treasury-accounts", bookId] as const,
  /** Workspace preferences (`GET /api/v1/preferences`) — tenant-scoped. */
  preferences: (t: string = tenant()) =>
    [...workspaceKeys.tenant(t), "preferences"] as const,
  /** Resolved capability scope for settings/access. */
  capabilities: (t: string = tenant()) =>
    [...workspaceKeys.tenant(t), "capabilities"] as const,
  /** Month-end close — book-scoped definitions/periods plus run state. */
  close: (t: string = tenant()) =>
    [...workspaceKeys.tenant(t), "close"] as const,
  closeDefinitions: (bookId: string, t: string = tenant()) =>
    [...workspaceKeys.close(t), bookId, "definitions"] as const,
  closePeriods: (bookId: string, t: string = tenant()) =>
    [...workspaceKeys.close(t), bookId, "periods"] as const,
  closeChecks: (definitionId: string, version: number, t: string = tenant()) =>
    [...workspaceKeys.close(t), "checks", definitionId, version] as const,
};

/** Domain stale times — per-domain policy, not one global magic value. */
export const stale = {
  /** Workspace membership/config — long. */
  tenants: 5 * 60_000,
  /** Chart of accounts — moderate. */
  accounts: 60_000,
  /** Overview/balances — short. */
  overview: 15_000,
  /** Reports — moderate. */
  reports: 60_000,
  /** Vault listings — moderate. */
  media: 60_000,
  /** Tax pack catalog — long; registrations/codes — moderate. */
  taxPacks: 5 * 60_000,
  tax: 60_000,
  /** Inbox/automation feeds — short-ish. */
  feed: 30_000,
  /** Active copilot run metadata — effectively live. */
  copilotRun: 0,
  /** Model/capability catalog — moderate/long. */
  copilotCatalog: 5 * 60_000,
} as const;

declare module "@tanstack/react-query" {
  interface Register {
    mutationMeta: {
      /** A short sentence confirmed with a toast and a success haptic when the
       * mutation succeeds (ADR-0013). Sentence case, no exclamation mark. */
      success?: string;
    };
  }
}

/** A command that came back refused or still pending is not a success to
 * announce: the screen shows the refusal inline instead. */
export function isUnsettledReceipt(data: unknown): boolean {
  if (!data || typeof data !== "object") return false;
  const receipt = (data as { receipt?: { state?: unknown } | null }).receipt;
  return !!receipt && receipt.state !== "SUCCEEDED";
}

export function createAppQueryClient(): QueryClient {
  const client = new QueryClient({
    mutationCache: new MutationCache({
      onSuccess: (data, _variables, _context, mutation) => {
        const message = mutation.meta?.success;
        if (!message || isUnsettledReceipt(data)) return;
        haptic.success();
        toast.success(message);
      },
    }),
    defaultOptions: {
      queries: {
        staleTime: 30_000,
        retry: 1,
        refetchOnWindowFocus: false,
      },
    },
  });
  // Dates default to the open workspace's day, by the zone its profile names.
  setBusinessZoneSource(
    () =>
      client.getQueryData<{ accounting_timezone?: string } | null>(
        workspaceKeys.entityProfile(),
      )?.accounting_timezone,
  );
  return client;
}

/**
 * Workspace isolation: any workspace change (switch OR sign-out — both fire
 * the listener) cancels in-flight queries and removes every cached tenant
 * entry under `["lm"]`. Sign-out additionally removes `["session"]` entries
 * (membership) so a new login can't read another session's tenant list.
 * Key identity is the primary separation; this wipe is the explicit
 * "expire tenant-A data from the active client" step — multi-workspace
 * caches are NOT retained.
 */
export function bindWorkspaceCache(client: QueryClient): () => void {
  return onWorkspaceChange(({ switched, sessionEnded }) => {
    // First-ever resolve fires with switched=false — nothing to wipe, and
    // cancelling here would kill the tenants fetch that triggered it.
    if (!switched && !sessionEnded) return;
    // A switch cancels the tenant's queries only. The membership list is
    // session-scoped and may be the very fetch that found the switch (a
    // restored choice that is no longer a membership): it must land.
    void client.cancelQueries(
      sessionEnded ? undefined : { queryKey: workspaceKeys.all() },
    );
    if (sessionEnded) {
      client.clear();
      toast.clear();
      return;
    }
    client.removeQueries({ queryKey: workspaceKeys.all() });
  });
}

/** A workspace was just made: the list read before it no longer counts. Call
 * before selecting it, or the old list would take the choice away again. */
export function forgetWorkspaceList(client: QueryClient): void {
  const queryKey = workspaceKeys.tenants();
  client.removeQueries({ queryKey, type: "inactive" });
  void client.invalidateQueries({ queryKey });
}

/** Entries a journal/account write can actually affect — never a global storm. */
export async function invalidateLedgerWrites(
  client: QueryClient,
  t: string,
): Promise<void> {
  await Promise.all([
    client.invalidateQueries({ queryKey: workspaceKeys.overview(t) }),
    client.invalidateQueries({ queryKey: workspaceKeys.accounts(t) }),
    // Book-scoped v2 entries (accounts/detail/lines) live under ["books"].
    client.invalidateQueries({ queryKey: workspaceKeys.books(t) }),
    client.invalidateQueries({ queryKey: workspaceKeys.ledger(t) }),
    client.invalidateQueries({ queryKey: workspaceKeys.reports(t) }),
    client.invalidateQueries({ queryKey: workspaceKeys.suggestions(t) }),
  ]);
}

/** Entries a commercial/receivable write can affect — invoice/receipt
 * commands move open items, snapshots, aging, and book balances. */
export async function invalidateMoneyInWrites(
  client: QueryClient,
  t: string,
): Promise<void> {
  await Promise.all([
    client.invalidateQueries({ queryKey: workspaceKeys.moneyIn(t) }),
    client.invalidateQueries({ queryKey: workspaceKeys.overview(t) }),
    client.invalidateQueries({ queryKey: workspaceKeys.accounts(t) }),
    client.invalidateQueries({ queryKey: workspaceKeys.books(t) }),
    client.invalidateQueries({ queryKey: workspaceKeys.reports(t) }),
  ]);
}

export async function invalidateMediaWrites(
  client: QueryClient,
  t: string,
): Promise<void> {
  await client.invalidateQueries({ queryKey: workspaceKeys.media(t) });
}

export async function invalidateTaxWrites(
  client: QueryClient,
  t: string,
): Promise<void> {
  await Promise.all([
    client.invalidateQueries({ queryKey: workspaceKeys.tax(t) }),
    client.invalidateQueries({ queryKey: workspaceKeys.reports(t) }),
    // Registration enable/upgrade also creates role accounts in the chart
    // (ensure_role_accounts) — account views and overview can't stay stale.
    client.invalidateQueries({ queryKey: workspaceKeys.accounts(t) }),
    client.invalidateQueries({ queryKey: workspaceKeys.overview(t) }),
  ]);
}
