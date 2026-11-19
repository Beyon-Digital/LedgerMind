//! The three warehouse dialogs: create a warehouse, add a location to one, and
//! deactivate one. Deactivation is terminal, so it asks first in a dialog that
//! names the warehouse and says what cannot be undone; only that dialog's final
//! button is filled danger (design spec: Button).

import { useRef, useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  Field,
  InlineError,
  Input,
} from "@finops/ui/primitives";

import { newAttemptKey, suiteKeys } from "../suite/api";
import { refusalSentence } from "./errors";
import {
  createLocation,
  createWarehouse,
  deactivateWarehouse,
  type WarehouseRow,
} from "./stockApi";

const CODE_MAX = 32;
const NAME_MAX = 200;

function codeError(value: string): string | null {
  const v = value.trim();
  if (!v) return "Enter a code.";
  return v.length <= CODE_MAX ? null : `Use up to ${CODE_MAX} characters.`;
}

function nameError(value: string): string | null {
  const v = value.trim();
  if (!v) return "Enter a name.";
  return v.length <= NAME_MAX ? null : `Use up to ${NAME_MAX} characters.`;
}

interface DialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
}

export function WarehouseDialog({ open, onOpenChange }: DialogProps): React.JSX.Element {
  const client = useQueryClient();
  const [code, setCode] = useState("");
  const [name, setName] = useState("");
  const [submitted, setSubmitted] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const key = useRef(newAttemptKey("warehouse"));
  const errors = { code: codeError(code), name: nameError(name) };
  const invalid = Boolean(errors.code || errors.name);

  const save = useMutation({
    mutationFn: () => createWarehouse({ code: code.trim(), name: name.trim() }, key.current),
    onSuccess: async () => {
      key.current = newAttemptKey("warehouse");
      await client.invalidateQueries({ queryKey: suiteKeys.root() });
      onOpenChange(false);
    },
    onError: (reason) => {
      key.current = newAttemptKey("warehouse");
      setError(refusalSentence(reason, "The warehouse could not be created. Try again."));
    },
  });

  return (
    <Dialog open={open} onOpenChange={(next) => (save.isPending ? undefined : onOpenChange(next))}>
      {open ? (
        <DialogContent
          title="New warehouse"
          description="A warehouse starts with one default location. Add more later."
          footer={
            <>
              <DialogClose asChild>
                <Button variant="secondary" disabled={save.isPending}>
                  Cancel
                </Button>
              </DialogClose>
              <Button
                variant="primary"
                type="submit"
                form="warehouse-form"
                disabled={save.isPending}
              >
                {save.isPending ? "Creating…" : "Create warehouse"}
              </Button>
            </>
          }
        >
          <form
            id="warehouse-form"
            noValidate
            className="flex flex-col gap-4"
            onSubmit={(e) => {
              e.preventDefault();
              e.stopPropagation();
              setSubmitted(true);
              setError(null);
              if (!invalid) save.mutate();
            }}
          >
            <Field
              label="Code"
              required
              help="A short code such as MAIN or NORTH. It cannot change later."
              error={submitted ? errors.code : null}
            >
              {(c) => (
                <Input
                  {...c}
                  value={code}
                  maxLength={CODE_MAX}
                  autoCapitalize="characters"
                  onChange={(e) => setCode(e.target.value)}
                />
              )}
            </Field>
            <Field label="Name" required error={submitted ? errors.name : null}>
              {(c) => (
                <Input
                  {...c}
                  value={name}
                  maxLength={NAME_MAX}
                  onChange={(e) => setName(e.target.value)}
                />
              )}
            </Field>
            {error ? <InlineError message={error} /> : null}
          </form>
        </DialogContent>
      ) : null}
    </Dialog>
  );
}

export function LocationDialog({
  warehouse,
  open,
  onOpenChange,
}: DialogProps & { warehouse: WarehouseRow }): React.JSX.Element {
  const client = useQueryClient();
  const [code, setCode] = useState("");
  const [submitted, setSubmitted] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const key = useRef(newAttemptKey("location"));
  const problem = codeError(code);

  const save = useMutation({
    mutationFn: () =>
      createLocation({ warehouse_id: warehouse.warehouse_id, code: code.trim() }, key.current),
    onSuccess: async () => {
      key.current = newAttemptKey("location");
      await client.invalidateQueries({ queryKey: suiteKeys.root() });
      onOpenChange(false);
    },
    onError: (reason) => {
      key.current = newAttemptKey("location");
      setError(refusalSentence(reason, "The location could not be added. Try again."));
    },
  });

  return (
    <Dialog open={open} onOpenChange={(next) => (save.isPending ? undefined : onOpenChange(next))}>
      {open ? (
        <DialogContent
          title={`Add a location to ${warehouse.name}`}
          description="A location is a shelf, bin or room inside the warehouse."
          footer={
            <>
              <DialogClose asChild>
                <Button variant="secondary" disabled={save.isPending}>
                  Cancel
                </Button>
              </DialogClose>
              <Button
                variant="primary"
                type="submit"
                form="location-form"
                disabled={save.isPending}
              >
                {save.isPending ? "Adding…" : "Add location"}
              </Button>
            </>
          }
        >
          <form
            id="location-form"
            noValidate
            className="flex flex-col gap-4"
            onSubmit={(e) => {
              e.preventDefault();
              e.stopPropagation();
              setSubmitted(true);
              setError(null);
              if (!problem) save.mutate();
            }}
          >
            <Field
              label="Code"
              required
              help="For example BIN-A1."
              error={submitted ? problem : null}
            >
              {(c) => (
                <Input
                  {...c}
                  value={code}
                  maxLength={CODE_MAX}
                  autoCapitalize="characters"
                  onChange={(e) => setCode(e.target.value)}
                />
              )}
            </Field>
            {error ? <InlineError message={error} /> : null}
          </form>
        </DialogContent>
      ) : null}
    </Dialog>
  );
}

export function DeactivateWarehouseDialog({
  warehouse,
  open,
  onOpenChange,
}: DialogProps & { warehouse: WarehouseRow }): React.JSX.Element {
  const client = useQueryClient();
  const [error, setError] = useState<string | null>(null);
  const key = useRef(newAttemptKey("warehouse-deactivate"));

  const confirm = useMutation({
    mutationFn: () => deactivateWarehouse(warehouse.warehouse_id, key.current),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: suiteKeys.root() });
      onOpenChange(false);
    },
    onError: (reason) => {
      key.current = newAttemptKey("warehouse-deactivate");
      setError(refusalSentence(reason, "The warehouse could not be deactivated. Try again."));
    },
  });

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => (confirm.isPending ? undefined : onOpenChange(next))}
    >
      {open ? (
        <DialogContent
          size="sm"
          title={`Deactivate ${warehouse.name}?`}
          description={`${warehouse.code} will no longer take stock or new locations.`}
          footer={
            <>
              <DialogClose asChild>
                <Button variant="secondary" disabled={confirm.isPending}>
                  Cancel
                </Button>
              </DialogClose>
              <Button
                variant="destructive-confirm"
                disabled={confirm.isPending}
                onClick={() => {
                  setError(null);
                  confirm.mutate();
                }}
              >
                {confirm.isPending ? "Deactivating…" : "Deactivate warehouse"}
              </Button>
            </>
          }
        >
          <p className="m-0 text-sm text-text-2">
            This cannot be undone. A deactivated warehouse can neither receive nor send stock, and
            it cannot be switched back on.
          </p>
          {error ? <InlineError message={error} /> : null}
        </DialogContent>
      ) : null}
    </Dialog>
  );
}
