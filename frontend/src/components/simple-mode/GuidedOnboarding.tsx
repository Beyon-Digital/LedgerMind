const STEPS = ["Business type", "Country", "Bank connect", "Chart of accounts", "First transaction"];

export function GuidedOnboarding(): JSX.Element {
  return (
    <section>
      <h2>Guided Onboarding</h2>
      <ol>
        {STEPS.map((step) => (
          <li key={step}>{step}</li>
        ))}
      </ol>
    </section>
  );
}
