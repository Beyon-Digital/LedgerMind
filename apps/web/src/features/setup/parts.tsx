//! Small pieces the setup screens share.

import { Button, InlineError, Skeleton } from "@finops/ui/primitives";

export function Loading({ label }: { label: string }): React.JSX.Element {
  return (
    <div role="status" aria-label={label} className="flex flex-col gap-2">
      <Skeleton className="h-12 w-full" />
      <Skeleton className="h-12 w-full" />
      <Skeleton className="h-12 w-full" />
    </div>
  );
}

export function LoadFailed({
  message,
  onRetry,
}: {
  message: string;
  onRetry: () => void;
}): React.JSX.Element {
  return (
    <InlineError
      message={message}
      action={
        <Button size="compact" onClick={onRetry}>
          Try again
        </Button>
      }
    />
  );
}

/** "1 account", "12 accounts". */
export const counted = (count: number, one: string, many = `${one}s`): string =>
  `${count} ${count === 1 ? one : many}`;
