import { Icon } from "../components/icon";
import type { IconName } from "@finops/icons";
import { safeUrl } from "./markdown";
import type { ContextEntity } from "./types";

const KIND_ICON: Record<string, IconName> = {
  file: "document",
  url: "link",
  link: "link",
  image: "document",
  issue: "warning",
  report: "chart",
  account: "book",
  journal: "book",
};

/** Context-entity chips injected into the session (file, issue, URL, …). */
export function AIContextBar({ entities }: { entities: readonly ContextEntity[] }) {
  if (entities.length === 0) return null;
  return (
    <div className="aiux-context" role="complementary" aria-label="Context">
      <ul className="aiux-context__list">
        {entities.map((entity) => {
          const chip = (
            <>
              <Icon name={KIND_ICON[entity.kind] ?? "document"} size={17} />
              <span className="aiux-context__label">{entity.label}</span>
              <span className="aiux-context__kind">{entity.kind}</span>
            </>
          );
          const uri = entity.uri ? safeUrl(entity.uri) : "";
          return (
            <li key={entity.id} className="aiux-context__item">
              {uri ? (
                <a
                  className="aiux-context__chip"
                  href={uri}
                  title={entity.description ?? entity.label}
                  aria-label={`Open ${entity.label}`}
                >
                  {chip}
                  <Icon name="chevron" size={14} />
                </a>
              ) : (
                <span className="aiux-context__chip" title={entity.description ?? entity.label}>
                  {chip}
                </span>
              )}
            </li>
          );
        })}
      </ul>
    </div>
  );
}
