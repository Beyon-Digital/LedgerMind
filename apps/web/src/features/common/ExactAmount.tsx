import { Fragment, type CSSProperties } from "react";
import { MoneyText, type MoneyTextProps } from "@finops/ui";
import { typography } from "@finops/design-tokens";
import "./exact-amount.css";
import { formatMoney } from "@finops/api-client";

interface ExactAmountProps extends Omit<MoneyTextProps, "currency"> {
  currencyContext?: string;
}

/** Presentation only, by `formatMoney`: never parsed to a number, rounded or
 * cut. A very large amount may wrap between its groups, never inside one. */
export function ExactAmount({ currencyContext, ...props }: ExactAmountProps): React.JSX.Element {
  const { amount, variant = "strong", className, style } = props;
  const [whole = ""] = amount.split(".");
  if (!/^-?\d+(\.\d+)?$/.test(amount) || whole.replace("-", "").length < 15) {
    return <MoneyText {...props} currency={currencyContext ?? null} />;
  }
  const groups = formatMoney(amount, currencyContext).split(",");
  const type = typography[variant];
  const numberStyle: CSSProperties = {
    display: "block",
    fontSize: type.fontSize,
    lineHeight: `${type.lineHeight}px`,
    fontWeight: type.fontWeight,
    fontVariantNumeric: "tabular-nums",
    ...style,
    whiteSpace: "normal",
    overflowWrap: "normal",
    wordBreak: "normal",
  };
  return (
    <div className="lm-exact-amount">
      <span className={className} data-exact-amount={amount} style={numberStyle}>
        {groups.map((group, index) => (
          <Fragment key={index}>
            <span className="lm-exact-group">
              {group}
              {index < groups.length - 1 ? "," : ""}
            </span>
            {index < groups.length - 1 ? <wbr /> : null}
          </Fragment>
        ))}
      </span>
      <details className="lm-exact-inspector">
        <summary>Exact amount in {currencyContext || "your book’s base currency"}</summary>
        <output aria-label="Unformatted exact amount" tabIndex={0}>
          {amount}
        </output>
      </details>
    </div>
  );
}
