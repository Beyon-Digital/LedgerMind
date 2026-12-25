import React, { useState } from "react";
import {
  StyleSheet,
  View,
  useWindowDimensions,
  type StyleProp,
  type ViewStyle,
} from "react-native";
import { breakpoints } from "@finops/design-tokens";

import { NIcon, NText } from "../atoms";
import { PressableScale } from "../motion";
import { useTheme } from "../theme";
import { Checkbox, type CheckedState } from "./checkbox";
import { useControllable } from "./use-controllable";
import { useLargeText } from "../access";

export type TableSort = "ascending" | "descending" | "none";

export interface RecordColumn<Row> {
  id: string;
  label: string;
  /** Text already formatted. A figure is never animated. */
  cell: (row: Row) => string | null | undefined;
  /** A node in place of the text on a wide table, for example a `Badge`. */
  render?: (row: Row) => React.ReactNode;
  /** A figure: right aligned, tabular numerals, never wrapped or cut. */
  numeric?: boolean;
  /** Share of the width on a wide table. Default 1, a figure 1.5. */
  flex?: number;
  /** Which way this column orders the rows now. Used with `onSort`. */
  sort?: TableSort;
  /** Asks for this column's order to change; the caller re-reads the rows. */
  onSort?: () => void;
}

export interface RecordTableProps<Row> {
  accessibilityLabel: string;
  /** The first column names the record. */
  columns: readonly RecordColumn<Row>[];
  rows: readonly Row[];
  rowId: (row: Row) => string;
  onPressRow?: (row: Row) => void;
  /** Makes rows choosable; `useRowSelection` holds the state. */
  selection?: RowSelection<string>;
  /** Draws columns or stacked rows whatever the width. Default: by width. */
  layout?: "columns" | "stacked";
  style?: StyleProp<ViewStyle>;
}

/** Whether there is room for columns: a tablet, or a phone's width on none. */
export function useWideLayout(): boolean {
  return useWindowDimensions().width >= breakpoints.mediumMin;
}

/** The web `Table` on native. With room it is a table: headings, columns that
 * line up, figures on the right. On a phone a table would wrap or cut its
 * figures, so each record is a row of its own: its name, the figure beside it,
 * and the rest underneath. */
export function RecordTable<Row>({
  accessibilityLabel,
  columns,
  rows,
  rowId,
  onPressRow,
  selection,
  layout,
  style,
}: RecordTableProps<Row>): React.JSX.Element {
  const { colors } = useTheme();
  const wide = useWideLayout();
  const large = useLargeText();
  // Columns have no room for large text: the rows stack instead.
  const inColumns = layout ? layout === "columns" : wide && !large;
  const rule = { borderBottomColor: colors.borderDefault };
  // On a wide table a column with nothing in it only takes room from the rest.
  const shown = columns.filter(
    (column, index) =>
      index === 0 ||
      column.render !== undefined ||
      column.onSort !== undefined ||
      rows.length === 0 ||
      rows.some((row) => column.cell(row)),
  );
  const [first, ...rest] = columns;
  const figure = rest.find((column) => column.numeric);
  const under = rest.filter((column) => column !== figure);

  const described = (row: Row) =>
    columns
      .map((column, index) => {
        const text = column.cell(row);
        return text ? (index === 0 ? text : `${column.label} ${text}`) : null;
      })
      .filter(Boolean)
      .join(", ");

  const content = (row: Row) =>
    inColumns ? (
      shown.map((column, index) => (
        <View
          key={column.id}
          style={[
            styles.cell,
            { flex: widthOf(column) },
            column.numeric && styles.end,
          ]}
        >
          {column.render ? (
            column.render(row)
          ) : (
            <NText
              variant={index === 0 ? "strong" : "body"}
              color={index === 0 ? colors.textPrimary : colors.textSecondary}
              numberOfLines={1}
              style={column.numeric ? styles.figure : undefined}
              adjustsFontSizeToFit={column.numeric}
            >
              {column.cell(row) ?? ""}
            </NText>
          )}
        </View>
      ))
    ) : (
      <>
        <View style={styles.stack}>
          <NText variant="strong" color={colors.textPrimary} numberOfLines={2}>
            {first?.cell(row) ?? ""}
          </NText>
          <NText variant="small" color={colors.textSecondary} numberOfLines={2}>
            {under
              .map((column) => column.cell(row))
              // A dash holds a column's place; in a sentence it says nothing.
              .filter((text) => text && text !== "—")
              .join(" · ")}
          </NText>
          {figure && large ? <Figure text={figure.cell(row)} /> : null}
        </View>
        {figure && !large ? <Figure text={figure.cell(row)} /> : null}
      </>
    );

  return (
    <View accessibilityLabel={accessibilityLabel} style={style}>
      {inColumns || selection ? (
        <View style={[styles.head, rule]}>
          {selection ? (
            <Checkbox
              checked={selection.headChecked}
              onCheckedChange={selection.toggleAll}
              accessibilityLabel="Select all rows"
            />
          ) : null}
          {inColumns
            ? shown.map((column) => (
                <View
                  key={column.id}
                  style={[
                    styles.cell,
                    { flex: widthOf(column) },
                    column.numeric && styles.end,
                  ]}
                >
                  <Heading column={column} />
                </View>
              ))
            : null}
        </View>
      ) : null}
      {rows.map((row) => {
        const id = rowId(row);
        const selected = selection?.isSelected(id) ?? false;
        return (
          <View
            key={id}
            style={[
              styles.row,
              rule,
              selected && { backgroundColor: colors.surfaceSecondary },
            ]}
          >
            {selection ? (
              <Checkbox
                checked={selected}
                onCheckedChange={(next) => selection.toggle(id, next)}
                accessibilityLabel={`Select ${first?.cell(row) ?? id}`}
              />
            ) : null}
            {onPressRow ? (
              <PressableScale
                scale="row"
                accessibilityRole="button"
                accessibilityLabel={described(row)}
                onPress={() => onPressRow(row)}
                style={styles.body}
              >
                {content(row)}
              </PressableScale>
            ) : (
              <View
                accessible
                accessibilityLabel={described(row)}
                style={styles.body}
              >
                {content(row)}
              </View>
            )}
          </View>
        );
      })}
    </View>
  );
}

