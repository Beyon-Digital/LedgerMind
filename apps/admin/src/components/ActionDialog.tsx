import { type FormEvent, type ReactNode, useId, useState } from "react";

import { Button } from "@astryxdesign/core/Button";
import { HStack, VStack } from "@astryxdesign/core/Stack";
import { Text } from "@astryxdesign/core/Text";
import { TextArea } from "@astryxdesign/core/TextArea";

import { useBreakpoint } from "@/lib/breakpoint";

import { ErrorNotice } from "./Feedback";
import { ResponsiveDialog } from "./ResponsiveDialog";

interface ActionDialogProps {
  title: string;
  description?: string;
  confirmLabel: string;
  /** Label of the dismiss button. Defaults to "Cancel". */
  dismissLabel?: string;
  /** Filled destructive styling is reserved for this final confirm button. */
  destructive?: boolean;
  /** Ask for a free-text reason; the confirm button stays disabled until one is typed. */
  requireReason?: boolean;
  reasonLabel?: string;
  isPending: boolean;
  error?: unknown;
  onConfirm: (reason: string) => void;
  onClose: () => void;
  children?: ReactNode;
}

/**
 * Confirmation. Mount it only while it is needed so its reason field starts empty each
 * time. Closing is blocked while the request is pending. A bottom sheet on phones.
 */
export function ActionDialog({
  title,
  description,
  confirmLabel,
  dismissLabel = "Cancel",
  destructive = false,
  requireReason = false,
  reasonLabel = "Reason",
  isPending,
  error,
  onConfirm,
  onClose,
  children,
}: ActionDialogProps) {
  const formId = useId();
  const phone = useBreakpoint() === "phone";
  const [reason, setReason] = useState("");
  const trimmed = reason.trim();
  const blocked = requireReason && trimmed.length === 0;

  const close = () => {
    if (!isPending) onClose();
  };
  const submit = (event?: FormEvent) => {
    event?.preventDefault();
    if (blocked || isPending) return;
    onConfirm(trimmed);
  };

  return (
    <ResponsiveDialog
      title={title}
      onClose={close}
      footer={
        <HStack gap={2} hAlign="end">
          <Button
            label={dismissLabel}
            variant="secondary"
            size={phone ? "lg" : "md"}
            onClick={close}
            isDisabled={isPending}
          />
          <Button
            label={confirmLabel}
            variant={destructive ? "destructive" : "primary"}
            size={phone ? "lg" : "md"}
            type="submit"
            form={formId}
            isDisabled={blocked}
            isLoading={isPending}
          />
        </HStack>
      }
    >
      <form onSubmit={submit} id={formId}>
        <VStack gap={4}>
          {description ? <Text type="body">{description}</Text> : null}
          {children}
          {requireReason ? (
            <TextArea
              label={reasonLabel}
              description="Recorded in the audit log."
              value={reason}
              onChange={setReason}
              rows={3}
              isRequired
              hasAutoFocus={!phone}
            />
          ) : null}
          {error ? <ErrorNotice error={error} /> : null}
        </VStack>
      </form>
    </ResponsiveDialog>
  );
}
