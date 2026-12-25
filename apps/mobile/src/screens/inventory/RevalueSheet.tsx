//! Changing what an item's stock is worth without changing how much there is.

import React, { useState } from "react";
import { View } from "react-native";
import { useQueryClient } from "@tanstack/react-query";
import { formatAmount } from "@finops/api-client";
import { FormField, Kv, Notice, TextField } from "@finops/ui-native";

import {
  CommandSheet,
  ReasonAndDate,
  today,
} from "../../components/command-sheet";
import { SearchPicker } from "../../components/search-picker";
import { useBaseCurrency } from "../../lib/base-currency";
import { trimZeros } from "../../lib/items";
import { workspaceKeys } from "../../lib/query";
import { isPositive, revaluation, revalueStock } from "../../lib/stock-moves";
import type { InventoryItemRow, StockBalanceRow } from "../../lib/workbench";
import { useSalesCommand } from "../sales/parts";
import { useSetup } from "./StockMoves";

/** The longest reason the server keeps on an adjustment. */
const ADJUST_REASON_MAX = 200;

const keyOf = (row: StockBalanceRow) =>
  `${row.warehouse_id}:${row.location_id ?? ""}`;

export function RevalueSheet({
  item,
  balances,
  warehouseName,
  open,
  onClose,
}: {
  item: InventoryItemRow;
  balances: readonly StockBalanceRow[];
  warehouseName: (id: string) => string;
  open: boolean;
  onClose: () => void;
}): React.JSX.Element {
  const client = useQueryClient();
  const base = useBaseCurrency();
  const { tenant, bookId, defaults } = useSetup();
  const [where, setWhere] = useState("");
  const [amount, setAmount] = useState("");
  const [reason, setReason] = useState("");
  const [date, setDate] = useState(() => today());

  const held = balances.filter((row) => isPositive(row.qty_physical));
  const row =
    held.find((entry) => keyOf(entry) === where) ??
    (held.length === 1 ? held[0] : undefined);
  const account = defaults?.accounts.stock_adjustment ?? null;
  const result = row ? revaluation(amount, row.value) : { problem: null };
  const outcome = "change" in result ? result : null;

  const command = useSalesCommand({
    prefix: "stock-value",
    run: (key) =>
      revalueStock(
        {
          item_id: item.item_id,
          warehouse_id: row!.warehouse_id,
          location_id: row!.location_id,
          value_delta: outcome!.change,
          offset_account_number: account!.account_number,
          accounting_date: date,
          book_id: bookId!,
          reason: reason.trim(),
          expected_balance_version: row!.row_version,
        },
        key,
      ),
    fallback: "The stock’s value was not changed.",
    success: "Stock value changed",
    onDone: () => {
      setAmount("");
      setReason("");
      onClose();
      return client.invalidateQueries({
        queryKey: workspaceKeys.tenant(tenant),
      });
    },
  });

  return (
    <CommandSheet
      open={open}
      title={`Change the value of ${item.name}`}
      confirm="Post change"
      command={command}
      ready={
        bookId !== null &&
        account !== null &&
        outcome !== null &&
        reason.trim() !== ""
      }
      onClose={onClose}
    >
      {(locked) => (
        <>
          {defaults && !account ? (
            <Notice tone="warning">
              No stock adjustment account is set. Set it on the web.
            </Notice>
          ) : null}
          {held.length > 1 ? (
            <SearchPicker
              label="Where"
              placeholder="Choose a warehouse"
              value={where}
              disabled={locked}
              options={held.map((entry) => ({
                value: keyOf(entry),
                label: warehouseName(entry.warehouse_id),
                subtitle: formatAmount(entry.value, base),
              }))}
              onChange={setWhere}
            />
          ) : null}
          <FormField label="Change in value">
            <TextField
              accessibilityLabel="Change in value"
              keyboardType="numbers-and-punctuation"
              editable={!locked}
              value={amount}
              onChangeText={setAmount}
            />
          </FormField>
          {"problem" in result && result.problem ? (
            <Notice tone="warning">{result.problem}</Notice>
          ) : null}
          {row ? (
            <View>
              <Kv
                label="On hand"
                value={`${trimZeros(row.qty_physical)} ${item.base_uom}`}
              />
              <Kv label="Value now" value={formatAmount(row.value, base)} />
              {outcome ? (
                <Kv
                  label="Value after"
                  value={formatAmount(outcome.after, base)}
                />
              ) : null}
            </View>
          ) : null}
          <ReasonAndDate
            reason={reason}
            onReason={setReason}
            date={date}
            onDate={setDate}
            locked={locked}
            maxLength={ADJUST_REASON_MAX}
          />
        </>
      )}
    </CommandSheet>
  );
}
