import React, { useRef, useState } from "react";
import { BottomSheet, Group, Host } from "@expo/ui/swift-ui";
import {
  presentationBackground,
  presentationDetents,
  presentationDragIndicator,
  tint,
} from "@expo/ui/swift-ui/modifiers";

import { useTheme } from "../theme";

/** The system's own sheet (ADR-0015): its shape, its drag and its dimming, on
 * the app's colours. It takes no room where it is written. */
export function SystemSheet({
  open,
  onClose,
  fit = false,
  background,
  children,
}: {
  open: boolean;
  onClose: () => void;
  /** As tall as its content; otherwise half the screen, or all of it. */
  fit?: boolean;
  background: string;
  children: React.ReactNode;
}): React.JSX.Element | null {
  const { colors, resolved } = useTheme();
  // It mounts when first opened: a form full of pickers costs nothing.
  const used = useRef(false);
  if (open) used.current = true;
  // A drag puts the sheet away before the app is asked. When the app keeps it
  // open (a change is being sent), it is shown again.
  const wanted = useRef(open);
  wanted.current = open;
  const [showing, setShowing] = useState(0);
  if (!used.current) return null;
  return (
    <Host
      key={showing}
      colorScheme={resolved}
      style={{ position: "absolute", width: 0, height: 0 }}
    >
      <BottomSheet
        isPresented={open}
        fitToContents={fit}
        onIsPresentedChange={(presented) => {
          if (!presented) onClose();
        }}
        onDismiss={() => {
          if (wanted.current) setShowing((n) => n + 1);
        }}
      >
        <Group
          modifiers={[
            ...(fit ? [] : [presentationDetents(["medium", "large"])]),
            presentationDragIndicator("visible"),
            presentationBackground(background),
            tint(colors.accentDefault),
          ]}
        >
          {children}
        </Group>
      </BottomSheet>
    </Host>
  );
}
