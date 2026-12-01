import { Icon, PageHeader, Text } from "@finops/ui";
import { TOOL_ENTRIES, TOOL_GROUPS } from "../../app/nav";
import { navigate } from "../../lib/router";

/** More tools — expert surfaces grouped by concern (handoff §2 "Expert
 * tools"): role-appropriate destinations, not mandatory primary entries.
 * Choosing one doesn't grant posting rights — the server enforces scope. */
export function ToolsPage(): React.JSX.Element {
  return (
    <div className="lm-page">
      <PageHeader title="More tools" />
      {TOOL_GROUPS.map((group) => {
        const entries = TOOL_ENTRIES.filter((t) => t.group === group.id);
        if (entries.length === 0) return null;
        return (
          <section key={group.id}>
            <Text
              as="h2"
              variant="smallMedium"
              color="tertiary"
              style={{ display: "block", margin: "0 0 12px" }}
            >
              {group.label}
            </Text>
            <div
              style={{
                display: "grid",
                gridTemplateColumns: "repeat(auto-fill, minmax(240px, 1fr))",
                gap: 12,
              }}
            >
              {entries.map((tool) => (
                <button
                  key={tool.id}
                  type="button"
                  onClick={() => navigate(tool.href)}
                  className="fu-reset fu-focusable"
                  style={{
                    display: "flex",
                    alignItems: "center",
                    gap: 12,
                    padding: 16,
                    borderRadius: 12,
                    border: "1px solid var(--lm-border-default)",
                    background: "var(--lm-surface-primary)",
                    cursor: "pointer",
                    textAlign: "left",
                  }}
                >
                  <span
                    style={{
                      display: "inline-flex",
                      alignItems: "center",
                      justifyContent: "center",
                      width: 40,
                      height: 40,
                      borderRadius: 8,
                      background: "var(--lm-surface-secondary)",
                      color: "var(--lm-text-secondary)",
                      flex: "none",
                    }}
                  >
                    <Icon name={tool.icon} size={18} />
                  </span>
                  <Text variant="strong" color="primary" as="span" style={{ minWidth: 0 }}>
                    {tool.label}
                  </Text>
                </button>
              ))}
            </div>
          </section>
        );
      })}
    </div>
  );
}
