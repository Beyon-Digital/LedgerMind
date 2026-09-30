import { CardShell, EmptyState, PageHeader } from "@finops/ui";

/** MessagesPage — workspace-bridge conversations; honest empty state until
 * the bridge shares them into this workspace. */
export function MessagesPage(): React.JSX.Element {
  return (
    <div className="lm-page">
      <PageHeader
        title="Messages"
        subtitle="Conversations tied to the work — shared through the workspace bridge."
      />
      <CardShell title="Messages">
        <EmptyState
          icon="message"
          title="No messages yet"
          body="Start a conversation from a record when there is someone to involve."
        />
      </CardShell>
    </div>
  );
}
