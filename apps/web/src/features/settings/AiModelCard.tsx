//! Connections on a local run: the AI model this computer talks to (the
//! person's own key, kept by the local runtime) and, in the desktop app, the way
//! to a LedgerMind server instead.

import { useState, type FormEvent } from "react";
import { useQuery } from "@tanstack/react-query";
import { Notice, Skeleton } from "@finops/ui";
import { Button, Field, IconChip, Input, Select } from "@finops/ui/primitives";

import {
  authConfigured,
  beginCloudConnect,
  connectModel,
  disconnectCloud,
  localStatus,
  signsInWithBrowser,
} from "../../lib/auth";
import { desktop } from "../../lib/desktop";
import { stale } from "../../lib/query";
import { isLocalRuntime, runtimeConfig } from "../../lib/runtime-config";
import { queryError } from "../../lib/ui-hooks";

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

export function AiModelCard(): React.JSX.Element | null {
  const local = isLocalRuntime();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [inBrowser, setInBrowser] = useState(false);
  const [provider, setProvider] = useState<string | null>(null);
  const [address, setAddress] = useState("");
  const [model, setModel] = useState("");
  const [key, setKey] = useState("");
  const status = useQuery({
    queryKey: ["session", "local-status"],
    staleTime: stale.feed,
    queryFn: async () => {
      const result = await localStatus();
      if (!result) throw new Error("The device’s AI connection could not be confirmed.");
      return result;
    },
    enabled: local,
  });
  if (!local) return null;
  const connected = !!status.data?.cloud?.connected;
  const expired = !connected && !!status.data?.cloud?.expired;

  const change = async (work: () => Promise<void>) => {
    if (busy) return false;
    setBusy(true);
    setError(null);
    try {
      await work();
      return true;
    } catch (cause) {
      setError(queryError(cause));
      return false;
    } finally {
      setBusy(false);
    }
  };
  const connect = (event: FormEvent) => {
    event.preventDefault();
    if (!address.trim() || !model.trim()) {
      setError("Enter the address and the model name.");
      return;
    }
    void change(async () => {
      await connectModel({ baseUrl: address, model, key });
      // The key is the runtime's to keep; the page forgets it.
      setKey("");
      await status.refetch();
    });
  };
  const disconnect = () =>
    void change(async () => {
      await disconnectCloud();
      const refreshed = await status.refetch();
      if (refreshed.isError || !refreshed.data || refreshed.data.cloud?.connected)
        throw new Error("The model could not be disconnected. Try again.");
    });
  const choose = (value: string) => {
    const preset = PROVIDERS.find((entry) => entry.value === value)!;
    setProvider(value);
    setAddress(preset.url);
    setModel(preset.model);
  };

  return (
    <div className="flex flex-col gap-4">
      {status.isPending ? (
        <Skeleton height={64} />
      ) : status.isError ? (
        <Notice
          tone="warning"
          title="Connection status unavailable"
          action={
            <Button variant="ghost" size="compact" onClick={() => void status.refetch()}>
              Retry connection status
            </Button>
          }
        >
          {queryError(status.error)}
        </Notice>
      ) : (
        <>
          <div className="flex items-center gap-3">
            <IconChip
              icon={connected ? "sparkles" : "link"}
              tone={connected ? "success" : "muted"}
            />
            <div className="flex min-w-0 flex-col gap-1">
              <span className="text-base font-medium text-text">
                {connected
                  ? "AI model connected"
                  : expired
                    ? "Your sign-in expired"
                    : "No AI model"}
              </span>
              {expired ? (
                <span className="text-sm text-text-2">
                  Copilot is paused until you sign in again. Your books are untouched.
                </span>
              ) : null}
              {connected ? (
                <span className="break-words text-sm text-text-2">
                  {status.data?.cloud?.model || "Connected provider"}
                </span>
              ) : null}
            </div>
          </div>
          {connected ? (
            <div>
              <Button size="compact" disabled={busy} onClick={disconnect}>
                Disconnect AI model
              </Button>
            </div>
          ) : (
            <form className="flex flex-col gap-3" onSubmit={connect}>
              <Select
                aria-label="Provider"
                placeholder="Provider"
                value={provider}
                options={PROVIDERS.map(({ value, label }) => ({ value, label }))}
                onValueChange={choose}
              />
              <Field label="Address">
                {(control) => (
                  <Input
                    id={control.id}
                    autoComplete="off"
                    value={address}
                    onChange={(event) => setAddress(event.target.value)}
                  />
                )}
              </Field>
              <Field label="Model">
                {(control) => (
                  <Input
                    id={control.id}
                    autoComplete="off"
                    value={model}
                    onChange={(event) => setModel(event.target.value)}
                  />
                )}
              </Field>
              <Field label="API key">
                {(control) => (
                  <Input
                    id={control.id}
                    type="password"
                    autoComplete="off"
                    value={key}
                    onChange={(event) => setKey(event.target.value)}
                  />
                )}
              </Field>
              <div className="flex flex-wrap gap-2">
                <Button type="submit" variant="primary" disabled={busy}>
                  Connect AI model
                </Button>
                {authConfigured() ? (
                  <Button
                    disabled={busy}
                    onClick={() =>
                      void change(beginCloudConnect).then((began) =>
                        setInBrowser(began && signsInWithBrowser()),
                      )
                    }
                  >
                    {expired ? "Sign in again" : "Sign in for LedgerMind AI"}
                  </Button>
                ) : null}
              </div>
              {inBrowser ? (
                <p role="status" className="text-sm font-medium text-text">
                  Continue in your browser.
                </p>
              ) : null}
              {authConfigured() ? (
                <p className="text-sm text-text-2">
                  Your books stay on this computer. When you sign in for LedgerMind AI, what you ask
                  Copilot, and the parts of your books it reads to answer you, are sent to our
                  servers. We keep an encrypted record of each question and answer there.
                </p>
              ) : null}
            </form>
          )}
        </>
      )}
      {error ? (
        <Notice tone="danger" title="Connection could not change" role="alert">
          {error}
        </Notice>
      ) : null}
      {runtimeConfig().desktop ? (
        <div>
          <Button size="compact" onClick={desktop.manage}>
            Use a LedgerMind server
          </Button>
        </div>
      ) : null}
    </div>
  );
}
