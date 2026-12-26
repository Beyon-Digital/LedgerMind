//! How goods travel, for an e-way bill file. Used for the file and not kept.
//! The same checks run on the server, whose answer is final.

import type { EWayBillTransport } from "@finops/api-client";
import { Field, Input, Select } from "@finops/ui/primitives";

import { isCalendarDate } from "../money-out/billEntry";

export interface TransportForm {
  mode: EWayBillTransport["mode"];
  distance: string;
  vehicle: string;
  oversize: boolean;
  transporterId: string;
  transporterName: string;
  docNo: string;
  docDate: string;
}

export const EMPTY_TRANSPORT: TransportForm = {
  mode: "ROAD",
  distance: "",
  vehicle: "",
  oversize: false,
  transporterId: "",
  transporterName: "",
  docNo: "",
  docDate: "",
};

/** The first thing still missing, or `null` when the file can be asked for. */
export function transportProblem(form: TransportForm): string | null {
  if (!/^\d{1,4}$/.test(form.distance.trim()) || Number(form.distance) > 4000)
    return "Enter the distance in km, up to 4,000.";
  if (form.docDate && !isCalendarDate(form.docDate)) return "Enter a valid document date.";
  const vehicle = form.vehicle.replace(/\s/g, "");
  if (vehicle && !/^[A-Za-z0-9]{7,15}$/.test(vehicle))
    return "The vehicle number has 7 to 15 letters and digits.";
  if (form.mode === "ROAD")
    return vehicle || form.transporterId.trim()
      ? null
      : "Enter the vehicle number or the transporter’s GSTIN.";
  if (form.mode === "SHIP" && vehicle) return null;
  return form.docNo.trim() && form.docDate
    ? null
    : "Enter the transport document’s number and date.";
}

export function transportInput(form: TransportForm): EWayBillTransport {
  const text = (value: string) => value.trim() || undefined;
  const vehicle = form.vehicle.replace(/\s/g, "").toUpperCase();
  return {
    mode: form.mode,
    distance_km: Number(form.distance),
    ...(text(form.transporterId)
      ? { transporter_id: form.transporterId.trim().toUpperCase() }
      : {}),
    ...(text(form.transporterName) ? { transporter_name: form.transporterName.trim() } : {}),
    ...(text(form.docNo) ? { doc_no: form.docNo.trim().toUpperCase() } : {}),
    ...(form.docDate ? { doc_date: form.docDate } : {}),
    ...(vehicle
      ? {
          vehicle_no: vehicle,
          vehicle_type: form.oversize ? ("OVER_DIMENSIONAL" as const) : ("REGULAR" as const),
        }
      : {}),
  };
}

export function TransportFields({
  form,
  onChange,
  disabled,
}: {
  form: TransportForm;
  onChange: (patch: Partial<TransportForm>) => void;
  disabled?: boolean;
}): React.JSX.Element {
  const text = (
    key: "distance" | "vehicle" | "transporterId" | "transporterName" | "docNo" | "docDate",
    label: string,
    props: React.ComponentPropsWithoutRef<"input"> = {},
  ) => (
    <Field label={label} required={key === "distance"}>
      {(control) => (
        <Input
          {...control}
          {...props}
          autoComplete="off"
          value={form[key]}
          disabled={disabled}
          onChange={(event) => onChange({ [key]: event.target.value })}
        />
      )}
    </Field>
  );
  const vehicle = form.mode === "ROAD" || form.mode === "SHIP";
  return (
    <div className="flex flex-col gap-4">
      <Field label="Travels by" required>
        {(control) => (
          <Select
            id={control.id}
            value={form.mode}
            onValueChange={(mode) => onChange({ mode: mode as TransportForm["mode"] })}
            disabled={disabled}
            options={[
              { value: "ROAD", label: "Road" },
              { value: "RAIL", label: "Rail" },
              { value: "AIR", label: "Air" },
              { value: "SHIP", label: "Ship" },
            ]}
          />
        )}
      </Field>
      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
        {text("distance", "Distance (km)", { inputMode: "numeric", className: "tabular-nums" })}
        {vehicle ? text("vehicle", "Vehicle number", { autoCapitalize: "characters" }) : null}
        {vehicle ? (
          <Field label="Vehicle type">
            {(control) => (
              <Select
                id={control.id}
                value={form.oversize ? "OVER" : "REGULAR"}
                onValueChange={(next) => onChange({ oversize: next === "OVER" })}
                disabled={disabled}
                options={[
                  { value: "REGULAR", label: "Regular" },
                  { value: "OVER", label: "Over-dimensional cargo" },
                ]}
              />
            )}
          </Field>
        ) : null}
        {text("transporterId", "Transporter’s GSTIN", { autoCapitalize: "characters" })}
        {text("transporterName", "Transporter’s name")}
        {text("docNo", "Transport document number", { maxLength: 15 })}
        {text("docDate", "Transport document date", { type: "date" })}
      </div>
    </div>
  );
}
