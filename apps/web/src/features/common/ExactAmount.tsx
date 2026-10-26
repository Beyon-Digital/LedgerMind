import { Fragment, type CSSProperties } from "react";
import { MoneyText, type MoneyTextProps } from "@finops/ui";
import { typography } from "@finops/design-tokens";
import "./exact-amount.css";

interface ExactAmountProps extends Omit<MoneyTextProps, "currency"> {
  currencyContext?: string;
}

/** Presentation grouping only: never parse, round, truncate or convert to float. */
export function ExactAmount({ currencyContext, ...props }: ExactAmountProps): React.JSX.Element {
  const { amount, variant = "strong", className, style } = props;
  const [whole = "", fraction] = amount.split(".");
  if (!/^-?\d+(\.\d+)?$/.test(amount) || whole.replace("-", "").length < 16) {
    return <MoneyText {...props} />;
  }
  const groups = whole.replace(/\B(?=(\d{3})+(?!\d))/g, ",").split(",");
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
            {group}
            {index < groups.length - 1 ? (
              <>
                ,<wbr />
              </>
            ) : fraction !== undefined ? (
              `.${fraction}`
            ) : (
              ""
            )}
          </Fragment>
        ))}
      </span>
      <details className="lm-exact-inspector">
        <summary>Exact amount in {currencyContext || "your book’s base currency"}</summary>
        <p>Select the full value to copy it.</p>
        <output aria-label="Unformatted exact amount" tabIndex={0}>
          {amount}
        </output>
      </details>
    </div>
  );
}
