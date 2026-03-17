export function TrialBalance({ debitTotal, creditTotal, currency }: { debitTotal: string; creditTotal: string; currency: string }): JSX.Element {
  return (
    <section>
      <h2>Trial Balance</h2>
      <p>
        Debits: {debitTotal} {currency}
      </p>
      <p>
        Credits: {creditTotal} {currency}
      </p>
    </section>
  );
}
