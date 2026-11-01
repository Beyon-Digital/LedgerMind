import { useQuery } from "@tanstack/react-query";
import { rollupJournalLines } from "@finops/api-client";
import {
  Badge,
  Button,
  EmptyState,
  Icon,
  IconButton,
  Illustration,
  MoneyText,
  Notice,
  Skeleton,
} from "@finops/ui";
import type { IconName } from "@finops/icons";
import { ErrorState } from "../common/States";
import { ExactAmount } from "../common/ExactAmount";
import { getEntityProfile } from "../../lib/preferences";
import { accountingApi } from "../../lib/accounting-api";
import { stale, workspaceKeys } from "../../lib/query";
import { Link, navigate } from "../../lib/router";
import { displayMoney } from "../../lib/finance";
import { shortDate, todayLabel } from "../../lib/ui-hooks";

const ACTIONS: Array<{ title: string; detail: string; icon: IconName; href: string }> = [
  {
    title: "Create an invoice",
    detail: "Put your next sale in motion",
    icon: "receipt",
    href: "/app/money/invoices/new",
  },
  {
    title: "Record money received",
    detail: "Keep receipts connected to sales",
    icon: "money",
    href: "/app/money/receipts/new",
  },
  {
    title: "Add a document",
    detail: "Bring a bill or receipt into your books",
    icon: "upload",
    href: "/app/money/documents/new",
  },
];

