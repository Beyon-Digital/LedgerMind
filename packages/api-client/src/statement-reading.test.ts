import { describe, expect, it } from "vitest";

import {
  payeeOf,
  readStatementRows,
  readStatementText,
  readingToCsv,
  sheetRows,
  readingTotals,
} from "./statement-reading";

const brief = (reading: ReturnType<typeof readStatementText>) =>
  reading.payments.map((p) => [p.date, p.direction, p.amount, p.payee]);

// Every name, number and figure here is invented.
const WRAPPED = `
Page 1 of 7
Period : 01-04-2026 to 30-04-2026
Account No : 1234567890
Currency : INR
IFSC Code : KKBK0001234
Date Narration Chq/Ref No Withdrawal(Dr)/
Deposit(Cr) Balance

01-04-2026 UPI/CORNER BAKERY/609100000001
/PaymentFromPhone UPI-609100000001 45.50(Dr) 1,954.50(Cr)

01-04-2026 UPI/ASHA/609100000002/Rent share UPI-609100000002 12,000.00(Cr) 13,954.50(Cr)

03-04-2026 UPI/METRO CARD/609100000003/Paid via
app NA UPI-609100000003 1,000.00(Dr) 12,954.50(Cr)
Page 2 of 7
Date Narration Chq/Ref No Withdrawal(Dr)/
Deposit(Cr) Balance
05-04-2026 Int.Pd:1234567890:01-01-2026 to 31-03-2026 12.00(Cr) 12,966.50(Cr)
`;

describe("the text of a statement", () => {
  it("reads wrapped lines, both sides and the account, and proves each by its balance", () => {
    const reading = readStatementText(WRAPPED);
    expect(brief(reading)).toEqual([
      ["2026-04-01", "OUT", "45.5000", "Corner Bakery"],
      ["2026-04-01", "IN", "12000.0000", "Asha"],
      ["2026-04-03", "OUT", "1000.0000", "Metro Card"],
      ["2026-04-05", "IN", "12.0000", "Interest"],
    ]);
    expect(reading).toMatchObject({
      addsUp: true,
      unread: 0,
      openingBalance: "2000.0000",
      closingBalance: "12966.5000",
      bank: "Kotak Mahindra Bank",
      accountLast4: "7890",
      currency: "INR",
    });
    expect(reading.payments[0]!.reference).toBe("609100000001");
    expect(readingTotals(reading)).toEqual({
      moneyIn: "12012.0000",
      moneyOut: "1045.5000",
    });
  });

  it("works out the side from the balance when the statement does not say it", () => {
    const reading = readStatementText(`
Opening Balance 10,000.00
01/04/26 NEFT CR-HDFC0000001-ORBIT LLP-N1234567 01/04/26 5,000.00 15,000.00
02/04/26 POS 416021XXXXXX1234 BLUE TOKAI 02/04/26 350.00 14,650.00
15/04/26 ATW-416021XXXXXX1234-CASH 15/04/26 2,000.00 12,650.00`);
    expect(reading.payments.map((p) => [p.direction, p.amount])).toEqual([
      ["IN", "5000.0000"],
      ["OUT", "350.0000"],
      ["OUT", "2000.0000"],
    ]);
    expect(reading.payments[0]!.payee).toBe("Orbit Llp");
    expect(reading.payments[1]!.payee).toBe("Blue Tokai");
    expect(reading.addsUp).toBe(true);
  });

  it("turns a statement that starts with the newest line the right way round", () => {
    const reading = readStatementText(`
3 05 Apr 2026 IMPS/609500000001/RAVI K/Loan 500.00 1,500.00
2 04 Apr 2026 UPI/TEA STALL/609400000001 20.00 2,000.00
1 03 Apr 2026 Salary April 2,000.00 2,020.00`);
    expect(reading.payments.map((p) => p.date)).toEqual([
      "2026-04-04",
      "2026-04-05",
    ]);
    // Nothing says which way the oldest went, so it is counted, not guessed.
    expect(reading.unread).toBe(1);
    expect(reading.addsUp).toBe(false);
  });

  it("takes the filled column when the empty one is printed as 0.00", () => {
    const reading = readStatementText(`
01-Apr-2026 Card fee 118.00 0.00 882.00
02-Apr-2026 Refund 0.00 118.00 1,000.00`);
    expect(reading.payments.map((p) => p.direction)).toEqual(["OUT", "IN"]);
    expect(reading.addsUp).toBe(true);
  });

  it("says when a line is missing from between two others", () => {
    const reading = readStatementText(`
01-04-2026 UPI/A SHOP/1111111111 100.00(Dr) 900.00(Cr)
03-04-2026 UPI/B SHOP/3333333333 50.00(Dr) 600.00(Cr)`);
    expect(reading.addsUp).toBe(false);
    expect(reading.payments.map((p) => p.proven)).toEqual([true, false]);
  });

  it("reads the month first only when the dates make no sense otherwise", () => {
    const us = readStatementText(`
03/30/2026 Coffee 5.00(Dr) 95.00(Cr)
04/01/2026 Lunch 10.00(Dr) 85.00(Cr)`);
    expect(us.payments.map((p) => p.date)).toEqual([
      "2026-03-30",
      "2026-04-01",
    ]);
    const india = readStatementText(`
01/04/2026 Coffee 5.00(Dr) 95.00(Cr)
02/04/2026 Lunch 10.00(Dr) 85.00(Cr)`);
    expect(india.payments.map((p) => p.date)).toEqual([
      "2026-04-01",
      "2026-04-02",
    ]);
  });

  it("finds nothing in a bill", () => {
    const reading = readStatementText(`
Tax invoice INV-12
Date 04-04-2026
Consulting 10,000.00
GST 1,800.00
Total 11,800.00`);
    expect(reading.payments).toEqual([]);
  });

  it("keeps an overdrawn balance below zero", () => {
    const reading = readStatementText(`
01-04-2026 Rent 5,000.00(Dr) 4,000.00(Dr)
02-04-2026 Sale 6,000.00(Cr) 2,000.00(Cr)`);
    expect(reading).toMatchObject({
      openingBalance: "1000.0000",
      closingBalance: "2000.0000",
      addsUp: true,
    });
  });
});

