// What Copilot may reach on this computer.

import { useState, type FormEvent } from "react";
import type { IconName } from "@finops/icons";
import type { AreaName } from "@finops/design-tokens";
import { Plus, Upload, X } from "@finops/ui/icons";
import { AreaTile, Button, Input, Select } from "@finops/ui/primitives";
import type { Snapshot } from "../../../packages/agent-host/src/host.ts";

export interface AccessProps {
  state: Snapshot;
  /** Resolves to whether it was accepted. */
  request: (method: string, params?: Record<string, unknown>) => Promise<boolean>;
  onPickFolder: () => void;
  onPickImport: (source: string, role: string) => void;
}

function Card({
  icon,
  area,
  title,
  caption,
  children,
}: {
  icon: IconName;
  area: AreaName;
  title: string;
  caption?: string;
  children: React.ReactNode;
}): React.JSX.Element {
  return (
    <section
      aria-label={title}
      className="flex shrink-0 flex-col items-start gap-3 rounded-card border border-border bg-surface p-4"
    >
      <div className="flex items-center gap-3">
        <AreaTile icon={icon} area={area} />
        <div>
          <h2 className="text-sm font-semibold">{title}</h2>
          {caption ? <p className="text-sm text-text-2">{caption}</p> : null}
        </div>
      </div>
      {children}
    </section>
  );
}

function Rows({
  values,
  empty,
  onRemove,
}: {
  values: string[];
  empty: string;
  onRemove: (value: string) => void;
}): React.JSX.Element {
  if (values.length === 0) return <p className="text-sm text-text-2">{empty}</p>;
  return (
    <ul className="w-full">
      {values.map((value) => (
        <li key={value} className="flex items-center justify-between gap-2">
          <span className="min-w-0 break-all">{value}</span>
          <Button
            variant="ghost"
            size="icon"
            aria-label={`Remove ${value}`}
            title="Remove"
            onClick={() => onRemove(value)}
          >
            <X aria-hidden="true" />
          </Button>
        </li>
      ))}
    </ul>
  );
}

function AddSite({
  label,
  placeholder,
  action,
  onAdd,
}: {
  label: string;
  placeholder: string;
  action: string;
  onAdd: (site: string) => Promise<boolean>;
}): React.JSX.Element {
  const [site, setSite] = useState("");
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (!site.trim()) return;
    void onAdd(site).then((added) => {
      if (added) setSite("");
    });
  };
  return (
    <form className="flex w-full gap-2" onSubmit={submit}>
      <Input
        aria-label={label}
        placeholder={placeholder}
        autoComplete="off"
        value={site}
        onChange={(event) => setSite(event.target.value)}
        className="min-w-0 flex-1"
      />
      <Button type="submit" variant="ghost" size="icon" aria-label={action} title={action}>
        <Plus aria-hidden="true" />
      </Button>
    </form>
  );
}

/** Where common models answer. The person can type any other address. */
const PROVIDERS = [
  {
    value: "anthropic",
    label: "Anthropic",
    url: "https://api.anthropic.com/v1",
    model: "claude-sonnet-5-5",
  },
  { value: "openai", label: "OpenAI", url: "https://api.openai.com/v1", model: "" },
  { value: "openrouter", label: "OpenRouter", url: "https://openrouter.ai/api/v1", model: "" },
  {
    value: "ollama",
    label: "Ollama on this computer",
    url: "http://127.0.0.1:11434/v1",
    model: "",
  },
];

function Model({ state, request }: Pick<AccessProps, "state" | "request">): React.JSX.Element {
  const [provider, setProvider] = useState<string | null>(null);
  const [address, setAddress] = useState("");
  const [model, setModel] = useState("");
  const [key, setKey] = useState("");
  const connected = state.model?.connected;
  const choose = (value: string) => {
    const preset = PROVIDERS.find((entry) => entry.value === value)!;
    setProvider(value);
    setAddress(preset.url);
    setModel(preset.model);
  };
  const connect = (event: FormEvent) => {
    event.preventDefault();
    void request("connectModel", { baseUrl: address, model, key }).then((accepted) => {
      // The key is the runtime's to keep; the window forgets it.
      if (accepted) setKey("");
    });
  };
  return (
    <Card
      icon="sparkles"
      area="today"
      title="AI model"
      caption={connected ? (state.model?.name ?? "Connected") : "None connected"}
    >
      {connected ? (
        <Button variant="ghost" onClick={() => void request("disconnectModel")}>
          Disconnect
        </Button>
      ) : (
        <form className="flex w-full flex-col gap-2" onSubmit={connect}>
          <Select
            aria-label="Provider"
            placeholder="Provider"
            value={provider}
            options={PROVIDERS.map(({ value, label }) => ({ value, label }))}
            onValueChange={choose}
          />
          <Input
            aria-label="Address"
            placeholder="Address"
            autoComplete="off"
            value={address}
            onChange={(event) => setAddress(event.target.value)}
          />
          <Input
            aria-label="Model"
            placeholder="Model name"
            autoComplete="off"
            value={model}
            onChange={(event) => setModel(event.target.value)}
          />
          <Input
            aria-label="API key"
            placeholder="API key"
            type="password"
            autoComplete="off"
            value={key}
            onChange={(event) => setKey(event.target.value)}
          />
          <Button type="submit" variant="primary" disabled={!address.trim() || !model.trim()}>
            Connect
          </Button>
        </form>
      )}
    </Card>
  );
}