/** Exact, server-computed amounts. No invented trend or client-side float totals. */
export function HomePage(): React.JSX.Element {
  const overview = useQuery({
    queryKey: workspaceKeys.overview(),
    staleTime: stale.overview,
    queryFn: ({ signal }) => accountingApi.overview({ signal }),
  });
  const suggestions = useQuery({
    queryKey: workspaceKeys.suggestions(),
    staleTime: stale.feed,
    queryFn: ({ signal }) => accountingApi.pendingSuggestions(8, { signal }),
  });
  const profile = useQuery({
    queryKey: workspaceKeys.entityProfile(),
    staleTime: stale.tenants,
    queryFn: ({ signal }) => getEntityProfile({ signal }),
  });
  const currency = profile.data?.functional_currency || "Book currency";
  const data = overview.data;
  const attention = suggestions.data ?? [];
  const activity = rollupJournalLines(data?.activity ?? []);

  return (
    <div className="lm-page lm-home-studio">
      <header className="lm-page-intro">
        <div>
          <p className="lm-page-date">{todayLabel()}</p>
          <h1>Your business, in focus.</h1>
          <p>A little clarity for every money decision.</p>
        </div>
        <Button variant="secondary" icon="chart" onClick={() => navigate("/app/tools/reports")}>
          View reports
        </Button>
      </header>
      {overview.isError ? (
        <ErrorState error={overview.error} onRetry={() => overview.refetch()} />
      ) : (
        <section
          className="lm-balance-sheet"
          aria-labelledby="balance-title"
          aria-busy={overview.isLoading}
        >
          <div className="lm-balance-main">
            <span className="lm-ledger-symbol">
              <Icon name="book" size={22} />
            </span>
            <div className="lm-balance-label">
              <h2 id="balance-title">The big picture</h2>
              <span>Active book</span>
            </div>
            <p className="lm-balance-caption">
              Total assets <span className="lm-balance-currency">{currency}</span>
            </p>
            {overview.isLoading ? (
              <Skeleton width="70%" height={52} />
            ) : (
              <ExactAmount
                currencyContext={profile.data?.functional_currency}
                amount={displayMoney(data?.total_assets)}
                className="lm-balance-amount"
                style={{
                  fontSize: "clamp(27px, 3.3vw, 46px)",
                  lineHeight: 1.25,
                  fontWeight: 550,
                  letterSpacing: "-1.8px",
                }}
              />
            )}
            <p className="lm-balance-note">What your business owns, across the active book.</p>
            <button
              type="button"
              className="lm-inline-link"
              onClick={() => navigate("/app/tools/accounting")}
            >
              Explore your accounts <Icon name="chevron" size={14} />
            </button>
          </div>
          <div className="lm-balance-metrics">
            {[
              {
                label: "Customers owe you",
                value: data?.receivables,
                icon: "arrow" as const,
                href: "/app/money/incoming",
              },
              {
                label: "You owe suppliers",
                value: data?.payables,
                icon: "document" as const,
                href: "/app/money/bills",
              },
              {
                label: "Net income",
                value: data?.net_income,
                icon: "trend" as const,
                href: "/app/tools/reports",
              },
            ].map((metric) => (
              <div key={metric.label} className="lm-balance-metric">
                <span className="lm-metric-icon">
                  <Icon name={metric.icon} size={20} />
                </span>
                <div style={{ flex: 1, minWidth: 0 }}>
                  <Link href={metric.href} className="lm-metric-label">
                    {metric.label}
                  </Link>
                  {overview.isLoading ? (
                    <Skeleton width={120} height={24} />
                  ) : (
                    <ExactAmount
                      currencyContext={profile.data?.functional_currency}
                      amount={displayMoney(metric.value)}
                      style={{
                        display: "block",
                        fontSize: 23,
                        lineHeight: "32px",
                        fontWeight: 550,
                        letterSpacing: "-.6px",
                        whiteSpace: "normal",
                        overflowWrap: "anywhere",
                      }}
                    />
                  )}
                </div>
                <IconButton
                  icon="chevron"
                  size="sm"
                  variant="ghost"
                  aria-label={`View ${metric.label.toLowerCase()}`}
                  onClick={() => navigate(metric.href)}
                />
              </div>
            ))}
          </div>
        </section>
      )}
      <div className="lm-home-columns">
        <section className="lm-studio-panel lm-decisions" aria-labelledby="decisions-title">
          <div className="lm-section-heading">
            <h2 id="decisions-title">Your next decisions</h2>
            {attention.length ? <Badge tone="accent">{attention.length}</Badge> : null}
            <button type="button" className="lm-inline-link" onClick={() => navigate("/app/tasks")}>
              All tasks
              <Icon name="chevron" size={14} />
            </button>
          </div>
          {suggestions.isError ? (
            <Notice
              tone="warning"
              action={
                <Button variant="secondary" size="sm" onClick={() => void suggestions.refetch()}>
                  Retry tasks
                </Button>
              }
            >
              Your tasks couldn’t load. Refresh this list to check for decisions.
            </Notice>
          ) : suggestions.isLoading ? (
            <div className="lm-home-loading" role="status" aria-label="Loading decisions">
              <Skeleton height={64} />
              <Skeleton height={64} />
            </div>
          ) : attention.length === 0 ? (
            <div className="lm-decisions-empty">
              <Illustration name="tasks" width={144} />
              <div>
                <h3>Room to breathe.</h3>
                <p>Reviews and approvals appear here when they need you.</p>
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={() => navigate("/app/money/documents/new")}
                >
                  Add your first document
                </Button>
              </div>
            </div>
          ) : (
            <div className="lm-decision-list">
              {attention.slice(0, 4).map((s, i) => (
                <button
                  key={s.id ?? i}
                  type="button"
                  className="lm-decision-row"
                  onClick={() => navigate("/app/tasks")}
                >
                  <span className="lm-decision-icon">
                    <Icon
                      name={s.suggestion_type === "document" ? "document" : "check"}
                      size={20}
                    />
                  </span>
                  <span>
                    <strong>{suggestionTitle(s.suggestion_type)}</strong>
                    <small>
                      {s.proposed_amount
                        ? displayMoney(s.proposed_amount)
                        : "Ready for your review"}
                      {s.created_at ? ` • ${shortDate(s.created_at)}` : ""}
                    </small>
                  </span>
                  <Badge tone="info">{s.status}</Badge>
                  <Icon name="chevron" size={14} />
                </button>
              ))}
            </div>
          )}
          <p className="lm-approval-note">
            <Icon name="shield" size={15} />
            You stay in control. Changes wait for your approval.
          </p>
        </section>
        <section className="lm-studio-panel lm-quick-actions" aria-labelledby="actions-title">
          <div className="lm-section-heading">
            <h2 id="actions-title">Keep things moving</h2>
          </div>
          {ACTIONS.map((action) => (
            <button
              key={action.href}
              type="button"
              className="lm-quick-action"
              onClick={() => navigate(action.href)}
            >
              <span className="lm-quick-icon">
                <Icon name={action.icon} size={23} />
              </span>
              <span>
                <strong>{action.title}</strong>
                <small>{action.detail}</small>
              </span>
              <Icon name="chevron" size={14} />
            </button>
          ))}
        </section>
      </div>
      <section className="lm-studio-panel lm-recent-panel" aria-labelledby="recent-title">
        <div className="lm-section-heading">
          <h2 id="recent-title">Behind the numbers</h2>
          <span className="lm-section-description">Recent posted activity</span>
          <button
            type="button"
            className="lm-inline-link"
            onClick={() => navigate("/app/tools/journal")}
          >
            Open journal
            <Icon name="chevron" size={14} />
          </button>
        </div>
        {overview.isLoading ? (
          <div className="lm-home-loading" role="status" aria-label="Loading activity">
            <Skeleton height={52} />
            <Skeleton height={52} />
          </div>
        ) : overview.isError ? (
          <p className="lm-panel-message">Activity will appear when your book reconnects.</p>
        ) : activity.length === 0 ? (
          <EmptyState
            title="Every number has a story"
            body="Your posted transactions and their sources will appear here. Start with an invoice or document."
            action={
              <Button variant="secondary" onClick={() => navigate("/app/money/documents/new")}>
                Add a document
              </Button>
            }
          />
        ) : (
          <div className="lm-recent-list">
            {activity.slice(0, 5).map((item) => (
              <button
                type="button"
                key={item.journal_entry_id}
                className="lm-recent-row"
                onClick={() =>
                  navigate(`/app/tools/journal/${encodeURIComponent(item.journal_entry_id)}`)
                }
              >
                <span className="lm-recent-date">{shortDate(item.posted_at)}</span>
                <span className="lm-recent-icon">
                  <Icon name="book" size={18} />
                </span>
                <strong>{item.description || "Journal entry"}</strong>
                <MoneyText amount={item.amount} />
                <Icon name="chevron" size={14} />
              </button>
            ))}
          </div>
        )}
      </section>
      <button type="button" className="lm-copilot-invitation" onClick={() => navigate("/app/ask")}>
        <span className="lm-copilot-emblem">
          <Icon name="ask" size={25} />
        </span>
        <span>
          <strong>A second pair of eyes for your books.</strong>
          <small>
            Ask Copilot to explain a balance, trace a number, or prepare your next step.
          </small>
        </span>
        <span className="lm-invitation-cta">
          Start a conversation
          <Icon name="chevron" size={15} />
        </span>
      </button>
    </div>
  );
}

function suggestionTitle(kind: string): string {
  return (
    (
      {
        journal_draft: "Review a draft entry",
        reconciliation: "Match a bank transaction",
        automation: "Review an automation run",
        document: "Check a document",
      } as Record<string, string>
    )[kind] ?? "Review a suggestion"
  );
}
