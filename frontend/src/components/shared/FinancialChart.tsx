export function FinancialChart({ title, points }: { title: string; points: Array<{ label: string; value: number }> }): JSX.Element {
  return (
    <section>
      <h3>{title}</h3>
      <ul>
        {points.map((point) => (
          <li key={point.label}>
            {point.label}: {point.value.toLocaleString()}
          </li>
        ))}
      </ul>
    </section>
  );
}
