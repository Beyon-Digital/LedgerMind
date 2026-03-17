"use client";

import { useState } from "react";

export function JournalEntryForm(): JSX.Element {
  const [description, setDescription] = useState("");
  const [debit, setDebit] = useState("10000");
  const [credit, setCredit] = useState("20000");
  const [amount, setAmount] = useState("0.00");

  return (
    <form>
      <h2>New Journal Entry</h2>
      <input placeholder="Description" value={description} onChange={(event) => setDescription(event.target.value)} />
      <input placeholder="Debit account" value={debit} onChange={(event) => setDebit(event.target.value)} />
      <input placeholder="Credit account" value={credit} onChange={(event) => setCredit(event.target.value)} />
      <input placeholder="Amount" value={amount} onChange={(event) => setAmount(event.target.value)} />
      <button type="button">Create Draft</button>
    </form>
  );
}
