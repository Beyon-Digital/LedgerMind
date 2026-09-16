"use client";

/**
 * Reconciliation route — the copilot's advisory match workflow.
 *
 * Three capabilities, all live against core:
 *  1. **Propose** — `copilotProposeReconciliation` scores candidate system
 *     entities against an (untrusted) bank line and persists a PENDING
 *     advisory proposal. Money rides as Monetary_Strings; the returned
 *     `matchConfidence` is an advisory score string, never a float.
 *  2. **Accept** — `copilotAcceptReconciliation` routes the override through
 *     the single Command_Gate (`invoice:approve` enforced server-side) and
 *     records the proposal ACCEPTED only on a submitted result.
 *  3. **Reject** — `copilotRejectReconciliation` records the human decision
 *     with no command submission.
 *
 * The direct `Reconciliation_Override_Form` slideover remains reachable for
 * operator overrides that bypass a proposal entirely.
 */

import { useCallback, useMemo, useRef, useState } from "react";
import { useClient } from "urql";

import { ReconciliationOverrideForm } from "@/components/reconciliation-override-form";
import { useOverlays } from "@/components/overlay-provider";
import {
  acceptReconciliation,
  proposeReconciliation,
  rejectReconciliation,
} from "@/lib/graphql/operations";
import type { ReconciliationProposal } from "@/lib/graphql/types";

function newUuid(): string {
  if (typeof crypto !== "undefined" && "randomUUID" in crypto) {
    return crypto.randomUUID();
  }
  // Fallback for non-secure contexts.
  return "xxxxxxxx-xxxx-4xxx-yxxx-xxxxxxxxxxxx".replace(/[xy]/g, (c) => {
    const r = (Math.random() * 16) | 0;
    const v = c === "x" ? r : (r & 0x3) | 0x8;
    return v.toString(16);
  });
}

interface CandidateDraft {
  entityId: string;
  description: string;
}

