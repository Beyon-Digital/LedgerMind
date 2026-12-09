import { useState } from "react";

import { Badge } from "@astryxdesign/core/Badge";
import { Button } from "@astryxdesign/core/Button";
import { HStack, VStack } from "@astryxdesign/core/Stack";
import { Text } from "@astryxdesign/core/Text";
import { TextInput } from "@astryxdesign/core/TextInput";
import {
  CircleDot,
  CircleMinus,
  CirclePlus,
  Coins,
  Gift,
  type LucideIcon,
  Plus,
  ShieldOff,
  SlidersHorizontal,
  Undo2,
} from "lucide-react";

import { ActionDialog } from "@/components/ActionDialog";
import { type Column, DataTable } from "@/components/DataTable";
import { EmptyBlock } from "@/components/Feedback";
import { FormDialog } from "@/components/FormDialog";
import { NameCell, SectionTitle } from "@/components/Visual";
import { useTouchSize } from "@/lib/breakpoint";
import {
  addCredits,
  adjustmentForRequest,
  formatCredits,
  toMicro,
  validateCreditAdjustment,
} from "@/lib/credits";
import { formatCount, formatDateTime, sentenceCase } from "@/lib/format";
import { useAdjustUserCredits, useUserCredits } from "@/lib/queries";
import type { CreditEntry, CreditKind } from "@/lib/types";

/** What each ledger line did to the balance; the signed amount states the direction. */
const KIND_ICONS: Record<CreditKind, LucideIcon> = {
  SIGNUP: Gift,
  GRANT: CirclePlus,
  DEBIT: CircleMinus,
  REFUND: Undo2,
  ADJUST: SlidersHorizontal,
};

function tokensText(entry: CreditEntry): string {
  const prompt = entry.prompt_tokens;
  const completion = entry.completion_tokens;
  if (prompt == null && completion == null) return "None";
  const text = `${formatCount(prompt ?? 0)} in · ${formatCount(completion ?? 0)} out`;
  return entry.kind === "DEBIT" && entry.priced === false ? `${text} · unpriced` : text;
}

const columns: Column<CreditEntry>[] = [
  {
    key: "kind",
    header: "Kind",
    card: "title",
    render: (entry) => (
      <NameCell
        icon={KIND_ICONS[entry.kind] ?? CircleDot}
        tone={entry.kind === "DEBIT" ? "muted" : "accent"}
      >
        <Text weight="medium">{sentenceCase(entry.kind)}</Text>
      </NameCell>
    ),
  },
  {
    key: "at",
    header: "When",
    minWidth: 180,
    render: (entry) => <Text className="nowrap">{formatDateTime(entry.at)}</Text>,
  },
  {
    key: "amount",
    header: "Amount",
    align: "end",
    card: "badge",
    render: (entry) => (
      <Text weight="medium" hasTabularNumbers className="nowrap">
        {formatCredits(entry.amount, { signed: true })}
      </Text>
    ),
  },
  {
    key: "balance_after",
    header: "Balance after",
    align: "end",
    render: (entry) => (
      <Text hasTabularNumbers className="nowrap">
        {formatCredits(entry.balance_after)}
      </Text>
    ),
  },
  {
    key: "model",
    header: "Model",
    render: (entry) => (
      <Text type="supporting" wordBreak="break-all">
        {entry.model_id || "None"}
      </Text>
    ),
  },
  {
    key: "tokens",
    header: "Tokens",
    render: (entry) => (
      <Text type="supporting" hasTabularNumbers>
        {tokensText(entry)}
      </Text>
    ),
  },
  {
    key: "memo",
    header: "Memo",
    render: (entry) => <Text type="supporting">{entry.memo || "None"}</Text>,
  },
];

