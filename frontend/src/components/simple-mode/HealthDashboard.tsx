export function HealthDashboard(): JSX.Element {
  return (
    <section>
      <h2>Financial Health</h2>
      <ul>
        <li>Cash runway: Green</li>
        <li>Overdue invoices: Yellow</li>
        <li>Tax deadlines: Green</li>
        <li>Reconciliation lag: Green</li>
      </ul>
    </section>
  );
}
