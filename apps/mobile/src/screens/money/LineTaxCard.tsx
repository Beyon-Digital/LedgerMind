//! The tax of a draft invoice's lines on the phone (roadmap Phase 5c,
//! requirements 8.1 and 8.4): for each line its code and rates in words, its
//! tax and how it was settled as text with an icon, and, for a line the books
//! could not settle, the candidates as a choice list with one button to save
//! the pick. Override with a reason, the place of supply and the tax date are
//! web-only, and the card says so where they would be needed.

import React, { useState } from "react";
import { StyleSheet, View } from "react-native";
import {
  Button,
  Choice,
  DataCard,
  Divider,
  NIcon,
  NText,
  useTheme,
  Beside,
} from "@finops/ui-native";

import { SearchPicker } from "../../components/search-picker";
import type { LineTaxRow, TaxView } from "./lineTaxView";
import { Money } from "./shared";
import type { CreditView, TaxCharge } from "../../lib/india-tax";

/** As many codes as can be read at a glance; more are searched. */
const FEW = 7;

export function LineTaxCard({
  view,
  currency,
  loading,
  error,
  onRetry,
  savingLineId,
  disabled,
  onSave,
  onCredit,
}: {
  /** What the books settled; `null` while it has not arrived. */
  view: TaxView | null;
  currency: string;
  loading: boolean;
  error: string | null;
  onRetry: () => void;
  /** The line whose choice is being saved. */
  savingLineId: string | null;
  /** The figures are being refreshed, so nothing can be saved from them. */
  disabled: boolean;
  onSave: (row: LineTaxRow, code: string) => void;
  /** Claim a line's GST, or leave it to the rules again. */
  onCredit?: (row: LineTaxRow) => void;
}): React.JSX.Element | null {
  const { colors } = useTheme();
  const [picked, setPicked] = useState<Record<string, string>>({});

  if (!loading && !error && !view?.rows.length && !view?.charges) return null;

  return (
    <DataCard
      icon="tax"
      title="Tax"
      subtitle={view?.taxDate ?? undefined}
      loading={loading}
      error={error ? { message: error } : null}
      onRetry={onRetry}
    >
      <View>
        {view?.place ? (
          <NText
            variant="small"
            color={colors.textSecondary}
            style={styles.place}
          >
            {view.place}
          </NText>
        ) : null}
        {view?.rows.map((row, index) => (
          <View
            key={row.lineId}
            accessibilityLabel={`Tax for line ${row.ordinal}`}
          >
            {index > 0 ? <Divider /> : null}
            <View style={styles.row}>
              <NText
                variant="caption"
                color={colors.textTertiary}
                numberOfLines={1}
              >
                Line {row.ordinal}: {row.description}
              </NText>
              <Beside
                align="center"
                end={
                  row.unresolved ? null : (
                    <Money
                      amount={row.tax}
                      currency={currency}
                      variant="smallMedium"
                    />
                  )
                }
              >
                <NText variant="strong" color={colors.textPrimary}>
                  {row.heading}
                </NText>
                {row.rates ? (
                  <NText variant="small" color={colors.textSecondary}>
                    {row.rates}
                  </NText>
                ) : null}
              </Beside>
              {row.source ? (
                <View style={styles.sourceRow}>
                  <NIcon
                    name={row.source.icon}
                    size={16}
                    color={
                      row.unresolved
                        ? colors.warningDefault
                        : colors.textSecondary
                    }
                  />
                  <NText
                    variant="small"
                    color={
                      row.unresolved
                        ? colors.warningDefault
                        : colors.textSecondary
                    }
                    style={{ flex: 1 }}
                  >
                    {row.source.label}
                  </NText>
                </View>
              ) : null}
              {row.reason ? (
                <NText variant="small" color={colors.textSecondary}>
                  Reason: {row.reason}
                </NText>
              ) : null}
              {row.notes.map((note) => (
                <NText key={note} variant="small" color={colors.textTertiary}>
                  {note}
                </NText>
              ))}
              {row.credit ? (
                <LineCredit
                  row={row}
                  credit={row.credit}
                  disabled={disabled}
                  onPress={onCredit}
                />
              ) : null}
              {row.unresolved ? (
                <UnresolvedChoice
                  row={row}
                  picked={picked[row.lineId] ?? null}
                  onPick={(code) =>
                    setPicked((prev) => ({ ...prev, [row.lineId]: code }))
                  }
                  saving={savingLineId === row.lineId}
                  disabled={disabled || savingLineId !== null}
                  onSave={onSave}
                />
              ) : null}
            </View>
          </View>
        ))}
        {view?.charges ? (
          <>
            {view.rows.length > 0 ? <Divider /> : null}
            <TaxCharges charges={view.charges} currency={currency} />
          </>
        ) : null}
      </View>
    </DataCard>
  );
}

