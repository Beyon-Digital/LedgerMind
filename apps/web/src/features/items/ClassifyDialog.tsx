//! Give one item its HSN or SAC code and its GST rate, from the list of items
//! that have none. Saved under the version the person saw.

import { useState } from "react";
import { useMutation } from "@tanstack/react-query";
import {
  indiaTaxApi,
  indiaTaxRefusal,
  type IndiaItemKind,
  type UnclassifiedItem,
} from "@finops/api-client";
import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  Field,
  InlineError,
  Select,
} from "@finops/ui/primitives";

import { useAttempt, wasRefused } from "../../lib/attempt";
import { queryError } from "../../lib/ui-hooks";
import { HsnField } from "./HsnField";
import { INDIA_RATE_OPTIONS } from "./itemModel";

export function ClassifyDialog({
  item,
  onSaved,
  onClose,
}: {
  item: UnclassifiedItem;
  onSaved: () => Promise<void> | void;
  onClose: () => void;
}): React.JSX.Element {
  const [code, setCode] = useState("");
  const [category, setCategory] = useState(item.tax_category ?? "");
  const [touched, setTouched] = useState(false);
  const attempt = useAttempt("commercial.catalog.classify");
  const options = INDIA_RATE_OPTIONS.some((o) => o.value === category)
    ? INDIA_RATE_OPTIONS
    : category
      ? [...INDIA_RATE_OPTIONS, { value: category, label: category }]
      : INDIA_RATE_OPTIONS;
  const save = useMutation({
    meta: { success: "Item classified" },
    mutationFn: async () => {
      const input = {
        catalog_item_id: item.catalog_item_id,
        expected_version: item.row_version,
        hsn_sac: code,
        tax_category: category,
      };
      await attempt.hold(input, (key) => indiaTaxApi.classifyItem(input, key));
      await onSaved();
    },
    onSuccess: onClose,
  });
  const submit = () => {
    setTouched(true);
    if (code && category) save.mutate();
  };
  const message = save.error
    ? (indiaTaxRefusal(save.error.message) ??
      (/version/i.test(save.error.message) && wasRefused(save.error)
        ? "Someone changed this item. Close this and open it again."
        : queryError(save.error)))
    : null;
  return (
    <Dialog open onOpenChange={(open) => (!open && !save.isPending ? onClose() : undefined)}>
      <DialogContent
        title={`Classify ${item.label}`}
        description={item.hsn_sac ? `Now ${item.hsn_sac}` : undefined}
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={save.isPending}>Cancel</Button>
            </DialogClose>
            <Button variant="primary" pending={save.isPending} onClick={submit}>
              Save
            </Button>
          </>
        }
      >
        <form
          className="flex flex-col gap-4"
          onSubmit={(event) => {
            event.preventDefault();
            submit();
          }}
        >
          <HsnField
            required
            value={code}
            kind={item.item_kind as IndiaItemKind}
            onChange={setCode}
            error={touched && !code ? "Choose a code." : null}
            disabled={save.isPending}
          />
          <Field label="GST rate" required error={touched && !category ? "Choose a rate." : null}>
            {(control) => (
              <Select
                id={control.id}
                aria-describedby={control["aria-describedby"]}
                invalid={control.invalid}
                value={category || null}
                onValueChange={setCategory}
                options={options}
                placeholder="Choose a rate"
                disabled={save.isPending}
              />
            )}
          </Field>
          {message ? <InlineError message={message} /> : null}
        </form>
      </DialogContent>
    </Dialog>
  );
}
