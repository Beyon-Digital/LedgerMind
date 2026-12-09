import type { ReactNode } from "react";

import { Banner } from "@astryxdesign/core/Banner";
import { Button } from "@astryxdesign/core/Button";
import { EmptyState } from "@astryxdesign/core/EmptyState";
import { Skeleton } from "@astryxdesign/core/Skeleton";
import { VStack } from "@astryxdesign/core/Stack";

import { errorMessage } from "@/lib/admin-api";

interface ErrorNoticeProps {
  error: unknown;
  title?: string;
  onRetry?: () => void;
}

/** Inline, specific error with a recovery action. Never a full-page banner. */
export function ErrorNotice({
  error,
  title = "Could not complete the request",
  onRetry,
}: ErrorNoticeProps) {
  return (
    <Banner
      status="error"
      title={title}
      description={errorMessage(error)}
      endContent={
        onRetry ? <Button label="Try again" variant="secondary" onClick={onRetry} /> : undefined
      }
      collapsible={false}
    />
  );
}

interface EmptyBlockProps {
  title: string;
  description?: string;
  action?: ReactNode;
  icon?: ReactNode;
}

/** One sentence and at most one action. */
export function EmptyBlock({ title, description, action, icon }: EmptyBlockProps) {
  return (
    <EmptyState title={title} description={description} actions={action} icon={icon} isCompact />
  );
}

export function PanelSkeleton({ lines = 3 }: { lines?: number }) {
  return (
    <VStack gap={2} aria-hidden="true">
      {Array.from({ length: lines }, (_, index) => (
        <Skeleton
          key={index}
          height="var(--spacing-5)"
          width={index === lines - 1 ? "60%" : "100%"}
          index={index}
        />
      ))}
    </VStack>
  );
}