/** Whether the line's GST is claimed, why not, and the way to change it. */
function LineCredit({
  row,
  credit,
  disabled,
  onPress,
}: {
  row: LineTaxRow;
  credit: CreditView;
  disabled: boolean;
  onPress?: (row: LineTaxRow) => void;
}): React.JSX.Element {
  const { colors } = useTheme();
  const tone = credit.unclaimed ? colors.warningDefault : colors.textSecondary;
  return (
    <View style={styles.credit}>
      <View style={styles.sourceRow}>
        <NIcon
          name={credit.unclaimed ? "warning" : "check"}
          size={16}
          color={tone}
        />
        <NText variant="smallMedium" color={tone} style={{ flex: 1 }}>
          {credit.label}
        </NText>
      </View>
      {credit.why ? (
        <NText variant="small" color={colors.textSecondary}>
          {credit.why}
        </NText>
      ) : null}
      {credit.change && onPress ? (
        <Button
          size="sm"
          variant="secondary"
          disabled={disabled}
          accessibilityLabel={
            credit.change === "claim"
              ? `Claim the GST of line ${row.ordinal}`
              : `Stop claiming the GST of line ${row.ordinal}`
          }
          onPress={() => onPress(row)}
        >
          {credit.change === "claim" ? "Claim it" : "Undo"}
        </Button>
      ) : null}
    </View>
  );
}

/** Reverse charge, TDS and TCS: a name, what it comes to, and why. */
export function TaxCharges({
  charges,
  currency,
}: {
  charges: readonly TaxCharge[];
  currency: string;
}): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <View style={styles.row}>
      {charges.map((charge) => (
        <View key={charge.label}>
          <Beside
            align="center"
            end={
              charge.amount ? (
                <Money
                  amount={charge.amount}
                  currency={currency}
                  variant="smallMedium"
                />
              ) : null
            }
          >
            <NText variant="smallMedium" color={colors.textPrimary}>
              {charge.label}
            </NText>
          </Beside>
          {charge.note ? (
            <NText variant="small" color={colors.textSecondary}>
              {charge.note}
            </NText>
          ) : null}
        </View>
      ))}
    </View>
  );
}

function UnresolvedChoice({
  row,
  picked,
  onPick,
  saving,
  disabled,
  onSave,
}: {
  row: LineTaxRow;
  picked: string | null;
  onPick: (code: string) => void;
  saving: boolean;
  disabled: boolean;
  onSave: (row: LineTaxRow, code: string) => void;
}): React.JSX.Element {
  const { colors } = useTheme();
  if (row.choices.length === 0) {
    return (
      <NText variant="small" color={colors.textSecondary}>
        No tax code is available for this line here. Open this invoice on the
        web to choose one.
      </NText>
    );
  }
  return (
    <View style={styles.choices}>
      {row.choices.length > FEW ? (
        <SearchPicker
          label={`Tax code for line ${row.ordinal}`}
          placeholder="Choose a tax code"
          value={picked ?? ""}
          options={row.choices.map((c) => ({
            value: c.code,
            label: c.code,
            subtitle: c.rates || undefined,
          }))}
          onChange={onPick}
          disabled={disabled}
        />
      ) : (
        row.choices.map((c) => (
          <Choice
            key={c.code}
            title={c.code}
            subtitle={c.rates || undefined}
            selected={picked === c.code}
            onPress={disabled ? undefined : () => onPick(c.code)}
          />
        ))
      )}
      <Button
        variant="secondary"
        size="sm"
        disabled={disabled || picked === null}
        loading={saving}
        onPress={() => {
          if (picked !== null) onSave(row, picked);
        }}
      >
        {picked
          ? `Use ${picked} for line ${row.ordinal}`
          : "Choose a code above"}
      </Button>
    </View>
  );
}

const styles = StyleSheet.create({
  place: { marginBottom: 8 },
  row: { paddingVertical: 12, gap: 4 },
  sourceRow: { flexDirection: "row", alignItems: "center", gap: 8 },
  choices: { gap: 8, marginTop: 8 },
  credit: { gap: 4, alignItems: "flex-start", marginTop: 4 },
});
