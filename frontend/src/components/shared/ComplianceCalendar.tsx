export function ComplianceCalendar({ deadlines }: { deadlines: Array<{ name: string; date: string }> }): JSX.Element {
  return (
    <section>
      <h3>Compliance Calendar</h3>
      <ul>
        {deadlines.map((deadline) => (
          <li key={`${deadline.name}-${deadline.date}`}>
            {deadline.date} — {deadline.name}
          </li>
        ))}
      </ul>
    </section>
  );
}
