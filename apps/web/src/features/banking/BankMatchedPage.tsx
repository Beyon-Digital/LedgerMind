//! screen.bank-matched (workspace: matched-no-new-receipt) —
//! "Transfer matched". The committed match's evidence view: bank lines,
//! ledger subjects, whether a payment was produced or an existing record
//! linked. `produced`/`linked_payment_id` distinguish the two honestly.

import { useQuery } from "@tanstack/react-query";
import { Divider, EmptyState, Kv, MoneyText, PageHeader, RecordRow, Text } from "@finops/ui";
import { Button, CompletionHero, SectionTitle } from "@finops/ui/primitives";

import { navigate } from "../../lib/router";
import { stale, workspaceKeys } from "../../lib/query";
import { CompletionSkeleton } from "../common/CompletionSkeleton";
import { Card, ErrorState } from "../common/States";
import {
  directionIcon,
  fetchMatch,
  matchAllocations,
  matchLeftLines,
  matchProducedPayment,
  rightAllocations,
} from "./bankingLib";

export function BankMatchedPage(): React.JSX.Element {
  const matchId = new URLSearchParams(window.location.search).get("match");

  const matchQ = useQuery({
    queryKey: workspaceKeys.reconMatch(matchId ?? ""),
    queryFn: ({ signal }) => fetchMatch(matchId!, { signal }),
    enabled: !!matchId,
    staleTime: stale.feed,
  });
  const leftQ = useQuery({
    queryKey: [...workspaceKeys.reconMatch(matchId ?? ""), "left"],
    queryFn: ({ signal }) => matchLeftLines(matchId!, { signal }),
    enabled: !!matchId && !!matchQ.data,
    staleTime: stale.feed,
  });

  if (!matchId) {
    return (
      <div className="lm-page">
        <PageHeader title="Transfer matched" />
        <Card>
          <EmptyState
            icon="check"
            title="No match selected"
            action={
              <Button size="compact" onClick={() => navigate("/app/money/bank")}>
                Open Banking
              </Button>
            }
          />
        </Card>
      </div>
    );
  }
  if (matchQ.error) {
    return (
      <div className="lm-page">
        <PageHeader title="Transfer matched" />
        <ErrorState error={matchQ.error} onRetry={() => matchQ.refetch()} />
      </div>
    );
  }

  const m = matchQ.data;
  const producedIds = m ? matchProducedPayment(m.produced) : [];
  const linked = m?.linked_payment_id ?? null;
  const leftLines = leftQ.data ?? [];
  const right = m ? rightAllocations(m) : [];
  const totalLeft = matchAllocations(m ?? { allocations: null }).filter((a) => a.side === "left");

  if (!m) {
    return (
      <div className="lm-page">
        <CompletionSkeleton cards={2} />
      </div>
    );
  }

  return (
    <div className="lm-page">
      <CompletionHero
        as="h1"
        title="Transfer matched"
        detail={producedIds.length ? undefined : "No new receipt created"}
        primary={
          <Button
            variant="primary"
            onClick={() => navigate(`/app/money/bank?session=${m.session_id}`)}
          >
            Back to session
          </Button>
        }
      />
      <Card style={{ marginTop: 8 }}>
        <Kv label="State" value={m.state} />
        <Kv
          label="Difference"
          value={
            <MoneyText
              amount={m.difference}
              currency={leftLines[0]?.currency ?? right[0]?.currency ?? null}
              variant="strong"
            />
          }
        />
        {linked ? (
          <Kv
            label="Linked payment"
            value={
              <Text variant="small" color="primary" className="fu-mono">
                {linked}
              </Text>
            }
          />
        ) : null}
        {producedIds.map((id) => (
          <Kv
            key={id}
            label="Payment recorded"
            value={
              <Text variant="small" color="primary" className="fu-mono">
                {id}
              </Text>
            }
          />
        ))}
        {m.committed_command_id ? (
          <Kv
            label="Committed by command"
            value={
              <Text variant="small" color="tertiary" className="fu-mono">
                {m.committed_command_id}
              </Text>
            }
          />
        ) : null}
      </Card>

      <Card style={{ marginTop: 12 }}>
        <SectionTitle icon="bank" className="mb-2">
          Bank lines covered
        </SectionTitle>
        {leftLines.length
          ? leftLines.map((l) => (
              <RecordRow
                key={l.bank_line_id}
                icon={directionIcon(l.direction)}
                title={l.description ?? l.payee ?? l.reference ?? "Bank line"}
                subtitle={`${l.booking_date} · ${l.direction.toLowerCase()}`}
                trailingTop={
                  <MoneyText amount={l.amount} currency={l.currency} variant="smallMedium" />
                }
              />
            ))
          : totalLeft.map((a) => (
              <RecordRow
                key={a.id}
                icon="bank"
                title={`Bank line ${a.id.slice(0, 12)}…`}
                trailingTop={
                  <MoneyText amount={a.amount} currency={a.currency} variant="smallMedium" />
                }
              />
            ))}
        <Divider style={{ margin: "14px 0" }} />
        <SectionTitle icon="book" className="mb-2">
          Ledger records
        </SectionTitle>
        {right.map((a) => (
          <RecordRow
            key={`${a.kind}:${a.id}`}
            icon={a.kind === "open_item" ? "document" : "book"}
            title={
              a.kind === "open_item"
                ? `Open item ${a.id.slice(0, 12)}…`
                : `Journal line ${a.id.slice(0, 12)}…`
            }
            subtitle={a.kind}
            trailingTop={
              <MoneyText amount={a.amount} currency={a.currency} variant="smallMedium" />
            }
          />
        ))}
      </Card>
    </div>
  );
}