/** A row's one figure. It keeps its size as long as it fits its place, and is
 * never cut. */
function Figure({ text }: { text?: string | null }): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <NText
      variant="strong"
      color={colors.textPrimary}
      style={styles.figure}
      adjustsFontSizeToFit
    >
      {text ?? ""}
    </NText>
  );
}

/** A figure gets more room than words: it is never cut, and one that had to
 * shrink would no longer line up with the others. */
const widthOf = <Row,>(column: RecordColumn<Row>): number =>
  column.flex ?? (column.numeric ? 1.5 : 1);

function Heading<Row>({
  column,
}: {
  column: RecordColumn<Row>;
}): React.JSX.Element {
  const { colors } = useTheme();
  const sort = column.sort ?? "none";
  const text = (
    <NText
      variant="small"
      numberOfLines={1}
      accessibilityRole={column.onSort ? undefined : "header"}
      color={
        column.onSort && sort !== "none"
          ? colors.textPrimary
          : colors.textSecondary
      }
      style={styles.heading}
    >
      {column.label}
    </NText>
  );
  if (!column.onSort) return text;
  return (
    <PressableScale
      accessibilityRole="button"
      accessibilityLabel={`${column.label}, ${
        sort === "none" ? "not sorted" : `sorted ${sort}`
      }`}
      onPress={column.onSort}
      style={[styles.sort, column.numeric && styles.reversed]}
    >
      {text}
      {sort === "none" ? null : (
        <View
          style={sort === "ascending" ? styles.up : undefined}
          testID={`sort-${sort}`}
        >
          <NIcon name="chevron-down" size={14} color={colors.textPrimary} />
        </View>
      )}
    </PressableScale>
  );
}

export interface RowSelectionOptions<Id extends string> {
  /** The chosen ids, when the caller holds them. */
  selected?: ReadonlySet<Id>;
  /** The ids chosen at first, when the hook holds them. */
  defaultSelected?: Iterable<Id>;
  onSelectedChange?: (selected: ReadonlySet<Id>) => void;
}

export interface RowSelection<Id extends string> {
  selected: ReadonlySet<Id>;
  isSelected: (id: Id) => boolean;
  /** Choose or drop one row. */
  toggle: (id: Id, checked: boolean) => void;
  /** All, some or none of the listed rows are chosen. */
  headChecked: CheckedState;
  /** Choose or drop every listed row. Rows chosen on another page are kept. */
  toggleAll: (checked: boolean) => void;
  clear: () => void;
}

/** The state behind a selectable table, by the web hook's rules: `ids` are the
 * rows on screen now, and the header box answers for those only. */
export function useRowSelection<Id extends string>(
  ids: readonly Id[],
  options: RowSelectionOptions<Id> = {},
): RowSelection<Id> {
  const [initial] = useState<ReadonlySet<Id>>(
    () => new Set(options.defaultSelected ?? []),
  );
  const [selected, setSelected] = useControllable<ReadonlySet<Id>>(
    options.selected,
    initial,
    options.onSelectedChange,
  );
  const here = ids.filter((id) => selected.has(id)).length;
  return {
    selected,
    isSelected: (id) => selected.has(id),
    toggle: (id, checked) => {
      if (selected.has(id) === checked) return;
      const next = new Set(selected);
      if (checked) next.add(id);
      else next.delete(id);
      setSelected(next);
    },
    headChecked:
      ids.length > 0 && here === ids.length
        ? true
        : here > 0
          ? "indeterminate"
          : false,
    toggleAll: (checked) => {
      const next = new Set(selected);
      for (const id of ids) {
        if (checked) next.add(id);
        else next.delete(id);
      }
      setSelected(next);
    },
    clear: () => {
      if (selected.size > 0) setSelected(new Set());
    },
  };
}

const styles = StyleSheet.create({
  head: {
    flexDirection: "row",
    alignItems: "center",
    gap: 12,
    minHeight: 44,
    borderBottomWidth: 1,
  },
  row: {
    flexDirection: "row",
    alignItems: "center",
    gap: 12,
    borderBottomWidth: 1,
  },
  body: {
    flex: 1,
    minWidth: 0,
    flexDirection: "row",
    alignItems: "center",
    gap: 12,
    minHeight: 52,
    paddingVertical: 6,
  },
  cell: { minWidth: 0 },
  stack: { flex: 1, minWidth: 0, gap: 2 },
  end: { alignItems: "flex-end" },
  figure: { fontVariant: ["tabular-nums"], textAlign: "right" },
  heading: { fontWeight: "500" },
  sort: { flexDirection: "row", alignItems: "center", gap: 4, minHeight: 44 },
  reversed: { flexDirection: "row-reverse" },
  up: { transform: [{ rotate: "180deg" }] },
});
