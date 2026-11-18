//! Add a vendor from the bill form: `commercial.party.create` with the VENDOR
//! role, then hand the new vendor back already selected.

import { useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import {
  Button,
  Dialog,
  DialogContent,
  Field,
  InlineError,
  Input,
  type PickerItem,
} from "@finops/ui/primitives";

import { queryError } from "../../lib/ui-hooks";
import { failureMessage, resultOf, succeeded, suiteKeys } from "../suite/api";
import { createVendorParty } from "./billEntry";

export interface AddVendorDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onCreated: (vendor: PickerItem) => void;
}

/** Mounted only while open, so every open starts blank. */
export function AddVendorDialog({ open, onOpenChange, onCreated }: AddVendorDialogProps) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      {open ? <AddVendorForm onOpenChange={onOpenChange} onCreated={onCreated} /> : null}
    </Dialog>
  );
}

function AddVendorForm({
  onOpenChange,
  onCreated,
}: Pick<AddVendorDialogProps, "onOpenChange" | "onCreated">) {
  const queryClient = useQueryClient();
  const [name, setName] = useState("");
  const [email, setEmail] = useState("");
  const [nameError, setNameError] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  // Same details retry with the same key; it moves on only after a recorded refusal.
  const epoch = useRef(0);

  const save = async (event: React.FormEvent) => {
    event.preventDefault();
    const trimmed = name.trim();
    if (!trimmed) {
      setNameError("Enter the vendor's name.");
      return;
    }
    setNameError(null);
    setError(null);
    setBusy(true);
    try {
      const result = await createVendorParty({ displayName: trimmed, email }, epoch.current);
      if (!succeeded(result)) {
        epoch.current += 1;
        setError(failureMessage(result));
        return;
      }
      const partyId = resultOf(result).party_id;
      if (typeof partyId !== "string" || !partyId) {
        setError("The vendor was added but couldn't be selected. Search for them by name.");
        return;
      }
      await queryClient.invalidateQueries({ queryKey: suiteKeys.root() });
      onCreated({ id: partyId, label: trimmed, detail: email.trim() || undefined });
      onOpenChange(false);
    } catch (reason) {
      setError(queryError(reason));
    } finally {
      setBusy(false);
    }
  };

  return (
    <DialogContent title="Add vendor" description="They can then be chosen on bills." size="sm">
      <form onSubmit={(event) => void save(event)} noValidate className="flex flex-col gap-4">
        <Field label="Name" required error={nameError}>
          {(control) => (
            <Input
              {...control}
              value={name}
              autoComplete="off"
              onChange={(event) => setName(event.target.value)}
            />
          )}
        </Field>
        <Field label="Email" help="Optional.">
          {(control) => (
            <Input
              {...control}
              type="email"
              value={email}
              autoComplete="off"
              onChange={(event) => setEmail(event.target.value)}
            />
          )}
        </Field>
        {error ? <InlineError message={error} /> : null}
        <div className="flex flex-wrap justify-end gap-2">
          <Button variant="secondary" onClick={() => onOpenChange(false)} disabled={busy}>
            Cancel
          </Button>
          <Button type="submit" variant="primary" disabled={busy}>
            {busy ? "Saving" : "Save vendor"}
          </Button>
        </div>
      </form>
    </DialogContent>
  );
}
