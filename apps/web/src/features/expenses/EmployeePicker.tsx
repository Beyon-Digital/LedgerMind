import { useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Plus } from "lucide-react";

import {
  Button,
  Dialog,
  DialogContent,
  EntityPicker,
  Field,
  InlineError,
  Input,
} from "@finops/ui/primitives";

import { queryError } from "../../lib/ui-hooks";
import { newAttemptKey, resultOf, suiteKeys } from "../suite/api";
import {
  createEmployee,
  expenseKeys,
  outcomeOf,
  searchEmployees,
  type EmployeeOption,
} from "./api";

/** Dialog that creates an employee (a PAYEE party) and hands it back selected. */
function AddEmployeeDialog({
  open,
  onOpenChange,
  onCreated,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onCreated: (employee: EmployeeOption) => void;
}) {
  const queryClient = useQueryClient();
  const [name, setName] = useState("");
  const [email, setEmail] = useState("");
  const [nameError, setNameError] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  // One key per attempt: a lost response retries with the same key, a definite
  // refusal gets a fresh one.
  const key = useRef<string | null>(null);

  const reset = () => {
    setName("");
    setEmail("");
    setNameError(null);
    setError(null);
    key.current = null;
  };

  const save = async (event: React.FormEvent) => {
    event.preventDefault();
    const trimmed = name.trim();
    if (!trimmed) {
      setNameError("Enter the employee's name.");
      return;
    }
    setNameError(null);
    setError(null);
    setBusy(true);
    key.current ??= newAttemptKey("expenses.employee.create");
    try {
      const result = await createEmployee(
        { display_name: trimmed, email: email.trim() || null },
        key.current,
      );
      const outcome = outcomeOf("approve", result);
      if (outcome.kind !== "ok") {
        key.current = null;
        setError(
          outcome.kind === "denied"
            ? "You don't have permission to add employees."
            : outcome.message,
        );
        return;
      }
      const partyId = resultOf(result).party_id;
      if (typeof partyId !== "string" || !partyId) {
        key.current = null;
        setError("The employee was saved but couldn't be selected. Search for them by name.");
        return;
      }
      await queryClient.invalidateQueries({ queryKey: suiteKeys.root() });
      await queryClient.invalidateQueries({ queryKey: expenseKeys.claims() });
      onCreated({ id: partyId, label: trimmed, detail: email.trim() || undefined });
      reset();
      onOpenChange(false);
    } catch (reason) {
      setError(queryError(reason));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!next) reset();
        onOpenChange(next);
      }}
    >
      <DialogContent
        title="Add employee"
        description="They can then be named on expense claims."
        size="sm"
      >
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
              {busy ? "Saving" : "Save employee"}
            </Button>
          </div>
        </form>
      </DialogContent>
    </Dialog>
  );
}

/** Pick an employee by name. "Add employee" creates one without leaving the form. */
export function EmployeePicker({
  value,
  onChange,
  id,
  invalid,
  clearable,
  placeholder = "Select an employee",
  "aria-describedby": describedBy,
  allowAdd = true,
}: {
  value: EmployeeOption | null;
  onChange: (employee: EmployeeOption | null) => void;
  id?: string;
  invalid?: boolean;
  clearable?: boolean;
  placeholder?: string;
  "aria-describedby"?: string;
  allowAdd?: boolean;
}) {
  const [adding, setAdding] = useState(false);
  return (
    <>
      <EntityPicker<EmployeeOption>
        id={id}
        value={value}
        onChange={onChange}
        search={(query) => searchEmployees(query)}
        placeholder={placeholder}
        searchPlaceholder="Search employees"
        emptyText="No employees found"
        invalid={invalid}
        clearable={clearable}
        aria-describedby={describedBy}
        footer={
          allowAdd ? (
            <Button
              variant="ghost"
              size="compact"
              className="w-full justify-start"
              onClick={() => setAdding(true)}
            >
              <Plus aria-hidden="true" />
              Add employee
            </Button>
          ) : undefined
        }
      />
      <AddEmployeeDialog open={adding} onOpenChange={setAdding} onCreated={(e) => onChange(e)} />
    </>
  );
}
