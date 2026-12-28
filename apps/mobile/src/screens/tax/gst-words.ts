//! The words of the GST papers: what each stored value is called on a screen.

import type { GstAdvance, GstRecord } from "@finops/api-client";

export const KINDS = [
  { value: "PURCHASE", label: "A bill from a supplier", icon: "money-out" },
  { value: "SALE", label: "An invoice to a customer", icon: "money-in" },
  {
    value: "PURCHASE_CREDIT",
    label: "A credit note from a supplier",
    icon: "refresh",
  },
  {
    value: "SALE_CREDIT",
    label: "A credit note to a customer",
    icon: "refresh",
  },
] as const;

/** The short name a list row has room for. */
export const KIND_NAMES: Record<GstRecord["kind"], string> = {
  PURCHASE: "Bill",
  SALE: "Invoice",
  PURCHASE_CREDIT: "Supplier credit note",
  SALE_CREDIT: "Customer credit note",
};

type Treatment = NonNullable<GstRecord["outward_treatment"]>;
export const TREATMENTS: readonly { value: Treatment; label: string }[] = [
  { value: "UNCLASSIFIED", label: "Not decided yet" },
  { value: "DOMESTIC_TAXABLE", label: "Taxable, within India" },
  { value: "EXPORT_WITH_TAX", label: "Export, tax paid" },
  { value: "EXPORT_WITHOUT_TAX", label: "Export, without tax" },
  { value: "SEZ_WITH_TAX", label: "To an SEZ, tax paid" },
  { value: "SEZ_WITHOUT_TAX", label: "To an SEZ, without tax" },
  { value: "DEEMED_EXPORT", label: "Deemed export" },
  { value: "NIL_RATED", label: "Nil rated" },
  { value: "EXEMPT", label: "Exempt" },
  { value: "NON_GST", label: "Outside GST" },
];

type Category = NonNullable<GstRecord["purchase_category"]>;
export const CATEGORIES: readonly { value: Category; label: string }[] = [
  { value: "REGULAR", label: "Bought in India" },
  { value: "IMPORT_GOODS", label: "Imported goods" },
  { value: "IMPORT_SERVICES", label: "Imported services" },
  { value: "ISD", label: "From an input service distributor" },
];

type Credit = NonNullable<GstRecord["itc_eligibility"]>;
export const CREDITS: readonly { value: Credit; label: string }[] = [
  { value: "UNREVIEWED", label: "Not decided yet" },
  { value: "ELIGIBLE", label: "Yes, the tax can be claimed" },
  { value: "INELIGIBLE", label: "No, it cannot be claimed" },
];

export const SUPPLIES: readonly {
  value: GstAdvance["supply_kind"];
  label: string;
}[] = [
  { value: "SERVICES", label: "Services" },
  { value: "GOODS", label: "Goods" },
  { value: "UNKNOWN", label: "Not decided yet" },
];

export const CLIENT_REGISTRATIONS: readonly {
  value: GstAdvance["registration_status"];
  label: string;
}[] = [
  { value: "REGISTERED", label: "Yes, registered" },
  { value: "PENDING", label: "Applied, not registered yet" },
  { value: "UNREGISTERED", label: "Not registered" },
  { value: "UNKNOWN", label: "Not checked yet" },
];

export const DISPOSITIONS: readonly {
  value: GstAdvance["disposition"];
  label: string;
}[] = [
  { value: "OUTSTANDING", label: "No invoice this month" },
  { value: "SAME_PERIOD_INVOICE", label: "Yes, invoiced this month" },
  { value: "UNREVIEWED", label: "Not checked yet" },
];

export const TOTAL_NAMES: Record<string, string> = {
  taxable_amount: "Taxable value",
  cgst: "CGST",
  sgst: "SGST",
  igst: "IGST",
  cess: "Cess",
};

export function labelFor<T extends string>(
  options: readonly { value: T; label: string }[],
  value: T | undefined,
): string | undefined {
  return options.find((option) => option.value === value)?.label;
}

const MONTHS = [
  "January",
  "February",
  "March",
  "April",
  "May",
  "June",
  "July",
  "August",
  "September",
  "October",
  "November",
  "December",
];

/** "2026-12" as "December 2026". */
export function monthTitle(period: string): string {
  const [year, month] = period.split("-");
  return `${MONTHS[Number(month) - 1] ?? month} ${year}`;
}

/** The month `today` is in and the ones before it, newest first. */
export function recentMonths(today: string, count = 24): string[] {
  const year = Number(today.slice(0, 4));
  const month = Number(today.slice(5, 7)) - 1;
  return Array.from({ length: count }, (_, back) => {
    const at = year * 12 + month - back;
    return `${Math.floor(at / 12)}-${String((at % 12) + 1).padStart(2, "0")}`;
  });
}