/** Balance, recent ledger and the grant or adjust action for one user. */
export function UserCreditsSection({ userId, userLabel }: { userId: string; userLabel: string }) {
  const touch = useTouchSize();
  const query = useUserCredits(userId);
  const [adjusting, setAdjusting] = useState(false);
  const first = query.data?.pages[0];
  const entries = query.data?.pages.flatMap((page) => page.recent) ?? [];

  return (
    <VStack gap={3} as="section" aria-labelledby="user-credits-heading">
      <HStack gap={3} hAlign="between" vAlign="center" wrap="wrap">
        <VStack gap={1}>
          <SectionTitle icon={Coins} id="user-credits-heading">
            Credits
          </SectionTitle>
          {first ? (
            <HStack gap={2} vAlign="center" wrap="wrap">
              <Text size="2xl" weight="semibold" hasTabularNumbers>
                {formatCredits(first.balance)} credits
              </Text>
              {first.enforced === false ? (
                <Badge
                  variant="neutral"
                  label="Not enforced"
                  icon={<ShieldOff aria-hidden="true" />}
                />
              ) : null}
            </HStack>
          ) : null}
        </VStack>
        <Button
          label="Grant or adjust credits"
          variant="secondary"
          size={touch}
          icon={<Plus aria-hidden="true" />}
          isDisabled={!first}
          onClick={() => setAdjusting(true)}
        />
      </HStack>
      {!query.isPending && !query.error && entries.length === 0 ? (
        <EmptyBlock title="No credit activity yet." icon={<Coins aria-hidden="true" />} />
      ) : (
        <DataTable
          label="Credit ledger"
          columns={columns}
          rows={entries}
          getRowId={(entry) => entry.id}
          isPending={query.isPending}
          error={query.error}
          onRetry={() =>
            void (query.isError && entries.length > 0 ? query.fetchNextPage() : query.refetch())
          }
          empty={{ title: "No credit activity yet." }}
          hasMore={query.hasNextPage}
          isLoadingMore={query.isFetchingNextPage}
          onLoadMore={() => void query.fetchNextPage()}
        />
      )}
      {adjusting && first ? (
        <AdjustCreditsDialog
          userId={userId}
          userLabel={userLabel}
          balance={first.balance}
          onClose={() => setAdjusting(false)}
        />
      ) : null}
    </VStack>
  );
}

interface AdjustCreditsDialogProps {
  userId: string;
  userLabel: string;
  balance: string;
  onClose: () => void;
}

/** Amount and memo first, then a confirmation that states the balance the change leads to. */
export function AdjustCreditsDialog({
  userId,
  userLabel,
  balance,
  onClose,
}: AdjustCreditsDialogProps) {
  const adjust = useAdjustUserCredits(userId);
  const [step, setStep] = useState<"form" | "confirm">("form");
  const [amount, setAmount] = useState("");
  const [memo, setMemo] = useState("");
  const [submitted, setSubmitted] = useState(false);

  const amountCheck = validateCreditAdjustment(amount);
  const memoOk = memo.trim().length > 0;
  const requested = adjustmentForRequest(amount);
  const after = amountCheck.ok ? addCredits(balance, requested) : null;
  const deducting = amountCheck.ok && requested.startsWith("-");
  const showAmountError = !amountCheck.ok && (submitted || amount.length > 0);

  if (step === "confirm" && after !== null) {
    const negative = (toMicro(after) ?? 0n) < 0n;
    const change = formatCredits(requested.replace(/^-/, ""));
    return (
      <ActionDialog
        title="Confirm credit change"
        description={`${deducting ? "Deduct" : "Grant"} ${change} credits ${deducting ? "from" : "to"} ${userLabel}. The balance goes from ${formatCredits(balance)} to ${formatCredits(after)} credits.`}
        confirmLabel={deducting ? "Deduct credits" : "Grant credits"}
        dismissLabel="Back"
        destructive={deducting}
        isPending={adjust.isPending}
        error={adjust.error}
        onClose={() => {
          adjust.reset();
          setStep("form");
        }}
        onConfirm={() =>
          adjust.mutate({ amount: requested, memo: memo.trim() }, { onSuccess: onClose })
        }
      >
        <Text type="supporting">Memo: {memo.trim()}</Text>
        {negative ? <Text weight="medium">This leaves a negative balance.</Text> : null}
      </ActionDialog>
    );
  }

  return (
    <FormDialog
      title="Grant or adjust credits"
      subtitle={`${userLabel} · balance ${formatCredits(balance)} credits`}
      submitLabel="Review"
      isPending={false}
      onClose={onClose}
      onSubmit={() => {
        setSubmitted(true);
        if (!amountCheck.ok || !memoOk || after === null) return;
        setStep("confirm");
      }}
    >
      <TextInput
        label="Amount in credits (negative to deduct)"
        value={amount}
        onChange={setAmount}
        inputMode="decimal"
        isRequired
        hasAutoFocus
        hasSpellCheck={false}
        status={showAmountError ? { type: "error", message: amountCheck.message } : undefined}
        statusVariant="detached"
      />
      <TextInput
        label="Memo"
        value={memo}
        onChange={setMemo}
        isRequired
        status={submitted && !memoOk ? { type: "error", message: "Enter a memo." } : undefined}
        statusVariant="detached"
      />
    </FormDialog>
  );
}
