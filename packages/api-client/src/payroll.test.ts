import { readFileSync } from "node:fs";

import { afterEach, describe, expect, it, vi } from "vitest";

import { configureClientEnvironment, resetClientEnvironment } from "./env";
import { ApiError } from "./errors";
import {
  columnProblems,
  columnsToConfirm,
  payroll,
  payrollRefusal,
  PAYROLL_ROLES,
  REGISTER_FIELDS,
} from "./payroll";
import type { PayrollRegister } from "./payroll";

const BASE = "http://test.local/api/v2/finance";

function serve(body: unknown) {
  const fetchMock = vi.fn(
    async () =>
      new Response(JSON.stringify(body), {
        status: 200,
        headers: { "content-type": "application/json" },
      }),
  );
  configureClientEnvironment({
    apiBaseUrl: "http://test.local",
    getAccessToken: () => "t",
    getTenantId: () => "tenant-1",
    fetchImpl: fetchMock as unknown as typeof fetch,
  });
  return () => {
    const [url, init] = fetchMock.mock.calls.at(-1) as unknown as [
      string,
      RequestInit,
    ];
    return { url, body: init.body ? JSON.parse(init.body as string) : null };
  };
}

const rust = (path: string) =>
  readFileSync(
    new URL(`../../../apps/core/src/${path}`, import.meta.url),
    "utf8",
  );

afterEach(resetClientEnvironment);

