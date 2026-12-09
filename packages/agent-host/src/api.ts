// The local runtime's HTTP API, as the desktop agent uses it. The launch secret
// signs in; the device token proves which computer is asking.

import type { ImportRow } from "./imports/playbooks.ts";

export interface ClientCall {
  id: string;
  run_id: string;
  tool: string;
  arguments: Record<string, unknown>;
  args_digest: string;
  approval: "free" | "ask";
  state: "pending" | "approved";
}

export interface Device {
  id: string;
  allowed_folders: string[];
  allowed_sites: string[];
}

export interface Run {
  id: string;
  conversation_id: string;
  status: string;
}

export interface RunEvent {
  sequence: number;
  event_type: string;
  data: Record<string, unknown>;
}

export interface Schedule {
  id: string;
  name: string;
  instruction: string;
  hour_utc: number;
  minute_utc: number;
  weekdays: number[];
  state: "ACTIVE" | "PAUSED";
  next_due_at: string;
}

export interface PreviewItem {
  row: number;
  name: string;
  action: "create" | "update" | "duplicate" | "invalid";
  party_id: string | null;
  row_version: number | null;
  matched_name: string | null;
  changes: string[];
  errors: string[];
  warnings: string[];
}

export interface ImportPreview {
  items: PreviewItem[];
  counts: Record<"create" | "update" | "duplicate" | "invalid", number>;
}

export class ApiError extends Error {
  readonly status: number;
  constructor(status: number, message: string) {
    super(message);
    this.status = status;
  }
}

export type Fetch = typeof fetch;

/** How the client proves who it is, to the runtime it talks to. */
export interface ClientAuth {
  /** Where the API answers. */
  readonly origin: string;
  /** The runtime is on this computer. */
  readonly local: boolean;
  renew(): Promise<void>;
  headers(): Record<string, string>;
}

/** The runtime on this computer: this launch's secret buys a session. */
export class LocalAuth implements ClientAuth {
  readonly local = true;
  readonly origin: string;
  private readonly launchSecret: string;
  private readonly fetch: Fetch;
  private token: string | null = null;
  private tenant: string | null = null;

  constructor(origin: string, launchSecret: string, fetchImpl: Fetch = fetch) {
    const url = new URL(origin);
    // The secret and the session never leave this computer.
    if (url.protocol !== "http:" || url.hostname !== "127.0.0.1")
      throw new Error("The runtime must be on 127.0.0.1.");
    this.origin = url.origin;
    this.launchSecret = launchSecret;
    this.fetch = fetchImpl;
  }

  async renew(): Promise<void> {
    const response = await this.fetch(`${this.origin}/api/v1/local/session`, {
      method: "POST",
      headers: { "x-ledgermind-launch": this.launchSecret },
      redirect: "error",
      signal: AbortSignal.timeout(15_000),
    });
    if (!response.ok)
      throw new ApiError(response.status, "Could not sign in to the local runtime.");
    const body = (await response.json()) as { token: string; tenant_id: string };
    this.token = body.token;
    this.tenant = body.tenant_id;
  }

  headers(): Record<string, string> {
    return this.token
      ? { authorization: `Bearer ${this.token}`, "x-tenant-id": this.tenant ?? "" }
      : {};
  }
}

export class CoreClient {
  private deviceProof: string | null = null;
  private readonly auth: ClientAuth;
  private readonly fetch: Fetch;

  constructor(auth: ClientAuth, fetchImpl: Fetch = fetch) {
    this.auth = auth;
    this.fetch = fetchImpl;
  }

  async signIn(): Promise<void> {
    await this.auth.renew();
  }

  setDevice(id: string, token: string): void {
    this.deviceProof = `${id}.${token}`;
  }

  private async request<T>(
    method: string,
    path: string,
    options: { body?: unknown; device?: boolean } = {},
  ): Promise<T> {
    if (!this.auth.headers().authorization) await this.signIn();
    const send = () =>
      this.fetch(`${this.auth.origin}${path}`, {
        method,
        headers: {
          ...this.auth.headers(),
          ...(options.body === undefined ? {} : { "content-type": "application/json" }),
          ...(options.device && this.deviceProof
            ? { "x-ledgermind-device": this.deviceProof }
            : {}),
        },
        body: options.body === undefined ? undefined : JSON.stringify(options.body),
        redirect: "error",
        signal: AbortSignal.timeout(60_000),
      });
    let response = await send();
    if (response.status === 401) {
      await this.signIn();
      response = await send();
    }
    const text = await response.text();
    let body: unknown = null;
    try {
      body = text ? JSON.parse(text) : null;
    } catch {
      /* keep the status */
    }
    if (!response.ok) {
      const error = (
        body as { error?: { message?: string; reason?: string; code?: string } } | null
      )?.error;
      throw new ApiError(
        response.status,
        error?.message ?? error?.reason ?? error?.code ?? `Request failed (${response.status})`,
      );
    }
    return body as T;
  }

