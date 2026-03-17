"use client";

import { SimpleInvoiceForm } from "../../../components/simple-mode/SimpleInvoiceForm";
import { TaxReportBuilder } from "../../../components/pro-mode/TaxReportBuilder";
import { useModeStore } from "../../../lib/stores/mode-store";

export default function InvoicesPage(): JSX.Element {
  const { simpleMode } = useModeStore();
  return simpleMode ? <SimpleInvoiceForm /> : <TaxReportBuilder />;
}
