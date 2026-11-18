import { type FormEvent, type ReactNode, useId } from "react";

import { Button } from "@astryxdesign/core/Button";
import { HStack, VStack } from "@astryxdesign/core/Stack";

import { useBreakpoint } from "@/lib/breakpoint";

import { ErrorNotice } from "./Feedback";
import { ResponsiveDialog } from "./ResponsiveDialog";

interface FormDialogProps {
  title: string;
  subtitle?: string;
  submitLabel: string;
  isPending: boolean;
  error?: unknown;
  /** Keeps the submit button inert (aria-disabled) until the form is complete. */
  isSubmitDisabled?: boolean;
  /** Called only when the form is submitted and nothing is pending. */
  onSubmit: () => void;
  onClose: () => void;
  children: ReactNode;
}

/**
 * Modal form on desktop, bottom sheet on phones. Single column, inline server error,
 * and one primary action in a pinned footer.
 */
export function FormDialog({
  title,
  subtitle,
  submitLabel,
  isPending,
  error,
  isSubmitDisabled = false,
  onSubmit,
  onClose,
  children,
}: FormDialogProps) {
  const formId = useId();
  const phone = useBreakpoint() === "phone";
  const close = () => {
    if (!isPending) onClose();
  };
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (!isPending && !isSubmitDisabled) onSubmit();
  };
  return (
    <ResponsiveDialog
      title={title}
      subtitle={subtitle}
      onClose={close}
      footer={
        <HStack gap={2} hAlign="end">
          <Button
            label="Cancel"
            variant="secondary"
            size={phone ? "lg" : "md"}
            onClick={close}
            isDisabled={isPending}
          />
          <Button
            label={submitLabel}
            variant="primary"
            size={phone ? "lg" : "md"}
            type="submit"
            form={formId}
            isDisabled={isSubmitDisabled}
            isLoading={isPending}
          />
        </HStack>
      }
    >
      <form id={formId} onSubmit={submit} noValidate>
        <VStack gap={4}>
          {children}
          {error ? <ErrorNotice error={error} /> : null}
        </VStack>
      </form>
    </ResponsiveDialog>
  );
}
