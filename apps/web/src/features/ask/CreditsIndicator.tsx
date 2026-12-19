//! The AI credit balance as one small header button. It opens the last few
//! ledger rows. An empty balance that is enforced shows an alert icon and says
//! so in words, never colour alone.

import { useState } from "react";
import { CircleAlert, Coins } from "@finops/ui/icons";
import { formatAmount } from "@finops/ui/ai-elements";
import {
  Button,
  InlineError,
  Popover,
  PopoverContent,
  PopoverTrigger,
  Skeleton,
} from "@finops/ui/primitives";

import { copilotApi } from "../../lib/copilot-api";
import { useAiCredits } from "../../lib/copilot-hooks";
import { isLocalRuntime } from "../../lib/runtime-config";
import { queryError, shortDate } from "../../lib/ui-hooks";
import { ledgerLabel, OUT_OF_CREDITS_TEXT, shortCredits, signedCredits } from "./creditWords";

/** Rows the popover lists. */
const ROWS = 10;

/** The product key the billing service sells credits under. */
const CREDITS_PRODUCT = "credits";

const BUY_UNAVAILABLE_TEXT = "Buying credits is not available right now.";

/** Ask the hosted service for the checkout link and open it. Credits are bought
 * on the hosted service, so this is not offered on a local runtime. */
function BuyCredits(): React.JSX.Element | null {
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);
  if (isLocalRuntime()) return null;
  const buy = async () => {
    setBusy(true);
    setFailed(false);
    try {
      const { url } = await copilotApi.checkoutLink(CREDITS_PRODUCT, {});
      window.open(url, "_blank", "noopener,noreferrer");
    } catch {
      setFailed(true);
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="flex flex-col gap-2 px-4 pb-4">
      <Button size="compact" disabled={busy} onClick={() => void buy()}>
        Buy credits
      </Button>
      {failed ? (
        <p role="alert" className="text-sm text-text-2">
          {BUY_UNAVAILABLE_TEXT}
        </p>
      ) : null}
    </div>
  );
}

export function CreditsIndicator(): React.JSX.Element {
  const credits = useAiCredits();
  const data = credits.data;
  const out = !!data && data.enforced && !(Number(data.balance) > 0);
  const short = data ? shortCredits(data.balance) : null;
  const label = data
    ? `AI credits: ${short}`
    : credits.error
      ? "AI credits unavailable"
      : "AI credits";
  const Icon = out ? CircleAlert : Coins;
  return (
    <Popover>
      <PopoverTrigger asChild>
        <Button variant="ghost" className="gap-1 px-3" aria-label={label} title={label}>
          <Icon aria-hidden="true" />
          {short ? <span className="tabular-nums">{short}</span> : null}
        </Button>
      </PopoverTrigger>
      <PopoverContent aria-label="AI credits" className="flex flex-col">
        {credits.isLoading ? (
          <div role="status" aria-label="Loading credits" className="flex flex-col gap-2 p-4">
            <Skeleton className="h-5" />
            <Skeleton className="h-5" />
          </div>
        ) : credits.error || !data ? (
          <div className="p-4">
            <InlineError
              message={queryError(credits.error)}
              action={
                <Button size="compact" onClick={() => void credits.refetch()}>
                  Try again
                </Button>
              }
            />
          </div>
        ) : (
          <>
            <div className="flex flex-col gap-1 p-4">
              <p className="text-sm font-semibold tabular-nums">
                {formatAmount(data.balance, null)} {data.unit}
              </p>
              {out ? (
                <p className="flex items-center gap-2 text-sm text-text-2">
                  <CircleAlert aria-hidden="true" className="size-4 shrink-0 stroke-icon" />
                  {OUT_OF_CREDITS_TEXT}
                </p>
              ) : null}
            </div>
            <BuyCredits />
            <div className="max-h-list overflow-y-auto border-t border-border">
              {data.recent.length === 0 ? (
                <p className="p-4 text-sm text-text-2">No activity yet.</p>
              ) : (
                <ul>
                  {data.recent.slice(0, ROWS).map((entry) => (
                    <li
                      key={entry.id}
                      className="flex items-center justify-between gap-3 border-b border-border px-4 py-2 last:border-b-0"
                    >
                      <span className="flex min-w-0 flex-col">
                        <span className="truncate text-sm text-text">{ledgerLabel(entry)}</span>
                        <span className="text-xs text-text-3">{shortDate(entry.at)}</span>
                      </span>
                      <span className="shrink-0 text-sm tabular-nums text-text">
                        {signedCredits(entry.amount)}
                      </span>
                    </li>
                  ))}
                </ul>
              )}
            </div>
          </>
        )}
      </PopoverContent>
    </Popover>
  );
}