  async pair(name: string, platform: string): Promise<{ device: Device; token: string }> {
    return this.request("POST", "/api/v1/copilot/devices", { body: { name, platform } });
  }

  async device(): Promise<Device> {
    return (
      await this.request<{ device: Device }>("GET", "/api/v1/copilot/device", { device: true })
    ).device;
  }

  async setPermissions(folders: string[], sites: string[]): Promise<Device> {
    const body = { folders, sites };
    return (
      await this.request<{ device: Device }>("PUT", "/api/v1/copilot/device/permissions", {
        body,
        device: true,
      })
    ).device;
  }

  async openCalls(): Promise<ClientCall[]> {
    return (
      await this.request<{ calls: ClientCall[] }>("GET", "/api/v1/copilot/device/calls", {
        device: true,
      })
    ).calls;
  }

  async decide(
    call: ClientCall,
    approve: boolean,
    preview: unknown,
    refusal?: string,
  ): Promise<void> {
    const body = {
      approve,
      preview,
      args_digest: call.args_digest,
      ...(refusal ? { refusal } : {}),
    };
    await this.request("POST", `/api/v1/copilot/device/calls/${call.id}/decision`, {
      body,
      device: true,
    });
  }

  async result(callId: string, ok: boolean, result: unknown, image?: Buffer): Promise<void> {
    const body = {
      ok,
      result,
      ...(image ? { image: { media_type: "image/png", base64: image.toString("base64") } } : {}),
    };
    await this.request("POST", `/api/v1/copilot/device/calls/${callId}/result`, {
      body,
      device: true,
    });
  }

  async createConversation(title: string): Promise<string> {
    const body = await this.request<{ conversation: { id: string } }>(
      "POST",
      "/api/v1/copilot/conversations",
      {
        body: { title },
      },
    );
    return body.conversation.id;
  }

  async startRun(conversationId: string, message: string): Promise<Run> {
    const body = await this.request<{ run: Run }>(
      "POST",
      `/api/v1/copilot/conversations/${conversationId}/runs`,
      {
        body: { message, mode: "act", profile: "agent.copilot" },
        device: true,
      },
    );
    return body.run;
  }

  async run(id: string): Promise<Run> {
    return (await this.request<{ run: Run }>("GET", `/api/v1/copilot/runs/${id}`)).run;
  }

  async events(id: string, after: number): Promise<RunEvent[]> {
    return (
      await this.request<{ events: RunEvent[] }>(
        "GET",
        `/api/v1/copilot/runs/${id}/events?after_sequence=${after}`,
      )
    ).events;
  }

  async cancel(id: string): Promise<void> {
    await this.request("POST", `/api/v1/copilot/runs/${id}/cancel`);
  }

  async schedules(): Promise<Schedule[]> {
    return (
      await this.request<{ schedules: Schedule[] }>("GET", "/api/v1/copilot/device/schedules", {
        device: true,
      })
    ).schedules;
  }

  async setSchedule(id: string, active: boolean): Promise<void> {
    await this.request("POST", `/api/v1/copilot/device/schedules/${id}`, {
      body: { active },
      device: true,
    });
  }

  async deleteSchedule(id: string): Promise<void> {
    await this.request("DELETE", `/api/v1/copilot/device/schedules/${id}`, { device: true });
  }

  /** Read-only: what importing these rows would do. */
  async previewImport(rows: ImportRow[]): Promise<ImportPreview> {
    const body = await this.request<{ data?: ImportPreview } & ImportPreview>(
      "POST",
      "/api/v2/finance/reads/commercial/preview_party_import",
      { body: { rows } },
    );
    return body.data ?? body;
  }

  /** The person's own import, through the same command the web app uses. */
  async importRows(rows: unknown[], idempotencyKey: string): Promise<void> {
    await this.request("POST", "/api/v2/finance/commands/commercial.party.import_rows", {
      body: { idempotency_key: idempotencyKey, payload: { rows } },
    });
  }

  async status(): Promise<{
    mcp_access?: boolean;
    cloud?: { connected?: boolean; model?: string | null };
  }> {
    // A server's model and MCP access are the server's business.
    return this.auth.local ? this.request("GET", "/api/v1/local/status") : {};
  }

  /** The person's own model: an OpenAI-compatible endpoint, kept by the runtime. */
  async connectModel(settings: { base_url: string; model: string; token: string }): Promise<void> {
    await this.request("POST", "/api/v1/local/cloud/connect", { body: settings });
  }

  async disconnectModel(): Promise<void> {
    await this.request("POST", "/api/v1/local/cloud/disconnect", { body: {} });
  }

  async setMcpAccess(enabled: boolean): Promise<void> {
    await this.request("POST", "/api/v1/local/mcp-access", { body: { enabled } });
  }
}