export default function ReconciliationPage(): React.JSX.Element {
  const urql = useClient();
  const overlays = useOverlays();
  const openerRef = useRef<HTMLButtonElement | null>(null);

  // --- propose form state ---------------------------------------------------
  const [bankTransactionId] = useState(() => newUuid());
  const [bankText, setBankText] = useState("");
  const [amount, setAmount] = useState("");
  const [candidates, setCandidates] = useState<CandidateDraft[]>([
    { entityId: newUuid(), description: "" },
  ]);
  const [proposing, setProposing] = useState(false);
  const [proposalError, setProposalError] = useState<string | null>(null);
  const [proposal, setProposal] = useState<ReconciliationProposal | null>(null);

  // --- accept/reject state --------------------------------------------------
  const [overrideReason, setOverrideReason] = useState("");
  const [acting, setActing] = useState(false);
  const [statusLine, setStatusLine] = useState<string | null>(null);

  const canPropose =
    bankText.trim() !== "" && candidates.some((candidate) => candidate.description.trim() !== "");

  const onPropose = useCallback(async () => {
    setProposing(true);
    setProposalError(null);
    setStatusLine(null);
    const payloadCandidates = candidates
      .filter((candidate) => candidate.description.trim() !== "")
      .map((candidate) => ({
        systemEntityId: candidate.entityId.trim() !== "" ? candidate.entityId : newUuid(),
        description: candidate.description.trim(),
      }));
    const outcome = await proposeReconciliation(urql, {
      input: {
        bankTransactionId: bankTransactionId.trim() !== "" ? bankTransactionId : newUuid(),
        bankTransaction: bankText.trim(),
        candidates: payloadCandidates,
        proposedAmount: amount.trim() !== "" ? amount.trim() : null,
      },
    });
    setProposing(false);
    if (!outcome.ok) {
      setProposalError(`${outcome.kind}: ${outcome.message}`);
      return;
    }
    setProposal(outcome.data);
  }, [urql, bankTransactionId, bankText, amount, candidates]);

  const onAccept = useCallback(async () => {
    if (proposal === null) return;
    setActing(true);
    setStatusLine(null);
    const reason = overrideReason.trim() !== "" ? overrideReason.trim() : "accepted via dashboard";
    const outcome = await acceptReconciliation(urql, {
      proposalId: proposal.id,
      overrideReason: reason,
    });
    setActing(false);
    if (!outcome.ok) {
      setStatusLine(`accept failed — ${outcome.kind}: ${outcome.message}`);
      return;
    }
    setStatusLine(
      outcome.data.success
        ? `Accepted ✓ reconciled at ${outcome.data.reconciledAt}`
        : `Gate denied the submission (reconciledAt ${outcome.data.reconciledAt})`,
    );
    if (outcome.data.success) {
      setProposal((current) => (current === null ? current : { ...current, outcome: "ACCEPTED" }));
    }
  }, [urql, proposal, overrideReason]);

  const onReject = useCallback(async () => {
    if (proposal === null) return;
    setActing(true);
    setStatusLine(null);
    const outcome = await rejectReconciliation(urql, { proposalId: proposal.id });
    setActing(false);
    if (!outcome.ok) {
      setStatusLine(`reject failed — ${outcome.kind}: ${outcome.message}`);
      return;
    }
    setProposal({ ...proposal, outcome: outcome.data.outcome || "REJECTED" });
    setStatusLine("Rejected — no command was submitted.");
  }, [urql, proposal]);

  const outcomeColor = useMemo(() => {
    if (proposal === null) return "";
    if (proposal.outcome === "ACCEPTED") return "text-ok";
    if (proposal.outcome === "REJECTED") return "text-danger";
    return "text-warn";
  }, [proposal]);

  return (
    <section className="space-y-4">
      <header>
        <h1 className="text-xl font-semibold text-ink">Reconciliation</h1>
        <p className="text-sm text-muted">
          Propose an advisory bank↔system match with the copilot, then accept it through the single
          mutation gate or reject it outright.
        </p>
      </header>

      {/* --- Propose ------------------------------------------------------- */}
      <div className="space-y-3 rounded-md border border-border bg-surface p-6">
        <h2 className="text-sm font-semibold text-ink">1 · Propose a match</h2>

        <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
          <label className="space-y-1 text-sm">
            <span className="font-medium text-ink">Bank transaction</span>
            <input
              value={bankText}
              onChange={(e) => setBankText(e.target.value)}
              placeholder="ACME GmbH invoice 120.00"
              className="w-full rounded-md border border-border bg-background p-2"
            />
          </label>
          <label className="space-y-1 text-sm">
            <span className="font-medium text-ink">Amount (Monetary_String, optional)</span>
            <input
              value={amount}
              onChange={(e) => setAmount(e.target.value)}
              placeholder="120.0000"
              className="w-full rounded-md border border-border bg-background p-2 font-mono tabular-nums"
            />
          </label>
        </div>

        <div className="space-y-2">
          <span className="text-sm font-medium text-ink">Candidate entities</span>
          {candidates.map((candidate, index) => (
            <div key={index} className="flex items-center gap-2">
              <input
                value={candidate.entityId}
                onChange={(e) =>
                  setCandidates((current) =>
                    current.map((c, i) => (i === index ? { ...c, entityId: e.target.value } : c)),
                  )
                }
                placeholder="system entity id"
                className="w-72 rounded-md border border-border bg-background p-2 font-mono text-xs"
              />
              <input
                value={candidate.description}
                onChange={(e) =>
                  setCandidates((current) =>
                    current.map((c, i) =>
                      i === index ? { ...c, description: e.target.value } : c,
                    ),
                  )
                }
                placeholder="description the copilot will score"
                className="flex-1 rounded-md border border-border bg-background p-2"
              />
              {candidates.length > 1 && (
                <button
                  type="button"
                  onClick={() => setCandidates((current) => current.filter((_, i) => i !== index))}
                  className="rounded-md border border-border px-2 py-1 text-xs hover:bg-bg"
                >
                  remove
                </button>
              )}
            </div>
          ))}
          <button
            type="button"
            onClick={() =>
              setCandidates((current) => [...current, { entityId: newUuid(), description: "" }])
            }
            className="rounded-md border border-border px-2 py-1 text-xs hover:bg-bg"
          >
            + add candidate
          </button>
        </div>

        <div className="flex items-center gap-3">
          <button
            ref={openerRef}
            type="button"
            disabled={!canPropose || proposing}
            onClick={onPropose}
            className="rounded-md bg-accent px-4 py-2 text-sm font-medium text-white disabled:opacity-50"
          >
            {proposing ? "Scoring…" : "Propose reconciliation"}
          </button>
          <button
            type="button"
            onClick={() =>
              overlays.openSlideover(<ReconciliationOverrideForm />, openerRef.current ?? undefined)
            }
            className="rounded-md border border-border px-3 py-1.5 text-sm font-medium hover:bg-bg"
          >
            Direct override…
          </button>
        </div>
        {proposalError !== null && <p className="text-xs text-danger">{proposalError}</p>}
      </div>

      {/* --- Review -------------------------------------------------------- */}
      {proposal !== null && (
        <div className="space-y-3 rounded-md border border-border bg-surface p-6">
          <h2 className="text-sm font-semibold text-ink">2 · Review proposal</h2>
          <dl className="grid grid-cols-[10rem_1fr] gap-x-4 gap-y-1 text-sm">
            <dt className="text-muted">Proposal id</dt>
            <dd className="font-mono text-xs">{proposal.id}</dd>
            <dt className="text-muted">Matched entity</dt>
            <dd className="font-mono text-xs">{proposal.matchedSystemEntityId}</dd>
            <dt className="text-muted">Confidence</dt>
            <dd className="font-mono tabular-nums">{proposal.matchConfidence}</dd>
            <dt className="text-muted">Outcome</dt>
            <dd className={`font-medium ${outcomeColor}`}>{proposal.outcome}</dd>
          </dl>

          {proposal.outcome === "PENDING" && (
            <div className="space-y-2 border-t border-border pt-3">
              <label className="block space-y-1 text-sm">
                <span className="font-medium text-ink">Override reason</span>
                <input
                  value={overrideReason}
                  onChange={(e) => setOverrideReason(e.target.value)}
                  placeholder="why this match is correct"
                  className="w-full rounded-md border border-border bg-background p-2"
                />
              </label>
              <div className="flex gap-2">
                <button
                  type="button"
                  disabled={acting}
                  onClick={onAccept}
                  className="rounded-md bg-accent px-4 py-2 text-sm font-medium text-white disabled:opacity-50"
                >
                  Accept &amp; submit
                </button>
                <button
                  type="button"
                  disabled={acting}
                  onClick={onReject}
                  className="rounded-md border border-border px-4 py-2 text-sm font-medium hover:bg-bg disabled:opacity-50"
                >
                  Reject
                </button>
              </div>
            </div>
          )}

          {statusLine !== null && <p className="text-xs text-muted">{statusLine}</p>}
        </div>
      )}
    </section>
  );
}
