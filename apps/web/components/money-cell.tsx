import {
  formatMoney,
  isMonetaryString,
  type MonetaryString,
} from "../lib/money/decimal";

/**
 * MoneyCell — the reusable right-aligned `font-mono tabular-nums` monetary cell.
 *
 * Extracted from the scaffold's `lib/columns.tsx` money-cell convention and
 * generalized to render an exact {@link MonetaryString}. Every monetary figure
 * in the Web_App (table cells, metrics) renders through this component so that
 * decimal points align on a common vertical axis (Requirements 2.2, 15.2).
 *
 * The `value` prop is typed loosely as `string` because monetary values arrive
 * from the API as raw decimal strings that have not yet been validated. The
 * cell validates the value through the `Decimal_Engine`:
 *
 * - A valid {@link MonetaryString} is rendered grouped and fixed-scale via
 *   {@link formatMoney} (Requirement 2.2).
 * - An invalid value renders a **non-blocking error indicator** rather than a
 *   numeric approximation — the value is never coerced through a JavaScript
 *   `number` (Requirement 2.5). The surrounding view keeps rendering; only the
 *   offending cell shows the marker.
 */
export interface MoneyCellProps {
  /**
   * The monetary value to render. Accepts a raw `string` (as received from the
   * API) or a branded {@link MonetaryString}; invalid input yields the error
   * indicator instead of a numeric approximation.
   */
  value: string | MonetaryString;
  /** Optional accessible label describing what the figure represents. */
  "aria-label"?: string;
}

/**
 * The glyph shown when a monetary value is not a valid decimal string. It is a
 * non-blocking, purely visual marker — no numeric value is substituted.
 */
const INVALID_INDICATOR = "—";

/**
 * Renders a single monetary cell: right-aligned, monospace, `tabular-nums`. For
 * an invalid value it renders a non-blocking error indicator (Requirement 2.5)
 * instead of approximating the value as a number.
 */
export function MoneyCell({
  value,
  "aria-label": ariaLabel,
}: MoneyCellProps): React.JSX.Element {
  if (!isMonetaryString(value)) {
    // Non-blocking: mark this cell only, never substitute a numeric guess.
    return (
      <div
        className="text-right font-mono tabular-nums text-danger"
        role="img"
        aria-label={ariaLabel ? `${ariaLabel}: invalid amount` : "invalid amount"}
        title="Invalid monetary value"
        data-invalid="true"
      >
        {INVALID_INDICATOR}
      </div>
    );
  }

  return (
    <div
      className="text-right font-mono tabular-nums"
      aria-label={ariaLabel}
    >
      {formatMoney(value)}
    </div>
  );
}
