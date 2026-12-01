import { useMemo } from "react";
import { ChevronRight } from "lucide-react";
import { PageHeader } from "@finops/ui";
import { Disclosure } from "@finops/ui/primitives";

import { DESTINATIONS, TOOL_ENTRIES, TOOL_GROUPS, type ToolEntry } from "../../app/nav";
import { readMemory } from "../../lib/adaptive/store";
import { Link } from "../../lib/router";
import { useActiveTenant } from "../../lib/ui-hooks";

/** Rows shown before "Show all tools". */
const VISIBLE_ROWS = 8;
const RECENT_ROWS = 5;

/** Reached from the Money screen's own links, so not repeated here. */
const FROM_MONEY = new Set(["incoming", "outgoing"]);

/** A tool that is already a primary destination (a tab or the drawer) is not
 * listed a second time. */
function listed(tool: ToolEntry): boolean {
  return !FROM_MONEY.has(tool.id) && !DESTINATIONS.some((d) => d.href === tool.href);
}

/** The tools this person opens most, most visited first. Only screens that are
 * listed here count, and a record page counts for the tool it belongs to. */
function mostVisited(tenant: string, tools: ToolEntry[]): ToolEntry[] {
  const counts = new Map<string, number>();
  for (const visit of readMemory(tenant).visits) {
    const tool = tools
      .filter((t) => visit.to === t.href || visit.to.startsWith(`${t.href}/`))
      .sort((a, b) => b.href.length - a.href.length)[0];
    if (tool) counts.set(tool.id, (counts.get(tool.id) ?? 0) + 1);
  }
  return tools
    .filter((t) => counts.has(t.id))
    .sort((a, b) => (counts.get(b.id) ?? 0) - (counts.get(a.id) ?? 0))
    .slice(0, RECENT_ROWS);
}

interface Row {
  heading: string;
  tool: ToolEntry;
}

function Rows({ rows }: { rows: Row[] }): React.JSX.Element {
  const sections: Array<{ heading: string; tools: ToolEntry[] }> = [];
  for (const row of rows) {
    const last = sections[sections.length - 1];
    if (last && last.heading === row.heading) last.tools.push(row.tool);
    else sections.push({ heading: row.heading, tools: [row.tool] });
  }
  return (
    <>
      {sections.map((section) => (
        <section key={section.heading} className="flex flex-col gap-2">
          <h2 className="m-0 text-sm font-medium text-text-3">{section.heading}</h2>
          <ul className="m-0 flex list-none flex-col border-t border-border p-0">
            {section.tools.map((tool) => (
              <li key={tool.id} className="border-b border-border">
                <Link
                  href={tool.href}
                  className="flex min-h-11 items-center justify-between gap-3 py-2 text-base text-text"
                >
                  {tool.label}
                  <ChevronRight aria-hidden="true" className="size-4 stroke-icon text-text-3" />
                </Link>
              </li>
            ))}
          </ul>
        </section>
      ))}
    </>
  );
}

/** More tools — every expert surface in one calm list: the ones this person
 * opens most first, then the groups, with the rest one tap away. Choosing one
 * doesn't grant posting rights — the server enforces scope. */
export function ToolsPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const rows = useMemo(() => {
    const tools = TOOL_ENTRIES.filter(listed);
    const recent = mostVisited(tenant, tools);
    const taken = new Set(recent.map((t) => t.id));
    const ordered: Row[] = recent.map((tool) => ({ heading: "Recent", tool }));
    for (const group of TOOL_GROUPS) {
      for (const tool of tools) {
        if (tool.group === group.id && !taken.has(tool.id)) {
          ordered.push({ heading: group.label, tool });
        }
      }
    }
    return ordered;
  }, [tenant]);
  const shown = rows.slice(0, VISIBLE_ROWS);
  const more = rows.slice(VISIBLE_ROWS);

  return (
    <div className="lm-page">
      <PageHeader title="More tools" />
      <div className="mt-4 flex max-w-reading flex-col gap-8">
        <Rows rows={shown} />
        {more.length > 0 ? (
          <Disclosure summary="Show all tools">
            <div className="flex flex-col gap-8">
              <Rows rows={more} />
            </div>
          </Disclosure>
        ) : null}
      </div>
    </div>
  );
}
