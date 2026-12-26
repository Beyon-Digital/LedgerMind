//! Keys for the workspace's own programs. A key is shown once, when it is
//! made; after that only its first characters tell it from another.

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Plus } from "@finops/ui/icons";
import { capabilityLabel, enterpriseApi, type ApiKey } from "@finops/api-client";
import {
  Badge,
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  Field,
  InlineError,
  Input,
  Select,
} from "@finops/ui/primitives";

import { formatDate } from "../../lib/dates";
import { useOpener } from "../../lib/opener";
import { useActiveTenant } from "../../lib/ui-hooks";
import { enterpriseKeys, enterpriseMessage } from "./api";
import { CapabilityChoices, LIST, LoadFailed, Loading, ROW, Section, ShownOnce } from "./parts";

const day = (iso: string | null) => formatDate(iso, { dateStyle: "medium" }) ?? "";

const STATUS: Record<ApiKey["status"], { label: string; tone: "neutral" | "success" }> = {
  active: { label: "Active", tone: "success" },
  expired: { label: "Expired", tone: "neutral" },
  revoked: { label: "Revoked", tone: "neutral" },
};

const LIFETIMES = [30, 90, 180, 365];

function NewKey({
  capabilities,
  maxDays,
  onCloseFocus,
}: {
  capabilities: readonly string[];
  maxDays: number;
  onCloseFocus: (event: Event) => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const [name, setName] = useState("");
  const [chosen, setChosen] = useState<string[]>([]);
  const [days, setDays] = useState("90");
  const [touched, setTouched] = useState(false);
  // The key itself. Component state only; gone when the dialog closes.
  const [key, setKey] = useState<string | null>(null);
  const create = useMutation({
    // The answer holds the key, so nothing of this mutation is kept.
    gcTime: 0,
    mutationFn: async () => {
      const made = await enterpriseApi.createApiKey({
        name: name.trim(),
        capabilities: chosen,
        expires_in_days: Number(days),
      });
      setKey(made.key);
      void client.invalidateQueries({ queryKey: enterpriseKeys.apiKeys(tenant) });
      void client.invalidateQueries({ queryKey: enterpriseKeys.duties(tenant) });
    },
  });
  const submit = () => {
    setTouched(true);
    if (name.trim() && chosen.length > 0) create.mutate();
  };
  const busy = create.isPending;
  return (
    <DialogContent
      title={key ? "Your new API key" : "New API key"}
      size={key ? undefined : "lg"}
      onCloseAutoFocus={onCloseFocus}
      footer={
        key ? undefined : (
          <>
            <DialogClose asChild>
              <Button disabled={busy}>Cancel</Button>
            </DialogClose>
            <Button variant="primary" pending={busy} onClick={submit}>
              Create key
            </Button>
          </>
        )
      }
    >
      {key ? (
        <ShownOnce label="API key" value={key} />
      ) : (
        <form
          noValidate
          className="flex flex-col gap-4"
          onSubmit={(event) => {
            event.preventDefault();
            submit();
          }}
        >
          <Field
            label="What is it for"
            required
            error={touched && !name.trim() ? "Say what the key is for." : null}
          >
            {(control) => (
              <Input
                {...control}
                value={name}
                maxLength={60}
                autoComplete="off"
                disabled={busy}
                onChange={(event) => setName(event.target.value)}
              />
            )}
          </Field>
          <Field label="Ends after">
            {(control) => (
              <Select
                id={control.id}
                value={days}
                onValueChange={setDays}
                disabled={busy}
                options={LIFETIMES.filter((value) => value <= maxDays).map((value) => ({
                  value: String(value),
                  label: `${value} days`,
                }))}
              />
            )}
          </Field>
          <CapabilityChoices
            capabilities={capabilities}
            value={chosen}
            onChange={setChosen}
            disabled={busy}
          />
          {touched && chosen.length === 0 ? (
            <InlineError message="Choose at least one thing this key can do." />
          ) : null}
          {create.error ? <InlineError message={enterpriseMessage(create.error)} /> : null}
        </form>
      )}
    </DialogContent>
  );
}

function RevokeDialog({
  item,
  onClose,
  onCloseFocus,
}: {
  item: ApiKey;
  onClose: () => void;
  onCloseFocus: (event: Event) => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const revoke = useMutation({
    meta: { success: "Key revoked" },
    mutationFn: async () => {
      await enterpriseApi.revokeApiKey(item.id);
      await client.invalidateQueries({ queryKey: enterpriseKeys.apiKeys(tenant) });
      void client.invalidateQueries({ queryKey: enterpriseKeys.duties(tenant) });
    },
    onSuccess: onClose,
  });
  return (
    <Dialog open onOpenChange={(open) => (!open && !revoke.isPending ? onClose() : undefined)}>
      <DialogContent
        title={`Revoke ${item.name}?`}
        description="Whatever uses it stops working at once. This cannot be undone."
        onCloseAutoFocus={onCloseFocus}
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={revoke.isPending}>Cancel</Button>
            </DialogClose>
            <Button
              variant="destructive-confirm"
              pending={revoke.isPending}
              onClick={() => revoke.mutate()}
            >
              Revoke
            </Button>
          </>
        }
      >
        {revoke.error ? <InlineError message={enterpriseMessage(revoke.error)} /> : null}
      </DialogContent>
    </Dialog>
  );
}

export function ApiKeysSection(): React.JSX.Element {
  const tenant = useActiveTenant();
  const opener = useOpener();
  const [making, setMaking] = useState(false);
  const [revoking, setRevoking] = useState<ApiKey | null>(null);
  const query = useQuery({
    queryKey: enterpriseKeys.apiKeys(tenant),
    queryFn: ({ signal }) => enterpriseApi.apiKeys({ signal }),
    retry: false,
  });
  const keys = query.data?.items ?? [];
  return (
    <Section
      title="API keys"
      icon="link"
      action={
        <Button
          disabled={!query.data}
          onClick={() => {
            opener.remember();
            setMaking(true);
          }}
        >
          <Plus aria-hidden="true" />
          New key
        </Button>
      }
    >
      {query.isPending ? (
        <Loading label="Loading API keys" />
      ) : !query.data ? (
        <LoadFailed what="your API keys" onRetry={() => void query.refetch()} />
      ) : keys.length === 0 ? (
        <p className="text-sm text-text-2">None yet</p>
      ) : (
        <ul aria-label="API keys" className={LIST}>
          {keys.map((item) => (
            <li key={item.id} className={ROW}>
              <div className="flex min-w-0 grow basis-1/2 flex-col gap-1">
                <span className="flex flex-wrap items-center gap-2 text-base font-medium text-text">
                  {item.name}
                  <Badge tone={STATUS[item.status].tone}>{STATUS[item.status].label}</Badge>
                </span>
                <span className="text-sm text-text-2">
                  <code>{item.prefix}…</code> ·{" "}
                  {item.last_used_at ? `last used ${day(item.last_used_at)}` : "never used"}
                  {item.status === "active" ? ` · ends ${day(item.expires_at)}` : ""}
                </span>
                <span className="text-sm text-text-3">
                  {item.capabilities.map(capabilityLabel).join(", ")}
                </span>
              </div>
              {item.status === "active" ? (
                <Button
                  size="compact"
                  variant="destructive"
                  aria-label={`Revoke ${item.name}`}
                  onClick={() => {
                    opener.remember();
                    setRevoking(item);
                  }}
                >
                  Revoke
                </Button>
              ) : null}
            </li>
          ))}
        </ul>
      )}
      <Dialog open={making} onOpenChange={setMaking}>
        {making && query.data ? (
          <NewKey
            capabilities={query.data.capabilities}
            maxDays={query.data.max_days}
            onCloseFocus={opener.restore}
          />
        ) : null}
      </Dialog>
      {revoking ? (
        <RevokeDialog
          item={revoking}
          onClose={() => setRevoking(null)}
          onCloseFocus={opener.restore}
        />
      ) : null}
    </Section>
  );
}
