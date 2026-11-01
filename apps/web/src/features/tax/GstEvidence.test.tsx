import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { blankGstDraft, blankGstRecord } from "@finops/api-client";
import { GstTreatmentFields, Gstr2bImport } from "./GstEvidence";
import { accountingApi } from "../../lib/accounting-api";
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});
it("requires separate evidence conditions and leaves other conditions unconfirmed", () => {
  const patch = vi.fn();
  render(<GstTreatmentFields record={blankGstRecord()} onChange={patch} />);
  fireEvent.click(screen.getByLabelText("Used for this business"));
  expect(patch).toHaveBeenCalledWith({ itc_conditions: { business_use: true } });
  expect(screen.getByLabelText("Valid tax document held")).not.toBeChecked();
});
it("captures sales treatment without inferring a customer GSTIN", () => {
  const patch = vi.fn();
  render(<GstTreatmentFields record={{ ...blankGstRecord(), kind: "SALE" }} onChange={patch} />);
  fireEvent.change(screen.getByLabelText("Sales treatment"), {
    target: { value: "EXPORT_WITHOUT_TAX" },
  });
  expect(patch).toHaveBeenCalledWith({ outward_treatment: "EXPORT_WITHOUT_TAX" });
  expect(screen.getByLabelText("Customer GSTIN")).toHaveValue("");
});
it("rejects another months GSTR-2B before uploading or replacing statement", async () => {
  const upload = vi.spyOn(accountingApi, "uploadMedia");
  const change = vi.fn();
  render(
    <Gstr2bImport
      input={{ ...blankGstDraft("2026-10"), gstin: "TEST" }}
      onChange={change}
      onBusy={vi.fn()}
    />,
  );
  const file = new File([""], "2b.json", { type: "application/json" });
  Object.defineProperty(file, "text", {
    value: () => Promise.resolve(JSON.stringify({ period: "2026-09", gstin: "TEST", records: [] })),
  });
  fireEvent.change(screen.getByLabelText("Import GSTR-2B JSON"), { target: { files: [file] } });
  await screen.findByText("This GSTR-2B belongs to another month or GSTIN.");
  expect(upload).not.toHaveBeenCalled();
  expect(change).not.toHaveBeenCalled();
});