/** The server this computer works for, and which of its workspaces. */
function Account({
  server,
  request,
}: {
  server: NonNullable<Snapshot["server"]>;
  request: AccessProps["request"];
}): React.JSX.Element {
  return (
    <Card icon="workspace" area="reports" title="Server" caption={server.url}>
      {server.workspaces.length > 0 ? (
        <Select
          aria-label="Workspace"
          value={server.workspace}
          options={server.workspaces.map(({ id, name }) => ({ value: id, label: name }))}
          onValueChange={(id) => void request("chooseWorkspace", { id })}
        />
      ) : null}
      <Button variant="ghost" onClick={() => void request("signOut")}>
        Sign out
      </Button>
    </Card>
  );
}

const SOURCES = [
  { value: "tally", label: "Tally" },
  { value: "quickbooks", label: "QuickBooks" },
  { value: "xero", label: "Xero" },
  { value: "zoho", label: "Zoho Books" },
];
const ROLES = [
  { value: "CUSTOMER", label: "Customers" },
  { value: "VENDOR", label: "Vendors" },
];

export function Access({
  state,
  request,
  onPickFolder,
  onPickImport,
}: AccessProps): React.JSX.Element {
  const [source, setSource] = useState("tally");
  const [role, setRole] = useState("CUSTOMER");
  return (
    <main className="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto p-3 pb-6">
      {state.server ? (
        <Account server={state.server} request={request} />
      ) : (
        <Model state={state} request={request} />
      )}

      <Card icon="documents" area="reports" title="Folders" caption="Read freely, changes ask">
        <Rows
          values={state.folders}
          empty="None yet"
          onRemove={(path) => void request("removeFolder", { path })}
        />
        <Button variant="ghost" onClick={onPickFolder}>
          <Plus aria-hidden="true" />
          Pick a folder
        </Button>
      </Card>

      <Card icon="link" area="banking" title="Sites it may open" caption="Others ask first">
        <Rows
          values={state.sites}
          empty="None yet"
          onRemove={(site) => void request("removeSite", { site })}
        />
        <AddSite
          label="Site to allow"
          placeholder="example.com"
          action="Allow site"
          onAdd={(site) => request("addSite", { site })}
        />
      </Card>

      <Card
        icon="shield"
        area="settings"
        title="Look only"
        caption={`Never clicks or types. ${state.defaultViewOnlyCount} tax and bank sites included`}
      >
        <Rows
          values={state.viewOnly}
          empty="None added"
          onRemove={(site) => void request("removeViewOnly", { site })}
        />
        <AddSite
          label="Site to make look-only"
          placeholder="mybank.com"
          action="Add look-only site"
          onAdd={(site) => request("addViewOnly", { site })}
        />
      </Card>

      <Card icon="users" area="contacts" title="Bring contacts over">
        <div className="grid w-full grid-cols-2 gap-2">
          <Select aria-label="From" value={source} options={SOURCES} onValueChange={setSource} />
          <Select aria-label="These are" value={role} options={ROLES} onValueChange={setRole} />
        </div>
        <Button variant="ghost" onClick={() => onPickImport(source, role)}>
          <Upload aria-hidden="true" />
          Choose file
        </Button>
      </Card>

      <Card icon="calendar" area="today" title="Schedules">
        {state.schedules.length === 0 ? (
          <p className="text-sm text-text-2">None yet</p>
        ) : (
          <ul className="flex w-full flex-col gap-3">
            {state.schedules.map((schedule) => {
              const active = schedule.state === "ACTIVE";
              return (
                <li key={schedule.id} className="flex items-center justify-between gap-2">
                  <div className="min-w-0 break-words">
                    <p className="font-semibold">{schedule.name}</p>
                    <p className="text-sm text-text-2">
                      {schedule.when} · {active ? "On" : "Paused"}
                    </p>
                    <p className="text-sm text-text-2">{schedule.instruction}</p>
                  </div>
                  <div className="flex shrink-0 gap-1">
                    <Button
                      size="compact"
                      onClick={() =>
                        void request("setSchedule", { id: schedule.id, active: !active })
                      }
                    >
                      {active ? "Pause" : "Resume"}
                    </Button>
                    <Button
                      variant="ghost"
                      size="compact"
                      onClick={() => void request("deleteSchedule", { id: schedule.id })}
                    >
                      Delete
                    </Button>
                  </div>
                </li>
              );
            })}
          </ul>
        )}
      </Card>

      {state.server ? null : (
        <Card icon="automation" area="accounting" title="Other AI tools (MCP)">
          <label className="flex items-center gap-2">
            <input
              type="checkbox"
              className="size-4 accent-accent"
              checked={state.mcpAccess}
              onChange={(event) => void request("setMcpAccess", { enabled: event.target.checked })}
            />
            Let tools on this computer use LedgerMind
          </label>
        </Card>
      )}
    </main>
  );
}
