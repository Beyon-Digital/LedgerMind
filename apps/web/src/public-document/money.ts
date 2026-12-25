//! Amounts here are already printed text (ADR-0019): rounded and grouped by the
//! server. They are shown as they came. Only the currency's sign is added.

function sign(currency: string): string {
  try {
    const part = new Intl.NumberFormat("en", {
      style: "currency",
      currency,
      currencyDisplay: "narrowSymbol",
    })
      .formatToParts(0)
      .find(({ type }) => type === "currency")?.value;
    // A currency with no sign of its own is written with its code.
    return part && !/[A-Za-z]$/.test(part) ? part : `${currency}\u00a0`;
  } catch {
    return `${currency}\u00a0`;
  }
}

export function printed(amount: string, currency: string): string {
  return amount.startsWith("-")
    ? `-${sign(currency)}${amount.slice(1)}`
    : `${sign(currency)}${amount}`;
}
