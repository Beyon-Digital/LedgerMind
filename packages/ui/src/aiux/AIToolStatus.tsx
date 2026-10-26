import { AiuxIcon } from "./icons";
import { Icon } from "../components/icon";
import { ProgressPartView } from "./parts";
import type { Tool } from "./types";

const STATUS_LABEL: Record<Tool["status"], string> = {
  running: "Running",
  completed: "Completed",
  failed: "Failed",
};

const STATUS_TONE: Record<Tool["status"], string> = {
  running: "accent",
  completed: "success",
  failed: "destructive",
};

function JsonBlock({ label, value }: { label: string; value: unknown }) {
  return (
    <details className="aiux-tool__details">
      <summary>{label}</summary>
      <pre className="aiux-tool__json" tabIndex={0}>
        {JSON.stringify(value, null, 2)}
      </pre>
    </details>
  );
}

/** Tool invocation card — name, lifecycle status, progress, I/O on demand. */
export function AIToolStatus({ tool }: { tool: Tool }) {
  const tone = STATUS_TONE[tool.status];
  const running = tool.status === "running";
  const operation = tool.name.split(" · ")[0] ?? tool.name;
  const readableName = operation === "reporting.overview" ? "Financial overview" : tool.name;
  return (
    <section
      className={`aiux-tool aiux-tone-${tone}`}
      aria-label={`Tool ${tool.name}: ${STATUS_LABEL[tool.status]}`}
      aria-busy={running || undefined}
    >
      <header className="aiux-tool__head">
        <span className="aiux-tool__mark" aria-hidden="true">
          {running ? <AiuxIcon name="spinner" /> : <Icon name="automation" size={20} />}
        </span>
        <span className="aiux-tool__identity">
          <span className="aiux-tool__name">{readableName}</span>
          <span className="aiux-tool__description">
            {running
              ? "The tool is running."
              : tool.status === "completed"
                ? "Finished running. Review the details behind the answer."
                : "The tool could not finish. Review the error before trying again."}
          </span>
        </span>
        <span className={`aiux-badge aiux-badge--${tone}`}>{STATUS_LABEL[tool.status]}</span>
      </header>
      {tool.progress ? <ProgressPartView progress={tool.progress} /> : null}
      {tool.error ? (
        <p className="aiux-tool__error" role="alert">
          {tool.error.message}
        </p>
      ) : null}
      <details className="aiux-tool__receipt">
        <summary>
          <span>View tool details</span>
          <Icon name="down" size={14} />
        </summary>
        <div className="aiux-tool__receipt-body">
          <dl className="aiux-tool__facts">
            <div>
              <dt>Tool</dt>
              <dd>{tool.name}</dd>
            </div>
            <div>
              <dt>Status</dt>
              <dd>{STATUS_LABEL[tool.status]}</dd>
            </div>
            {tool.startedAt ? (
              <div>
                <dt>Started</dt>
                <dd>
                  <time dateTime={tool.startedAt}>{tool.startedAt}</time>
                </dd>
              </div>
            ) : null}
            {tool.completedAt ? (
              <div>
                <dt>Finished</dt>
                <dd>
                  <time dateTime={tool.completedAt}>{tool.completedAt}</time>
                </dd>
              </div>
            ) : null}
          </dl>
          {tool.input !== undefined ? <JsonBlock label="Inputs" value={tool.input} /> : null}
          {tool.result !== undefined ? (
            <JsonBlock label="Returned data" value={tool.result} />
          ) : null}
          {tool.input === undefined && tool.result === undefined ? (
            <p className="aiux-tool__payload-note">
              This view has no separate input or result to display.
            </p>
          ) : null}
        </div>
      </details>
      {tool.status === "completed" ? (
        <p className="aiux-tool__next">Ask a follow-up to explore the answer or check a source.</p>
      ) : null}
    </section>
  );
}
