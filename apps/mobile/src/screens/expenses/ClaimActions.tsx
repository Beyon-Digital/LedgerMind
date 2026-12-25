//! What can be done with an expense claim now: submit, approve, reject, post or
//! cancel it. Rejecting and cancelling say why.

import React, { useState } from "react";
import { StyleSheet, View } from "react-native";
import { useQueryClient } from "@tanstack/react-query";
import { Button, Notice } from "@finops/ui-native";

import { CommandSheet, ReasonAndDate } from "../../components/command-sheet";
import {
  claimKeys,
  claimSteps,
  runClaimStep,
  type ClaimStep,
  type ClaimTarget,
} from "../../lib/changes";
import { useCan } from "../../lib/items";
import { invalidateLedgerWrites } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import { confirmFirst, useSalesCommand } from "../sales/parts";

const WORDS: Record<
  ClaimStep,
  { label: string; done: string; operation: string }
> = {
  submit: {
    label: "Submit",
    done: "Claim submitted",
    operation: "expenses.claim.submit",
  },
  approve: {
    label: "Approve",
    done: "Claim approved",
    operation: "expenses.claim.decide",
  },
  reject: {
    label: "Reject",
    done: "Claim rejected",
    operation: "expenses.claim.decide",
  },
  post: {
    label: "Post to the books",
    done: "Claim posted",
    operation: "expenses.claim.post",
  },
  cancel: {
    label: "Cancel claim",
    done: "Claim cancelled",
    operation: "expenses.claim.cancel",
  },
};

export function ClaimActions({
  claim,
  lifecycle,
  reference,
}: {
  claim: ClaimTarget;
  lifecycle: string;
  reference: string;
}): React.JSX.Element | null {
  const client = useQueryClient();
  const tenant = useActiveTenant();
  const can = useCan();
  const [asking, setAsking] = useState<"reject" | "cancel" | null>(null);
  const [step, setStep] = useState<ClaimStep>("approve");
  const [reason, setReason] = useState("");
  const command = useSalesCommand({
    prefix: `claim-${step}`,
    run: (key) => runClaimStep(step, claim, reason.trim(), key),
    fallback: "The claim was not changed.",
    success: WORDS[step].done,
    onDone: () => {
      setAsking(null);
      return Promise.all([
        client.invalidateQueries({ queryKey: claimKeys.all(tenant) }),
        step === "post" ? invalidateLedgerWrites(client, tenant) : undefined,
      ]);
    },
  });
  const steps = claimSteps(lifecycle).filter((s) => can(WORDS[s].operation));
  if (steps.length === 0) return null;
  const begin = (next: ClaimStep) => {
    setStep(next);
    if (next === "reject" || next === "cancel") setAsking(next);
    // The dialog answers after this step is set, so the command runs it.
    else
      confirmFirst(
        `${WORDS[next].label}: ${reference}?`,
        WORDS[next].label,
        command.start,
      );
  };
  return (
    <View style={styles.actions}>
      {command.error && !asking ? (
        <Notice tone={command.unknown ? "warning" : "danger"}>
          {command.error}
        </Notice>
      ) : null}
      <View style={styles.row}>
        {steps.map((next, index) => (
          <Button
            key={next}
            style={styles.grow}
            variant={index === 0 ? "primary" : "secondary"}
            loading={command.pending && step === next && !asking}
            disabled={command.pending || (command.unknown && step !== next)}
            onPress={() => (command.unknown ? command.start() : begin(next))}
          >
            {WORDS[next].label}
          </Button>
        ))}
      </View>
      <CommandSheet
        open={asking !== null}
        title={`${WORDS[step].label} ${reference}`}
        confirm={WORDS[step].label}
        destructive
        ready={reason.trim() !== ""}
        command={command}
        onClose={() => setAsking(null)}
      >
        {(locked) => (
          <ReasonAndDate reason={reason} onReason={setReason} locked={locked} />
        )}
      </CommandSheet>
    </View>
  );
}

const styles = StyleSheet.create({
  actions: { gap: 10 },
  row: { flexDirection: "row", gap: 10 },
  grow: { flex: 1 },
});
