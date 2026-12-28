//! The lines of a form as a list: a row for each with what it comes to, one
//! Add, and the sheet that changes one. The amounts are written by the caller.

import React from "react";
import { View } from "react-native";
import { Button, CardShell, Kv, ListRow } from "@finops/ui-native";

import { Sheet } from "../../components/sheet";

export interface FormLine {
  key: string | number;
  title: string;
  /** Quantity and price in words. */
  detail: string;
  /** `null` until its numbers can be read. */
  amount: string | null;
  /** What still has to be put right, shown in place of the detail. */
  problem?: string;
}

export function FormLines({
  lines,
  onOpen,
  onAdd,
  disabled,
  total,
}: {
  lines: readonly FormLine[];
  onOpen: (index: number) => void;
  onAdd: () => void;
  disabled?: boolean;
  total: { label: string; value: string } | null;
}): React.JSX.Element {
  return (
    <View style={{ gap: 14 }}>
      {lines.length > 0 ? (
        <CardShell>
          {lines.map((line, index) => (
            <ListRow
              key={line.key}
              icon={line.problem ? "warning" : undefined}
              iconTone="danger"
              title={line.title}
              subtitle={line.problem ?? line.detail}
              amount={line.amount ?? undefined}
              onPress={() => onOpen(index)}
            />
          ))}
        </CardShell>
      ) : null}
      <Button
        block
        variant="secondary"
        icon="plus"
        disabled={disabled}
        onPress={onAdd}
      >
        Add line
      </Button>
      {total && lines.length > 0 ? (
        <Kv label={total.label} value={total.value} />
      ) : null}
    </View>
  );
}

/** One line's fields. What is typed is in the form at once, so putting the
 * sheet away loses nothing. */
export function LineSheet({
  open,
  title,
  onClose,
  onDone,
  onRemove,
  children,
}: {
  open: boolean;
  title: string;
  onClose: () => void;
  onDone: () => void;
  /** Left out when it is the only line. */
  onRemove?: () => void;
  children: React.ReactNode;
}): React.JSX.Element {
  return (
    <Sheet
      open={open}
      title={title}
      onClose={onClose}
      footer={
        <>
          {onRemove ? (
            <Button variant="ghost" onPress={onRemove}>
              Remove
            </Button>
          ) : null}
          <Button style={{ flex: 1 }} onPress={onDone}>
            Done
          </Button>
        </>
      }
    >
      {children}
    </Sheet>
  );
}
