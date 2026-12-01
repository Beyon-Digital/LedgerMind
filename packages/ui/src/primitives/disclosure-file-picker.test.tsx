import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { Upload } from "lucide-react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { Disclosure, FilePicker } from "./index";

afterEach(cleanup);

describe("Disclosure", () => {
  it("keeps its content closed until asked, and opens by keyboard", async () => {
    render(
      <Disclosure summary="More details">
        <p>Payee bank account</p>
      </Disclosure>,
    );
    const toggle = screen.getByRole("button", { name: "More details" });
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByText("Payee bank account")).not.toBeInTheDocument();
    toggle.focus();
    await userEvent.keyboard("{Enter}");
    expect(toggle).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByText("Payee bank account")).toBeVisible();
  });

  it("can start open", () => {
    render(
      <Disclosure summary="Filters" defaultOpen>
        <p>Warehouse</p>
      </Disclosure>,
    );
    expect(screen.getByText("Warehouse")).toBeVisible();
  });
});

describe("FilePicker", () => {
  it("is named by its label and hands over the chosen files, then clears the choice", async () => {
    const onFiles = vi.fn();
    render(<FilePicker label="Add documents" icon={Upload} accept=".pdf" onFiles={onFiles} />);
    const input = screen.getByLabelText("Add documents") as HTMLInputElement;
    const bill = new File(["%PDF-1.7"], "bill.pdf", { type: "application/pdf" });
    await userEvent.upload(input, bill);
    expect(onFiles).toHaveBeenCalledWith([bill]);
    expect(input.value).toBe("");
  });

  it("offers nothing while disabled", async () => {
    const onFiles = vi.fn();
    render(<FilePicker label="Add documents" disabled onFiles={onFiles} />);
    expect(screen.getByLabelText("Add documents")).toBeDisabled();
  });
});