describe("the rows of a sheet", () => {
  it("skips what stands above the headings, and reads day numbers and long decimals", () => {
    const reading = readStatementRows([
      ["Account Statement"],
      ["Account Number", "50100000004321"],
      [],
      [
        "Date",
        "Narration",
        "Chq./Ref.No.",
        "Value Dt",
        "Withdrawal Amt.",
        "Deposit Amt.",
        "Closing Balance",
      ],
      ["********"],
      [
        "46113",
        "UPI-CORNER BAKERY-corner@bank",
        "0000609",
        "46113",
        "99.989999999999995",
        "",
        "900.01",
      ],
      [
        "02/04/26",
        "NEFT CR-ORBIT",
        "N12",
        "02/04/26",
        "",
        "1,000.00",
        "1900.01",
      ],
    ])!;
    expect(reading.payments).toMatchObject([
      {
        date: "2026-04-01",
        direction: "OUT",
        amount: "99.9900",
        reference: "0000609",
      },
      { date: "2026-04-02", direction: "IN", amount: "1000.0000" },
    ]);
    expect(reading.addsUp).toBe(true);
    expect(reading.accountLast4).toBe("4321");
  });

  it("reads one amount column beside a Dr/Cr column", () => {
    const reading = readStatementRows([
      ["Txn Date", "Description", "Amount", "Dr/Cr", "Balance"],
      ["01-04-2026", "Fee", "10.00", "DR", "90.00"],
      ["02-04-2026", "Sale", "20.00", "CR", "110.00"],
    ])!;
    expect(reading.payments.map((p) => p.direction)).toEqual(["OUT", "IN"]);
  });

  it("is not a statement without a date and an amount", () => {
    expect(
      readStatementRows([
        ["Name", "Email"],
        ["A", "a@b.c"],
      ]),
    ).toBeNull();
  });
});

it("starts from an opening balance written after dashes, and knows the bank by name", () => {
  const reading = readStatementText(
    [
      "KOTAK MAHINDRA BANK",
      "Account No. XXXXXX7788     Currency INR",
      "#   Date   Description   Withdrawal (Dr.)   Deposit (Cr.)   Balance",
      "-   -   Opening Balance   -   -   50,000.00",
      "1   02-04-2026   UPI/Corner Cafe/1/tea   120.00   49,880.00",
      "2   03-04-2026   NEFT/HDFC BANK/2   500.00   50,380.00",
    ].join("\n"),
  );
  expect(reading).toMatchObject({
    bank: "Kotak Mahindra Bank",
    accountLast4: "7788",
    unread: 0,
    addsUp: true,
  });
  expect(reading.payments.map((p) => [p.direction, p.amount])).toEqual([
    ["OUT", "120.0000"],
    ["IN", "500.0000"],
  ]);
});

it("puts a workbook's cells back in their rows", () => {
  const sheets = sheetRows(
    "[Sheet: One]\nA1\tDate\nC1\tAmount\nA3\t01-04-2026\n[Sheet: Two]\nB2\tx",
  );
  expect(sheets).toEqual([
    [["Date", "", "Amount"], [], ["01-04-2026"]],
    [[], ["", "x"]],
  ]);
});

describe("handing it to the import", () => {
  it("names a line the same in any statement that has it, and two alike apart", () => {
    const text = `
01-04-2026 UPI/SHOP, "A"/1111111111 100.00(Dr) 900.00(Cr)
01-04-2026 UPI/SHOP/2222222222 100.00(Dr) 800.00(Cr)`;
    const csv = readingToCsv(readStatementText(text));
    expect(csv.split("\n")[0]).toBe(
      "Date,Payee,Description,Reference,Money out,Money in,Line",
    );
    expect(csv).toContain('"2026-04-01:OUT:100.0000:900.0000"');
    expect(csv).toContain('""A""');
    const later = readingToCsv(
      readStatementText(`${text}\n02-04-2026 Fee 1.00(Dr) 799.00(Cr)`),
    );
    for (const line of csv.trim().split("\n")) expect(later).toContain(line);
    const noBalance = readingToCsv(
      readStatementText("01-04-2026 Tea 5.00 Dr\n01-04-2026 Tea 5.00 Dr"),
    );
    expect(noBalance).toContain('5.0000:Tea"');
    expect(noBalance).toContain('5.0000:Tea#2"');
  });
});

it.each([
  ["UPI/CORNER BAKERY/609100000001/UPI", "Corner Bakery"],
  ["UPI-SWIGGY-swiggy@icici-609100000001-Food", "Swiggy"],
  ["IMPS-609500000001-RAVI KUMAR-HDFC-XXXX1234", "Ravi Kumar"],
  ["NEFT CR-HDFC0000001-ORBIT LLP-N1234567", "Orbit Llp"],
  ["ACH D- LIC OF INDIA-0012345", "Lic Of India"],
  ["Monthly service charge", "Monthly service charge"],
])("takes the name out of %s", (text, name) => {
  expect(payeeOf(text)).toBe(name);
});