describe("payroll client", () => {
  it("reads what the server serves, by the server's paths", async () => {
    const last = serve({ ok: true, data: { items: [{ run_id: "r" }] } });
    const source = rust("api/v2/payroll.rs");
    for (const [call, path] of [
      [() => payroll.settings(), "settings"],
      [() => payroll.employees(), "employees"],
      [() => payroll.registers(), "registers"],
      [() => payroll.register("g"), "register?register_id=g"],
      [() => payroll.runs(), "runs"],
      [() => payroll.run("r"), "run?run_id=r"],
      [() => payroll.outstanding(), "outstanding"],
      [() => payroll.salaryRuns(), "pay_runs"],
      [() => payroll.salaryRun("r"), "pay_run?run_id=r"],
      [() => payroll.salaryPayments(), "salary_payments"],
      [() => payroll.rules(), "rules"],
      [() => payroll.structures(), "structures"],
      [() => payroll.employee("e"), "employee?employee_id=e"],
      [() => payroll.liabilities(), "liabilities"],
      [() => payroll.payslip("r", "e"), "payslip?run_id=r&employee_id=e"],
    ] as const) {
      await call();
      expect(last().url).toBe(`${BASE}/reads/payroll/${path}`);
      expect(source).toContain(
        `/api/v2/finance/reads/payroll/${path.split("?")[0]}"`,
      );
    }
    expect(await payroll.runs()).toEqual([{ run_id: "r" }]);
  });

  it("sends every command the server has, and no other", async () => {
    const last = serve({
      ok: true,
      receipt: { state: "SUCCEEDED", result: { state: "DRAFT" } },
      effects: [],
    });
    const at = { run_id: "r", expected_version: 2 };
    const register = { register_id: "g", expected_version: 1 };
    const sent = new Set<string>();
    for (const call of [
      () => payroll.saveSettings({ expected_revision: 0, accounts: [] }, "k"),
      () => payroll.enroll([{ code: "E1", name: "Asha" }], "k"),
      () =>
        payroll.reviseEmployee(
          { employee_id: "e", expected_revision: 1, effective_from: "x" },
          "k",
        ),
      () =>
        payroll.readRegister(
          { month: "2027-03", file_name: "a.csv", content: "x" },
          "k",
        ),
      () =>
        payroll.mapRegister(
          { ...register, heading_row: 1, columns: { net: [2] } },
          "k",
        ),
      () => payroll.discardRegister(register, "k"),
      () => payroll.acceptRegister(register, "k"),
      () => payroll.reviewRules("v", "k"),
      () =>
        payroll.saveComponent(
          { code: "A", name: "a", kind: "EARNING", expected_revision: 0 },
          "k",
        ),
      () =>
        payroll.saveStructure(
          { name: "a", expected_revision: 0, components: [{ code: "A" }] },
          "k",
        ),
      () =>
        payroll.assign(
          {
            employee_id: "e",
            expected_revision: 0,
            effective_from: "x",
            structure_id: "s",
            amounts: {},
          },
          "k",
        ),
      () =>
        payroll.declare(
          {
            employee_id: "e",
            tax_year: "2026-27",
            expected_revision: 0,
            regime: "NEW",
          },
          "k",
        ),
      () => payroll.prepare({ month: "2027-03" }, "k"),
      () => payroll.recompute(at, "k"),
      () => payroll.adjust({ month: "2027-03", lines: [] }, "k"),
      () =>
        payroll.recordAuthorityPaid(
          {
            authority: "PF",
            month: "2027-03",
            amount: "1.0000",
            paid_on: "x",
            bank_account_id: "b",
          },
          "k",
        ),
      () =>
        payroll.reverseAuthorityPayment(
          { payment_id: "p", reversed_on: "x", reason: "x" },
          "k",
        ),
      () => payroll.submit(at, "k"),
      () => payroll.withdraw(at, "k"),
      () => payroll.decide({ ...at, approve: true }, "k"),
      () => payroll.post(at, "k"),
      () => payroll.reverse({ ...at, reason: "x" }, "k"),
      () => payroll.discard(at, "k"),
      () =>
        payroll.createSalaryRun(
          { bank_account_id: "b", pay_date: "x", format: "IN_NEFT_RTGS_CSV" },
          "k",
        ),
      () => payroll.recordPaid({ payment_run_id: "r", paid_on: "x" }, "k"),
      () =>
        payroll.reversePayment(
          { payment_id: "p", reversed_on: "x", reason: "x" },
          "k",
        ),
    ]) {
      await call();
      const { url, body } = last();
      expect(body.idempotency_key).toBe("k");
      sent.add(url.replace(`${BASE}/commands/`, ""));
    }
    const known = [
      "employees",
      "liabilities",
      "pack",
      "pay",
      "prepare",
      "registers",
      "runs",
      "setup",
      "structure",
    ].flatMap((file) =>
      [
        ...rust(`finance/payroll/${file}.rs`).matchAll(
          /pub const OP_[A-Z_]+: &str = "(payroll\.[a-z_.]+)";/g,
        ),
      ].map((match) => match[1]),
    );
    expect(known.length).toBe(26);
    expect([...sent].sort()).toEqual(known.sort());
  });

  it("names the server's roles and columns", () => {
    const names = (source: string) =>
      [...source.matchAll(/(?:Role|Field)::\w+ => "([A-Za-z_]+)",/g)].map(
        (match) => match[1],
      );
    expect(names(rust("finance/payroll/setup.rs"))).toEqual([...PAYROLL_ROLES]);
    expect(names(rust("finance/payroll/register.rs"))).toEqual(
      expect.arrayContaining([...REGISTER_FIELDS]),
    );
  });

  it("starts from the suggestion and says what is missing", () => {
    const register = {
      columns: null,
      file: { suggested: { gross: [2], net: [2] } },
    } as unknown as PayrollRegister;
    expect(columnsToConfirm(register)).toEqual({ gross: [2], net: [2] });
    expect(columnProblems(columnsToConfirm(register))).toEqual([
      "Choose the column for employee code.",
      "One column is used for both total earnings and net pay.",
    ]);
    expect(
      columnProblems({ employee_code: [0], gross: [1, 2], net: [3] }),
    ).toEqual([]);
    expect(columnsToConfirm({ ...register, columns: { net: [1] } })).toEqual({
      net: [1],
    });
  });

  it("puts a refusal in words", () => {
    const refused = (reason: string) =>
      payrollRefusal(new ApiError(403, "forbidden", reason));
    expect(refused("account_number_taken:5801")).toMatch(/Choose another/);
    expect(refused("(salary_already_paid)")).toMatch(/Reverse/);
    expect(refused("something_else")).toBeNull();
    expect(payrollRefusal(new Error("nobody_to_pay"))).toBeNull();
  });
});
