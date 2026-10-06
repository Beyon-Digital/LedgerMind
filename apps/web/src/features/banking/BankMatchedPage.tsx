//! screen.bank-matched (workspace: matched-no-new-receipt) —
//! "Transfer matched". The committed match's evidence view: bank lines,
//! ledger subjects, whether a payment was produced or an existing record
//! linked. `produced`/`linked_payment_id` distinguish the two honestly.

import { useQuery } from "@tanstack/react-query";
import {
  Badge,
  Button,
  Divider,
  EmptyState,
  Kv,
  MoneyText,
  PageHeader,
  RecordRow,
  Text,
} from "@finops/ui";

import { navigate } from "../../lib/router";
import { stale, workspaceKeys } from "../../lib/query";
import { Card, ErrorState } from "../common/States";
import {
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
            body="Committed matches open here from Bank activity."
            action={
              <Button size="sm" onClick={() => navigate("/app/money/bank")}>
                Open bank activity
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
  const leftLines = leftQ.data?.items ?? [];
  const right = m ? rightAllocations(m) : [];
  const totalLeft = matchAllocations(m ?? { allocations: null }).filter((a) => a.side === "left");

  return (
    <div className="lm-page">
      <PageHeader
        title="Transfer matched"
        subtitle={
          producedIds.length
            ? "The match recorded a payment — the ledger shows it."
            : "The bank line is matched to an already-recorded record — no new receipt was created."
        }
      />
      {m ? (
        <Card style={{ marginTop: 8 }}>
          <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between" }}>
            <Text variant="heading" color="primary">
              {m.rule.toLowerCase().replace(/_/g, " ")}
            </Text>
            <Badge tone={m.state === "COMMITTED" ? "success" : "neutral"}>{m.state}</Badge>
          </div>
          <Divider style={{ margin: "14px 0" }} />
          <Kv label="Difference" value={<MoneyText amount={m.difference} variant="strong" />} />
          <Kv label="Policy" value={`${m.policy_id} / ${m.policy_version}`} />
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
      ) : (
        <Card style={{ marginTop: 8 }}>
          <Text variant="body" color="secondary">
            Loading match…
          </Text>
        </Card>
      )}

      {m ? (
        <Card style={{ marginTop: 12 }}>
          <Text variant="label" color="primary" style={{ display: "block", marginBottom: 8 }}>
            Bank lines covered
          </Text>
          {leftLines.length
            ? leftLines.map((l) => (
                <RecordRow
                  key={l.bank_line_id}
                  icon="bank"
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
          <Text variant="label" color="primary" style={{ display: "block", marginBottom: 8 }}>
            Ledger records
          </Text>
          {right.map((a) => (
            <RecordRow
              key={`${a.kind}:${a.id}`}
              icon="document"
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
          <div style={{ display: "flex", justifyContent: "flex-end", marginTop: 12 }}>
            <Button
              variant="secondary"
              size="sm"
              onClick={() => navigate(`/app/money/bank?session=${m.session_id}`)}
            >
              Back to session
            </Button>
          </div>
        </Card>
      ) : null}
    </div>
  );
}
