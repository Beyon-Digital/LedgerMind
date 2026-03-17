"use client";

import { useState } from "react";

export function TaxReportBuilder(): JSX.Element {
  const [adapter, setAdapter] = useState("us_irs");

  return (
    <section>
      <h2>Tax Report Builder</h2>
      <select value={adapter} onChange={(event) => setAdapter(event.target.value)}>
        <option value="us_irs">US IRS</option>
        <option value="uk_hmrc">UK HMRC</option>
        <option value="eu_vat">EU VAT</option>
        <option value="india_gst">India GST</option>
        <option value="australia_ato">Australia ATO</option>
      </select>
      <p>Preview configured for: {adapter}</p>
    </section>
  );
}
