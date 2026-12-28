//! Where a document comes from on a phone: the camera, the photo library or
//! Files. One list of the three, used on the upload screen as it is and in a
//! sheet wherever a button attaches a document. Access to the camera is asked
//! for when "Take a photo" is pressed; a refusal is said in a sentence with a
//! way to Settings, and the other sources stay usable.

import React, { useCallback, useEffect, useRef, useState } from "react";
import { Linking, StyleSheet, View } from "react-native";
import {
  Button,
  IconChip,
  NText,
  Notice,
  PressableScale,
  Spinner,
  haptic,
  useTheme,
} from "@finops/ui-native";
import type { IconName } from "@finops/icons";

import {
  CaptureDenied,
  DocumentTooLarge,
  PhotoUnreadable,
  pickFrom,
  type DocumentSource,
  type PickedDocument,
} from "../lib/documents";
import { Sheet } from "./sheet";

const SOURCES: { source: DocumentSource; label: string; icon: IconName }[] = [
  { source: "camera", label: "Take a photo", icon: "image" },
  { source: "library", label: "Photo library", icon: "copy" },
  { source: "files", label: "Files", icon: "file" },
];

/** The likeliest source is the solid one, and comes first. */
const inOrder = (first: DocumentSource) =>
  [...SOURCES].sort(
    (a, b) => Number(b.source === first) - Number(a.source === first),
  );

type Problem =
  | { kind: "denied"; message: string }
  | { kind: "refused"; message: string };

export function DocumentSources({
  onPicked,
  disabled = false,
  first = "camera",
}: {
  onPicked: (document: PickedDocument) => void;
  disabled?: boolean;
  first?: DocumentSource;
}): React.JSX.Element {
  const { colors } = useTheme();
  const [opening, setOpening] = useState<DocumentSource | null>(null);
  const [problem, setProblem] = useState<Problem | null>(null);
  const busy = useRef(false);

  const open = async (source: DocumentSource) => {
    if (busy.current || disabled) return;
    busy.current = true;
    haptic.selection();
    setOpening(source);
    setProblem(null);
    try {
      const document = await pickFrom(source);
      if (document) onPicked(document);
    } catch (error) {
      setProblem(
        error instanceof CaptureDenied
          ? { kind: "denied", message: error.message }
          : {
              kind: "refused",
              message:
                error instanceof DocumentTooLarge ||
                error instanceof PhotoUnreadable
                  ? error.message
                  : "That didn’t open. Try again.",
            },
      );
    } finally {
      busy.current = false;
      setOpening(null);
    }
  };

  return (
    <View style={styles.sources}>
      {problem ? (
        <Notice
          tone={problem.kind === "denied" ? "warning" : "danger"}
          action={
            problem.kind === "denied" ? (
              <Button
                variant="secondary"
                size="sm"
                onPress={() => void Linking.openSettings()}
              >
                Open Settings
              </Button>
            ) : undefined
          }
        >
          {problem.message}
        </Notice>
      ) : null}
      {inOrder(first).map(({ source, label, icon }) => (
        <PressableScale
          key={source}
          scale="row"
          accessibilityRole="button"
          accessibilityLabel={label}
          accessibilityState={{ disabled: disabled || opening !== null }}
          disabled={disabled || opening !== null}
          onPress={() => void open(source)}
          style={[
            styles.source,
            {
              borderColor: colors.borderDefault,
              backgroundColor: colors.surfacePrimary,
              opacity: disabled ? 0.5 : 1,
            },
          ]}
        >
          <IconChip icon={icon} tone={source === first ? "solid" : "accent"} />
          <NText
            variant="strong"
            color={colors.textPrimary}
            style={styles.grow}
          >
            {label}
          </NText>
          {opening === source ? <Spinner /> : null}
        </PressableScale>
      ))}
    </View>
  );
}

/** A button's way to the three sources: `choose()` opens the sheet and settles
 * with the document, or with null when the sheet is closed. Render `sheet`
 * once in the screen. The sheet stays up while the camera or a picker is over
 * it, so backing out of one leaves the other sources a tap away. */
export function useDocumentSource(
  title = "Add a document",
  first: DocumentSource = "camera",
): {
  choose: () => Promise<PickedDocument | null>;
  sheet: React.JSX.Element;
} {
  const [open, setOpen] = useState(false);
  const settle = useRef<((document: PickedDocument | null) => void) | null>(
    null,
  );

  const finish = useCallback((document: PickedDocument | null) => {
    setOpen(false);
    settle.current?.(document);
    settle.current = null;
  }, []);

  // A screen that goes away while its sheet is open answers "nothing chosen",
  // so whatever waits on it is not left waiting.
  useEffect(
    () => () => {
      settle.current?.(null);
      settle.current = null;
    },
    [],
  );

  const choose = useCallback(
    () =>
      new Promise<PickedDocument | null>((resolve) => {
        settle.current?.(null);
        settle.current = resolve;
        setOpen(true);
      }),
    [],
  );

  return {
    choose,
    sheet: (
      <Sheet open={open} title={title} onClose={() => finish(null)}>
        {open ? <DocumentSources onPicked={finish} first={first} /> : null}
      </Sheet>
    ),
  };
}

const styles = StyleSheet.create({
  sources: { gap: 8, paddingBottom: 4 },
  source: {
    flexDirection: "row",
    alignItems: "center",
    gap: 12,
    minHeight: 60,
    paddingHorizontal: 12,
    paddingVertical: 8,
    borderWidth: 1,
    borderRadius: 14,
  },
  grow: { flex: 1, minWidth: 0 },
});
