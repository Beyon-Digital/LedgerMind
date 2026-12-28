//! The lines of a bill or an order in their wizard: a short list with one Add,
//! and one line open at a time in a sheet of its own.

import React, { useRef, useState } from "react";
import { StyleSheet, View } from "react-native";
import {
  Button,
  Card,
  Kv,
  ListRow,
  NText,
  useLargeText,
  useTheme,
} from "@finops/ui-native";

import { Sheet } from "../../components/sheet";

interface Row {
  rowId: number;
}

/** Which line is open, and what happens to it. A line nobody wrote anything on
 * is dropped when its sheet closes. */
export function useLineEditor<L extends Row>({
  lines,
  onLines,
  blank,
  untouched,
  wrong,
}: {
  lines: readonly L[];
  onLines: (change: (lines: L[]) => L[]) => void;
  /** A new line, with an id no other line has. */
  blank: () => L;
  untouched: (line: L) => boolean;
  /** Something on the line is missing or cannot be sent. */
  wrong: (line: L) => boolean;
}) {
  const [openId, setOpenId] = useState<number | null>(null);
  /** The line whose Done was refused: its mistakes show. */
  const [checkedId, setCheckedId] = useState<number | null>(null);
  const line = lines.find(({ rowId }) => rowId === openId) ?? null;
  const remove = (rowId: number) => {
    onLines((all) => all.filter((l) => l.rowId !== rowId));
    setOpenId(null);
  };
  const close = () => {
    if (line && untouched(line)) remove(line.rowId);
    else setOpenId(null);
  };
  return {
    line,
    number: lines.findIndex(({ rowId }) => rowId === openId) + 1,
    checked: line !== null && line.rowId === checkedId,
    open: setOpenId,
    /** Opens a line with its mistakes showing. */
    fix: (rowId: number) => {
      setCheckedId(rowId);
      setOpenId(rowId);
    },
    add: () => {
      const next = blank();
      onLines((all) => [...all, next]);
      setOpenId(next.rowId);
    },
    remove,
    close,
    done: () => {
      if (line && wrong(line)) setCheckedId(line.rowId);
      else close();
    },
  };
}

export interface LineRow {
  rowId: number;
  title: string;
  detail: string;
  amount: string | null;
  /** Marked in words once the step was tried. */
  unfinished: boolean;
}

export function LineList({
  rows,
  totalLabel,
  total,
  error,
  locked,
  onOpen,
  onAdd,
}: {
  rows: readonly LineRow[];
  totalLabel: string;
  total: string | null;
  error?: string | null;
  locked: boolean;
  onOpen: (rowId: number) => void;
  onAdd: () => void;
}): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <View style={styles.list}>
      {rows.length > 0 ? (
        <Card style={styles.card}>
          {rows.map((row) => (
            <ListRow
              key={row.rowId}
              title={row.title}
              subtitle={row.detail}
              amount={row.amount ?? undefined}
              status={
                row.unfinished
                  ? { label: "Not finished", tone: "warning" }
                  : undefined
              }
              onPress={() => onOpen(row.rowId)}
            />
          ))}
          {total ? <Kv label={totalLabel} value={total} /> : null}
        </Card>
      ) : null}
      {error ? (
        <NText
          variant="small"
          color={colors.dangerDefault}
          accessibilityRole="alert"
        >
          {error}
        </NText>
      ) : null}
      <Button
        block
        variant="secondary"
        icon="plus"
        disabled={locked}
        onPress={onAdd}
      >
        Add line
      </Button>
    </View>
  );
}

/** One line's fields. */
export function LineSheet<L extends Row>({
  line,
  number,
  locked,
  onRemove,
  onClose,
  onDone,
  children,
}: {
  line: L | null;
  number: number;
  locked: boolean;
  onRemove: (rowId: number) => void;
  onClose: () => void;
  onDone: () => void;
  children: (line: L, number: number) => React.ReactNode;
}): React.JSX.Element {
  // The last line stays in the sheet while it slides away.
  const last = useRef<{ line: L; number: number } | null>(null);
  if (line) last.current = { line, number };
  const shown = last.current;
  return (
    <Sheet
      open={line !== null}
      title={`Line ${shown?.number ?? number}`}
      onClose={onClose}
      footer={
        <>
          {shown && !locked ? (
            <Button
              variant="ghost"
              icon="close"
              onPress={() => onRemove(shown.line.rowId)}
            >
              Remove
            </Button>
          ) : null}
          <Button onPress={locked ? onClose : onDone}>
            {locked ? "Close" : "Done"}
          </Button>
        </>
      }
    >
      {shown ? children(shown.line, shown.number) : null}
    </Sheet>
  );
}

/** Two short fields that are read together. Large text puts one under the
 * other. */
export function Pair({
  children,
}: {
  children: [React.ReactNode, React.ReactNode];
}): React.JSX.Element {
  const large = useLargeText();
  return (
    <View style={large ? null : styles.pair}>
      <View style={large ? null : styles.half}>{children[0]}</View>
      <View style={large ? null : styles.half}>{children[1]}</View>
    </View>
  );
}

const styles = StyleSheet.create({
  list: { gap: 14 },
  card: { paddingVertical: 6 },
  pair: { flexDirection: "row", gap: 12 },
  half: { flex: 1, minWidth: 0 },
});
