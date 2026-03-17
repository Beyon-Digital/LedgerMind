"use client";

import { useState } from "react";

export function SimpleInvoiceForm(): JSX.Element {
  const [customer, setCustomer] = useState("");
  const [amount, setAmount] = useState("0.00");

  return (
    <form>
      <h2>Create Invoice</h2>
      <label>
        Customer
        <input value={customer} onChange={(event) => setCustomer(event.target.value)} />
      </label>
      <label>
        Amount
        <input value={amount} onChange={(event) => setAmount(event.target.value)} />
      </label>
      <button type="button">Save Draft</button>
    </form>
  );
}
