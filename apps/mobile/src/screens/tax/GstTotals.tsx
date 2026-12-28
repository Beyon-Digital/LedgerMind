//! What the saved papers add up to. Every figure is the server's own; nothing
//! here is a return, and no figure says how much tax is payable.

import React from "react";
import { StyleSheet, View } from "react-native";
import {
  CardShell,
  Kv,
  MoneyText,
  NText,
  Notice,
  useTheme,
} from "@finops/ui-native";
import {
  formatMoney,
  type GstDraft,
  type GstTotals as Totals,
} from "@finops/api-client";

import { Disclosure } from "../../components/disclosure";
import { TOTAL_NAMES } from "./gst-words";

function Figures({ totals }: { totals: Totals }): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <View>
      {Object.entries(totals).map(([field, amount]) => (
        <Kv
          key={field}
          label={TOTAL_NAMES[field] ?? field}
          value={
            <MoneyText
              amount={formatMoney(amount as string, "INR")}
              variant="strong"
              color={colors.textPrimary}
            />
          }
        />
      ))}
    </View>
  );
}

function Lines({ items }: { items: readonly string[] }): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <View style={styles.lines}>
      {items.map((item, at) => (
        <NText key={at} variant="small" color={colors.textSecondary}>
          {item}
        </NText>
      ))}
    </View>
  );
}

export function GstTotals({ draft }: { draft: GstDraft }): React.JSX.Element {
  const { colors } = useTheme();
  const { summary } = draft;
  const advances = summary.advance_review;
  const sections = summary.sections;
  const matches = summary.reconciliation;
  return (
    <>
      {summary.needs_review > 0 ? (
        <Notice tone="warning">
          {summary.needs_review === 1
            ? "1 document still needs checking."
            : `${summary.needs_review} documents still need checking.`}
        </Notice>
      ) : null}
      {summary.included > 0 ? (
        <>
          <CardShell icon="money-in" title="Sales">
            <Figures totals={summary.sales} />
          </CardShell>
          <CardShell icon="money-out" title="Purchases">
            <Figures totals={summary.purchases} />
            <NText variant="caption" color={colors.textTertiary}>
              Tax as recorded. What you can claim is decided separately.
            </NText>
          </CardShell>
        </>
      ) : (
        <Notice tone="info">
          {(advances?.included ?? 0) > 0
            ? "No checked invoices yet. Advances are listed below."
            : "Nothing checked yet. That does not make this a nil return."}
        </Notice>
      )}
      <View>
        {summary.issues.length > 0 ? (
          <Disclosure
            label={`Open questions (${summary.issues.length})`}
            defaultOpen
          >
            <Lines items={summary.issues} />
          </Disclosure>
        ) : null}
        {advances && advances.rows.length > 0 ? (
          <Disclosure label={`Advances (${advances.rows.length})`}>
            {advances.rows.map((row, at) => (
              <View key={at} style={styles.block}>
                <NText variant="strong" color={colors.textPrimary}>
                  {row.counterparty || `Advance ${at + 1}`}
                </NText>
                <Lines
                  items={[row.reason, ...(row.documentation_issues ?? [])]}
                />
                {row.totals ? <Figures totals={row.totals} /> : null}
              </View>
            ))}
          </Disclosure>
        ) : null}
        {sections ? (
          <>
            {(["gstr1", "gstr3b"] as const).map((form) => (
              <Disclosure
                key={form}
                label={form === "gstr1" ? "GSTR-1 tables" : "GSTR-3B tables"}
              >
                {sections[form].map((section) => (
                  <View key={section.code} style={styles.block}>
                    <NText variant="strong" color={colors.textPrimary}>
                      {`${section.code} · ${section.label}`}
                    </NText>
                    <Figures totals={section.totals} />
                  </View>
                ))}
              </Disclosure>
            ))}
            <Disclosure label="Matching with GSTR-2B">
              <Kv label="Matched" value={String(matches?.matched ?? 0)} />
              <Kv label="Missing" value={String(matches?.missing ?? 0)} />
              <Kv label="Different" value={String(matches?.mismatched ?? 0)} />
            </Disclosure>
            {sections.unresolved.length > 0 ? (
              <Disclosure
                label={`Not placed in a table (${sections.unresolved.length})`}
              >
                <Lines
                  items={sections.unresolved.map(
                    (row) => `${row.invoice_number}: ${row.reason}`,
                  )}
                />
              </Disclosure>
            ) : null}
          </>
        ) : null}
      </View>
    </>
  );
}

const styles = StyleSheet.create({
  lines: { gap: 6, paddingBottom: 8 },
  block: { gap: 4, paddingBottom: 14 },
});
