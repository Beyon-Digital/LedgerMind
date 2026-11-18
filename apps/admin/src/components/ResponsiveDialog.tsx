import { type ReactNode, useEffect, useRef, useState } from "react";

import { BottomSheet } from "@astryxdesign/core/BottomSheet";
import { Dialog, DialogHeader } from "@astryxdesign/core/Dialog";
import { Heading } from "@astryxdesign/core/Heading";
import { Layout, LayoutContent, LayoutFooter } from "@astryxdesign/core/Layout";
import { VStack } from "@astryxdesign/core/Stack";
import { Text } from "@astryxdesign/core/Text";

import { useBreakpoint } from "@/lib/breakpoint";
import { prefersReducedMotion } from "@/lib/motion";

interface ResponsiveDialogProps {
  title: string;
  subtitle?: string;
  /** Called for every dismissal: scrim, Escape, close button or swipe. */
  onClose: () => void;
  footer: ReactNode;
  /** Modal width in px on tablet and desktop. Phones always get a full-width sheet. */
  width?: number;
  children: ReactNode;
}

/** How long the exit animation runs, from the theme's longest duration token. */
function exitDelayMs(): number {
  if (prefersReducedMotion()) return 0;
  const raw = getComputedStyle(document.documentElement).getPropertyValue("--duration-medium-max");
  const value = Number.parseFloat(raw);
  return Number.isFinite(value) ? (raw.trim().endsWith("ms") ? value : value * 1000) : 200;
}

/**
 * Keeps the overlay mounted while it plays its exit animation, then reports the close, and
 * hands keyboard focus back to whatever opened it. Dismissals made inside the overlay
 * (Escape, scrim, close button, swipe) all go through here.
 */
function useAnimatedClose(onClose: () => void) {
  const [isOpen, setOpen] = useState(true);
  // Read during the first render, before the overlay moves focus into itself.
  const [opener] = useState(() => document.activeElement);
  const closing = useRef(false);
  const timer = useRef<number | undefined>(undefined);

  useEffect(() => {
    return () => {
      window.clearTimeout(timer.current);
      if (opener instanceof HTMLElement && opener.isConnected)
        opener.focus({ preventScroll: true });
    };
  }, [opener]);

  const dismiss = () => {
    if (closing.current) return;
    closing.current = true;
    const delay = exitDelayMs();
    // Astryx's Dialog and BottomSheet close instantly, so the exit is played here: the
    // topmost open layer gets data-exiting, which admin-theme.css fades out.
    const layers = document.querySelectorAll("dialog[open]");
    if (delay > 0) layers[layers.length - 1]?.setAttribute("data-exiting", "");
    timer.current = window.setTimeout(() => {
      setOpen(false);
      onClose();
    }, delay);
  };
  return { isOpen, dismiss };
}

/**
 * A centered modal on tablet and desktop, an Astryx bottom sheet on phones.
 * The footer stays pinned so the primary action is always reachable.
 */
export function ResponsiveDialog({
  title,
  subtitle,
  onClose,
  footer,
  width = 480,
  children,
}: ResponsiveDialogProps) {
  const layout = useBreakpoint();
  const { isOpen, dismiss } = useAnimatedClose(onClose);

  if (layout === "phone") {
    return (
      <BottomSheet
        isOpen={isOpen}
        onOpenChange={(open) => (open ? undefined : dismiss())}
        label={title}
        purpose="form"
        height="tall"
      >
        <div className="sheet-body">
          <VStack gap={1}>
            <Heading level={2}>{title}</Heading>
            {subtitle ? <Text type="supporting">{subtitle}</Text> : null}
          </VStack>
          <div className="sheet-content">{children}</div>
          <div className="sheet-footer">{footer}</div>
        </div>
      </BottomSheet>
    );
  }

  return (
    <Dialog
      isOpen={isOpen}
      onOpenChange={(open) => (open ? undefined : dismiss())}
      purpose="form"
      width={width}
    >
      <Layout
        header={<DialogHeader title={title} subtitle={subtitle} onOpenChange={() => dismiss()} />}
        content={<LayoutContent>{children}</LayoutContent>}
        footer={<LayoutFooter>{footer}</LayoutFooter>}
      />
    </Dialog>
  );
}
