export function SmartTransactionCard({ description, amount, status }: { description: string; amount: string; status: string }): JSX.Element {
  return (
    <article>
      <strong>{description}</strong>
      <p>{amount}</p>
      <p>Status: {status}</p>
    </article>
  );
}
