export function AuditTrailDrawer({ events }: { events: Array<{ eventType: string; occurredAt: string }> }): JSX.Element {
  return (
    <aside>
      <h3>Audit Trail</h3>
      <ul>
        {events.map((event) => (
          <li key={`${event.eventType}-${event.occurredAt}`}>
            {event.occurredAt} — {event.eventType}
          </li>
        ))}
      </ul>
    </aside>
  );
}
