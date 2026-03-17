export type LedgerRow = {
  aggregate_id: string;
  entry_date: string;
  description: string;
  debit_account: string;
  credit_account: string;
  amount: string;
  currency: string;
};

export function LedgerTable({ rows }: { rows: LedgerRow[] }): JSX.Element {
  return (
    <table>
      <thead>
        <tr>
          <th>Date</th>
          <th>Description</th>
          <th>Debit</th>
          <th>Credit</th>
          <th>Amount</th>
        </tr>
      </thead>
      <tbody>
        {rows.map((row) => (
          <tr key={row.aggregate_id}>
            <td>{row.entry_date}</td>
            <td>{row.description}</td>
            <td>{row.debit_account}</td>
            <td>{row.credit_account}</td>
            <td>
              {row.amount} {row.currency}
            </td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}
