/** Local review helpers. These do not save bank lines, post journals or establish GST credit. */
export type StatementDirection = "DEBIT" | "CREDIT";
export type StatementFormat = "CSV" | "OFX" | "TEXT";
export interface StatementColumns {
  date: string;
  description: string;
  amount?: string;
  debit?: string;
  credit?: string;
  direction?: string;
  currency?: string;
  reference?: string;
  source_row?: string;
}
export interface StatementImportOptions {
  format: StatementFormat;
  source_ref: string;
  currency?: string;
  /** Required for numeric dates such as 01/02/2026; never guessed. */
  date_order?: "DMY" | "MDY" | "EXCEL_1900" | "EXCEL_1904";
  /** Required for a signed amount column unless the row explicitly says Dr/Cr. */
  amount_sign?: "DEBITS_NEGATIVE" | "CREDITS_NEGATIVE";
  columns?: StatementColumns;
  delimiter?: "," | ";" | "\t" | "|";
}
export interface StatementLine {
  id: string;
  source_ref: string;
  source_line: number;
  date: string;
  description: string;
  reference: string;
  currency: string;
  /** Unsigned, exact scale-4 magnitude. Direction is separate. */
  amount: string;
  direction: StatementDirection;
  provider_id: string;
  raw: string;
  reviewed: false;
  business_purpose: "UNCONFIRMED";
  issues: string[];
}
export interface StatementImport {
  format: StatementFormat;
  source_ref: string;
  lines: StatementLine[];
  issues: string[];
  /** Text/card alerts cannot establish complete statement coverage. */
  partial: boolean;
}

const MAX_TEXT = 2 * 1024 * 1024;
const MAX_LINES = 10_000;
const NOTICE =
  "Payments do not establish GST credit. Check business purpose and the original invoice.";
const currencyCode = (value: string): string => {
  const code = value.trim().toUpperCase();
  if (!/^[A-Z]{3}$/.test(code))
    throw new Error("Choose the three-letter statement currency.");
  return code;
};
function exact(value: string): bigint {
  if (!/^-?\d{1,24}(?:\.\d{1,4})?$/.test(value))
    throw new Error(
      "Amounts need at most four decimal places and 24 whole digits.",
    );
  const negative = value.startsWith("-");
  const [whole = "0", fraction = ""] = value.replace(/^-/, "").split(".");
  const amount = BigInt(whole) * 10000n + BigInt(fraction.padEnd(4, "0"));
  return negative ? -amount : amount;
}
function render(value: bigint): string {
  const magnitude = value < 0n ? -value : value;
  return `${value < 0n ? "-" : ""}${magnitude / 10000n}.${String(magnitude % 10000n).padStart(4, "0")}`;
}
function money(raw: string): {
  value: bigint;
  direction?: StatementDirection;
  currency?: string;
} {
  let text = raw.trim();
  const currencyPrefix = text.match(
    /^(INR|USD|EUR|GBP|AUD|CAD|JPY|Rs\.?|₹)\s*/i,
  )?.[1];
  const currencySuffix = text.match(/\s*(INR|USD|EUR|GBP|AUD|CAD|JPY)$/i)?.[1];
  const printedCurrency = currencyPrefix
    ? /^(Rs\.?|₹)$/i.test(currencyPrefix)
      ? "INR"
      : currencyPrefix.toUpperCase()
    : currencySuffix?.toUpperCase();
  if (
    currencyPrefix &&
    currencySuffix &&
    printedCurrency !== currencySuffix.toUpperCase()
  )
    throw new Error("Conflicting currencies on one amount.");
  const suffix = text.match(/\s*(DR|CR)\.?$/i)?.[1]?.toUpperCase();
  const direction =
    suffix === "DR" ? "DEBIT" : suffix === "CR" ? "CREDIT" : undefined;
  text = text.replace(/\s*(DR|CR)\.?$/i, "").trim();
  text = text.replace(/^(INR|USD|EUR|GBP|AUD|CAD|JPY|Rs\.?|₹)\s*/i, "").trim();
  text = text.replace(/\s*(INR|USD|EUR|GBP|AUD|CAD|JPY)$/i, "").trim();
  if (/^\([\d,.]+\)$/.test(text)) text = `-${text.slice(1, -1)}`;
  text = text.replace(/^\+/, "");
  if (
    text.includes(",") &&
    !/^-?(?:\d{1,3}(?:,\d{3})+|\d{1,2}(?:,\d{2})*,\d{3})(?:\.\d{1,4})?$/.test(
      text,
    )
  )
    throw new Error("Check amount grouping; decimal commas are not supported.");
  const value = exact(text.replaceAll(",", ""));
  if (direction && value < 0n)
    throw new Error(
      "Amount has both a minus sign and Dr/Cr; confirm its direction.",
    );
  return { value, direction, currency: printedCurrency };
}
function date(
  raw: string,
  order?: StatementImportOptions["date_order"],
): string {
  let result = raw
    .trim()
    .replace(
      /[T ]\d{2}:\d{2}(?::\d{2})?(?:\.\d+)?(?:\s*(?:AM|PM)|Z|[+-]\d{2}:\d{2})?$/i,
      "",
    );
  if (
    /^\d{1,7}(?:\.\d+)?$/.test(result) &&
    (order === "EXCEL_1900" || order === "EXCEL_1904")
  ) {
    // This conversion concerns calendar days only; financial amounts never use Number.
    const serial = Math.floor(Number(result));
    if (
      serial < 0 ||
      serial > 2958465 ||
      (order === "EXCEL_1900" && serial === 60)
    )
      throw new Error(
        "Check the Excel date serial (the fictitious 1900 leap day is unsupported).",
      );
    const epoch =
      order === "EXCEL_1904"
        ? Date.UTC(1904, 0, 1)
        : Date.UTC(1899, 11, serial < 60 ? 31 : 30);
    result = new Date(epoch + serial * 86400000).toISOString().slice(0, 10);
  }
  if (!/^\d{4}-\d{2}-\d{2}$/.test(result)) {
    const named = result.match(/^(\d{1,2})[- /]([A-Za-z]{3})[- /](\d{4})$/);
    if (named) {
      const months = [
        "jan",
        "feb",
        "mar",
        "apr",
        "may",
        "jun",
        "jul",
        "aug",
        "sep",
        "oct",
        "nov",
        "dec",
      ];
      const month = months.indexOf(named[2]!.toLowerCase()) + 1;
      if (!month) throw new Error("Check the transaction month.");
      result = `${named[3]}-${String(month).padStart(2, "0")}-${named[1]!.padStart(2, "0")}`;
    } else {
      const numeric = result.match(/^(\d{1,2})[/-](\d{1,2})[/-](\d{4})$/);
      if (!numeric || (order !== "DMY" && order !== "MDY"))
        throw new Error("Choose day/month or month/day for numeric dates.");
      result = `${numeric[3]}-${numeric[order === "DMY" ? 2 : 1]!.padStart(2, "0")}-${numeric[order === "DMY" ? 1 : 2]!.padStart(2, "0")}`;
    }
  }
  const parsed = new Date(`${result}T00:00:00Z`);
  if (
    !Number.isFinite(parsed.getTime()) ||
    parsed.toISOString().slice(0, 10) !== result
  )
    throw new Error("Check the transaction date.");
  return result;
}

/** RFC-4180 quoting, including embedded newlines. No executable spreadsheet interpretation. */
function delimited(text: string, delimiter: string): string[][] {
  const rows: string[][] = [];
  let row: string[] = [],
    field = "",
    quoted = false,
    closed = false;
  for (let i = 0; i < text.length; i++) {
    const char = text[i]!;
    if (quoted) {
      if (char === '"' && text[i + 1] === '"') {
        field += '"';
        i++;
      } else if (char === '"') {
        quoted = false;
        closed = true;
      } else field += char;
    } else if (char === '"' && !field && !closed) quoted = true;
    else if (char === delimiter) {
      row.push(field);
      field = "";
      closed = false;
    } else if (char === "\r" || char === "\n") {
      if (char === "\r" && text[i + 1] === "\n") i++;
      row.push(field);
      if (row.some((cell) => cell.trim())) rows.push(row);
      row = [];
      field = "";
      closed = false;
      if (rows.length > MAX_LINES + 1)
        throw new Error(
          "Split statements into at most 10,000 transaction rows.",
        );
    } else {
      if (closed && char.trim())
        throw new Error("Text follows a closing CSV quote.");
      if (char === '"') throw new Error("Check the CSV quotes.");
      field += char;
    }
  }
  if (quoted) throw new Error("The CSV has an unclosed quoted cell.");
  row.push(field);
  if (row.some((cell) => cell.trim())) rows.push(row);
  if (rows.length > MAX_LINES + 1)
    throw new Error("Split statements into at most 10,000 transaction rows.");
  return rows;
}
function autoColumns(headers: string[]): StatementColumns {
  const aliases = {
    date: ["date", "transaction date", "txn date", "posting date"],
    description: [
      "description",
      "narration",
      "particulars",
      "merchant",
      "details",
      "transaction details",
      "transaction description",
    ],
    amount: ["amount", "transaction amount", "amount inr", "amount (inr)"],
    debit: [
      "debit",
      "withdrawal",
      "withdrawals",
      "debit amount",
      "withdrawal amt",
      "withdrawal amount",
      "debit amt",
      "debit inr",
    ],
    credit: [
      "credit",
      "deposit",
      "deposits",
      "credit amount",
      "deposit amt",
      "deposit amount",
      "credit amt",
      "credit inr",
    ],
    direction: ["direction", "dr/cr", "debit/credit"],
    currency: ["currency", "ccy"],
    source_row: ["source row"],
    reference: [
      "reference",
      "reference number",
      "transaction id",
      "utr",
      "ref no",
      "chq ref no",
      "transaction reference",
    ],
  };
  const found: Record<string, string> = {};
  const normalizeHeader = (value: string) =>
    value
      .trim()
      .toLowerCase()
      .replace(/[._()/-]/g, " ")
      .replace(/\s+/g, " ")
      .trim();
  for (const [key, names] of Object.entries(aliases)) {
    const matches = headers.filter((h) =>
      names.map(normalizeHeader).includes(normalizeHeader(h)),
    );
    if (matches.length > 1)
      throw new Error(`Choose which ${key} column to use.`);
    if (matches[0]) found[key] = matches[0];
  }
  if (!found.date || !found.description)
    throw new Error("Choose the transaction date and description columns.");
  return found as unknown as StatementColumns;
}
function parseCsv(
  text: string,
  options: StatementImportOptions,
): StatementImport {
  const rows = delimited(text.replace(/^\uFEFF/, ""), options.delimiter ?? ",");
  const headers = rows.shift();
  if (!headers) throw new Error("This statement is empty.");
  if (
    new Set(headers.map((h) => h.trim().toLowerCase())).size !== headers.length
  )
    throw new Error(
      "The statement has duplicate column headings; choose unique headings.",
    );
  const columns = options.columns ?? autoColumns(headers);
  const indexes = new Map(
    headers.map((header, index) => [header.trim().toLowerCase(), index]),
  );
  for (const name of Object.values(columns))
    if (name && !indexes.has(name.trim().toLowerCase()))
      throw new Error(`Column ${name} was not found.`);
  if (!columns.amount && !columns.debit && !columns.credit)
    throw new Error(
      "Choose an amount column, or separate debit and credit columns.",
    );
  if (columns.amount && (columns.debit || columns.credit))
    throw new Error(
      "Choose either one amount column or separate debit/credit columns.",
    );
  const result: StatementImport = {
    format: options.format,
    source_ref: options.source_ref,
    lines: [],
    issues: [NOTICE],
    partial: options.format === "TEXT",
  };
  rows.forEach((row, index) => {
    let sourceLine = index + 2;
    try {
      if (row.length !== headers.length)
        throw new Error(
          "The row does not have the same number of columns as the heading.",
        );
      const cell = (key: keyof StatementColumns) => {
        const name = columns[key];
        return name ? row[indexes.get(name.trim().toLowerCase())!]!.trim() : "";
      };
      if (columns.source_row) {
        if (
          !/^\d{1,7}$/.test(cell("source_row")) ||
          Number(cell("source_row")) < 1
        )
          throw new Error("Check the original sheet row reference.");
        sourceLine = Number(cell("source_row"));
      }
      let amount: bigint, direction: StatementDirection;
      const currency = currencyCode(cell("currency") || options.currency || "");
      if (columns.amount) {
        const parsed = money(cell("amount"));
        if (parsed.currency && parsed.currency !== currency)
          throw new Error(
            "The amount currency disagrees with the row currency.",
          );
        const declared = cell("direction").toUpperCase();
        const explicit = ["DEBIT", "DR", "D"].includes(declared)
          ? "DEBIT"
          : ["CREDIT", "CR", "C"].includes(declared)
            ? "CREDIT"
            : undefined;
        if (declared && !explicit)
          throw new Error("Direction must be Debit/Dr or Credit/Cr.");
        if (explicit && parsed.direction && explicit !== parsed.direction)
          throw new Error(
            "The direction column disagrees with Dr/Cr on the amount.",
          );
        const chosen = explicit ?? parsed.direction;
        if (!chosen && !options.amount_sign)
          throw new Error(
            "Choose whether negative amounts are debits or credits.",
          );
        if (chosen && parsed.value < 0n)
          throw new Error("Confirm the direction of the signed amount.");
        direction =
          chosen ??
          (parsed.value < 0n === (options.amount_sign === "DEBITS_NEGATIVE")
            ? "DEBIT"
            : "CREDIT");
        amount = parsed.value < 0n ? -parsed.value : parsed.value;
      } else {
        const parsedDebit = cell("debit")
          ? money(cell("debit"))
          : { value: 0n };
        const parsedCredit = cell("credit")
          ? money(cell("credit"))
          : { value: 0n };
        if (
          (parsedDebit.direction && parsedDebit.direction !== "DEBIT") ||
          (parsedCredit.direction && parsedCredit.direction !== "CREDIT")
        )
          throw new Error("Dr/Cr disagrees with the debit or credit column.");
        if (
          (parsedDebit.currency && parsedDebit.currency !== currency) ||
          (parsedCredit.currency && parsedCredit.currency !== currency)
        )
          throw new Error(
            "The amount currency disagrees with the row currency.",
          );
        const debit = parsedDebit.value,
          credit = parsedCredit.value;
        if (debit < 0n || credit < 0n || (debit !== 0n && credit !== 0n))
          throw new Error("Use one positive debit or credit per row.");
        amount = debit || credit;
        direction = debit ? "DEBIT" : "CREDIT";
      }
      if (!amount)
        throw new Error("Zero or missing transaction amount needs review.");
      const description = cell("description");
      if (!description) throw new Error("Add a transaction description.");
      result.lines.push({
        id: `${options.source_ref}#row=${sourceLine}`,
        source_ref: options.source_ref,
        source_line: sourceLine,
        date: date(cell("date"), options.date_order),
        description,
        reference: cell("reference"),
        currency,
        amount: render(amount),
        direction,
        provider_id: "",
        raw: row.join(" | "),
        reviewed: false,
        business_purpose: "UNCONFIRMED",
        issues: [],
      });
    } catch (error) {
      result.issues.push(
        `Row ${sourceLine}: ${error instanceof Error ? error.message : "Check this row."}`,
      );
    }
  });
  if (result.lines.length !== rows.length) result.partial = true;
  return result;
}
function tag(text: string, name: string): string {
  return (
    text.match(new RegExp(`<${name}\\b[^>]*>\\s*([^<\\r\\n]*)`, "i"))?.[1] ?? ""
  )
    .trim()
    .replaceAll("&lt;", "<")
    .replaceAll("&gt;", ">")
    // Last, so "&amp;lt;" is read as the text "&lt;".
    .replaceAll("&amp;", "&");
}
function parseOfx(
  text: string,
  options: StatementImportOptions,
): StatementImport {
  if (/<!DOCTYPE|<!ENTITY/i.test(text))
    throw new Error("External XML declarations are not supported.");
  const currencies = [
    ...new Set(
      [...text.matchAll(/<CURDEF>\s*([A-Z]{3})/gi)].map((m) =>
        m[1]!.toUpperCase(),
      ),
    ),
  ];
  if (currencies.length > 1)
    throw new Error("Split multi-currency OFX exports by account.");
  const accountIds = [
    ...new Set(
      [...text.matchAll(/<ACCTID>\s*([^<\r\n]+)/gi)].map((m) => m[1]!.trim()),
    ),
  ];
  if (accountIds.length > 1)
    throw new Error("Split OFX exports by bank or card account.");
  const currency = currencyCode(currencies[0] || options.currency || "");
  if (options.currency && currency !== currencyCode(options.currency))
    throw new Error("The selected currency disagrees with OFX CURDEF.");
  const chunks = [
    ...text.matchAll(
      /<STMTTRN\b[^>]*>([\s\S]*?)(?:<\/STMTTRN>|(?=<STMTTRN\b|<\/BANKTRANLIST>))/gi,
    ),
  ];
  if (!chunks.length)
    throw new Error(
      "No OFX transactions found. Choose an OFX/QFX statement export.",
    );
  if (chunks.length > MAX_LINES)
    throw new Error("Split statements into at most 10,000 transaction rows.");
  const result: StatementImport = {
    format: "OFX",
    source_ref: options.source_ref,
    lines: [],
    issues: [NOTICE],
    partial: false,
  };
  const ids = new Set<string>();
  chunks.forEach((match, index) => {
    try {
      const body = match[1]!;
      const rawDate = tag(body, "DTPOSTED");
      if (!/^\d{8}(?:\d{6}(?:\.\d+)?(?:\[[^\]]+\])?)?$/.test(rawDate))
        throw new Error("Check OFX posting date.");
      const transactionDate = date(
        `${rawDate.slice(0, 4)}-${rawDate.slice(4, 6)}-${rawDate.slice(6, 8)}`,
      );
      const parsed = money(tag(body, "TRNAMT"));
      if (parsed.direction || parsed.currency || !parsed.value)
        throw new Error("OFX amounts must be nonzero signed decimals.");
      const direction = parsed.value < 0n ? "DEBIT" : "CREDIT";
      const providerId = tag(body, "FITID");
      const issues: string[] = [];
      if (!providerId)
        issues.push(
          "OFX FITID is missing. Check against the original to avoid duplicates.",
        );
      else if (ids.has(providerId))
        issues.push(
          "Duplicate OFX FITID. Do not count this transaction twice.",
        );
      if (providerId) ids.add(providerId);
      result.lines.push({
        id: `${options.source_ref}#transaction=${index + 1}`,
        source_ref: options.source_ref,
        source_line: index + 1,
        date: transactionDate,
        description:
          [tag(body, "NAME"), tag(body, "MEMO")].filter(Boolean).join(" · ") ||
          tag(body, "TRNTYPE") ||
          "Transaction",
        reference: tag(body, "REFNUM") || tag(body, "CHECKNUM"),
        currency,
        amount: render(parsed.value < 0n ? -parsed.value : parsed.value),
        direction,
        provider_id: providerId,
        raw: match[0],
        reviewed: false,
        business_purpose: "UNCONFIRMED",
        issues,
      });
    } catch (error) {
      result.issues.push(
        `Transaction ${index + 1}: ${error instanceof Error ? error.message : "Check this transaction."}`,
      );
      result.partial = true;
    }
  });
  return result;
}
function parseText(
  text: string,
  options: StatementImportOptions,
): StatementImport {
  if (options.delimiter) return parseCsv(text, options);
  // A complete alert is evidence for one transaction only; it is never called a statement.
  const value = text.replace(/\s+/g, " ");
  const amounts = [
    ...value.matchAll(
      /\b(INR|USD|EUR|GBP|AUD|CAD)\s*([\d,]+(?:\.\d{1,4})?)(?!\d|\.\d)/gi,
    ),
  ];
  const dates = [
    ...value.matchAll(
      /\b(?:\d{4}-\d{2}-\d{2}|\d{1,2}[- /][A-Za-z]{3}[- /]\d{4}|\d{1,2}[/-]\d{1,2}[/-]\d{4})\b/g,
    ),
  ];
  const debit = /\b(spent|charged|debited|purchase(?:d)?|payment of)\b/i.test(
    value,
  );
  const credit = /\b(refund(?:ed)?|credited|reversed)\b/i.test(value);
  if (amounts.length !== 1 || dates.length !== 1 || debit === credit)
    throw new Error(
      "This text needs a transaction table or one clear card alert with amount, currency, date and debit/credit wording. Upload CSV/OFX or choose columns instead.",
    );
  const transactionDate = date(dates[0]![0], options.date_order);
  const currency = currencyCode(amounts[0]![1]!);
  if (options.currency && currencyCode(options.currency) !== currency)
    throw new Error("The selected currency disagrees with the alert.");
  const amount = money(amounts[0]![2]!).value;
  if (amount <= 0n) throw new Error("Check the alert amount.");
  const merchant = value
    .match(
      /\b(?:at|merchant\s*:)\s+(.+?)(?=\s+(?:on|dated|using|with|card|ref(?:erence)?)\b|[.;]|$)/i,
    )?.[1]
    ?.trim();
  const reference =
    value.match(
      /\b(?:ref(?:erence)?|transaction id)\s*[:#]?\s*([A-Za-z0-9_-]{4,})/i,
    )?.[1] ?? "";
  return {
    format: "TEXT",
    source_ref: options.source_ref,
    partial: true,
    issues: [
      NOTICE,
      "A card alert is partial evidence, not a complete statement. Holds, failures and reversals need checking.",
    ],
    lines: [
      {
        id: `${options.source_ref}#alert=1`,
        source_ref: options.source_ref,
        source_line: 1,
        date: transactionDate,
        description: merchant || value.slice(0, 200),
        reference,
        currency,
        amount: render(amount),
        direction: debit ? "DEBIT" : "CREDIT",
        provider_id: "",
        raw: text,
        reviewed: false,
        business_purpose: "UNCONFIRMED",
        issues: /\b(failed|declined|validation|hold|authori[sz]ation)\b/i.test(
          value,
        )
          ? [
              "This may be a failed payment or authorization hold; confirm settlement.",
            ]
          : [],
      },
    ],
  };
}
export function parseStatement(
  text: string,
  options: StatementImportOptions,
): StatementImport {
  if (!["CSV", "OFX", "TEXT"].includes(options.format))
    throw new Error("Choose CSV, OFX or extracted text.");
  if (!options.source_ref.trim() || options.source_ref.length > 512)
    throw new Error("Retain the original source reference before parsing.");
  if (text.length > MAX_TEXT)
    throw new Error("Split extracted statements into text files under 2 MiB.");
  if (!text.trim()) throw new Error("This statement has no readable text.");
  if (options.format === "CSV") return parseCsv(text, options);
  if (options.format === "OFX") return parseOfx(text, options);
  return parseText(text, options);
}

/** Reconstruct bounded tables from the lexical XLSX extraction without using formula caches.
 * Original sheet row numbers survive normalization, including sparse sheets. */
export function xlsxStatementTables(
  text: string,
  headerRow = 1,
): Array<{ name: string; csv: string; issues: string[] }> {
  if (
    text.length > MAX_TEXT ||
    !Number.isInteger(headerRow) ||
    headerRow < 1 ||
    headerRow > 1_048_576
  )
    throw new Error(
      "Choose a valid XLSX heading row and a bounded extraction.",
    );
  const sheets: Array<{
    name: string;
    rows: Map<number, Map<number, string>>;
    formulaRows: Set<number>;
  }> = [];
  let current: (typeof sheets)[number] | undefined;
  for (const line of text.split(/\r?\n/)) {
    const sheet = /^\[Sheet: (.+)\]$/.exec(line);
    if (sheet) {
      if (sheets.length >= 32 || sheets.some((item) => item.name === sheet[1]))
        throw new Error("Split large workbooks or use unique sheet names.");
      current = { name: sheet[1]!, rows: new Map(), formulaRows: new Set() };
      sheets.push(current);
      continue;
    }
    const cell = /^([A-Z]{1,4})(\d{1,7})\t(.*)$/.exec(line);
    if (!current || !cell) continue;
    const row = Number(cell[2]);
    const column = [...cell[1]!].reduce(
      (index, char) => index * 26 + char.charCodeAt(0) - 64,
      0,
    );
    if (column > 128 || row < 1 || row > 1_048_576)
      throw new Error(
        "Choose a bank export with at most 128 columns and valid sheet rows.",
      );
    if (!current.rows.has(row)) current.rows.set(row, new Map());
    if (current.rows.size > MAX_LINES + 1)
      throw new Error("Split sheets into at most 10,000 transaction rows.");
    const cells = current.rows.get(row)!;
    if (cells.has(column))
      throw new Error("Duplicate XLSX cell addresses need review.");
    cells.set(column, cell[3]!);
    if (/^\[formula:/i.test(cell[3]!)) current.formulaRows.add(row);
  }
  if (!sheets.length)
    throw new Error("No sheet/address data was found in this XLSX extraction.");
  const quote = (value: string) => `"${value.replaceAll('"', '""')}"`;
  return sheets.map((sheet) => {
    const heading = sheet.rows.get(headerRow);
    if (!heading || sheet.formulaRows.has(headerRow))
      return {
        name: sheet.name,
        csv: "",
        issues: [
          `Sheet ${sheet.name}: choose the heading row containing column names (without formulas).`,
        ],
      };
    const width = Math.max(...heading.keys());
    const headers = Array.from(
      { length: width },
      (_, index) => heading.get(index + 1) || `Column ${index + 1}`,
    );
    const issues: string[] = [];
    const output = [["Source row", ...headers].map(quote).join(",")];
    for (const [row, cells] of [...sheet.rows.entries()].sort(
      ([a], [b]) => a - b,
    )) {
      if (row <= headerRow) continue;
      if (sheet.formulaRows.has(row)) {
        issues.push(
          `Sheet ${sheet.name}, row ${row}: formula values are unverified and this row was excluded.`,
        );
        continue;
      }
      if ([...cells.keys()].some((column) => column > width)) {
        issues.push(
          `Sheet ${sheet.name}, row ${row}: cells extend beyond the heading; this row was excluded.`,
        );
        continue;
      }
      output.push(
        [
          String(row),
          ...Array.from(
            { length: width },
            (_, index) => cells.get(index + 1) || "",
          ),
        ]
          .map(quote)
          .join(","),
      );
    }
    return { name: sheet.name, csv: output.join("\n"), issues };
  });
}

export interface StatementDocument {
  source_ref: string;
  invoice_number: string;
  document_date: string;
  counterparty: string;
  kind: "SALE" | "PURCHASE" | "SALE_CREDIT" | "PURCHASE_CREDIT";
  currency: string;
  taxable_amount: string;
  cgst: string;
  sgst: string;
  igst: string;
  cess: string;
  excluded?: boolean;
}
export interface StatementMatch {
  line_id: string;
  status: "UNMATCHED" | "CANDIDATE" | "AMBIGUOUS";
  candidates: Array<{
    source_ref: string;
    invoice_number: string;
    evidence: string[];
  }>;
  issues: string[];
  confirmed: false;
}
const compact = (value: string) =>
  value.toUpperCase().replace(/[^A-Z0-9]/g, "");
const merchantWords = (value: string) =>
  value
    .toUpperCase()
    .split(/[^A-Z0-9]+/)
    .filter(
      (word) =>
        word.length >= 4 &&
        ![
          "LIMITED",
          "PRIVATE",
          "PAYMENT",
          "PURCHASE",
          "INDIA",
          "SERVICES",
          "TECHNOLOGIES",
        ].includes(word),
    );
/** Exact amount + currency + direction + nearby date, plus merchant/reference evidence.
 * Every result is a proposal for human review; amount alone never creates a match. */
export function reconcileStatement(
  lines: StatementLine[],
  documents: StatementDocument[],
  windowDays = 7,
): StatementMatch[] {
  if (!Number.isInteger(windowDays) || windowDays < 0 || windowDays > 90)
    throw new Error("Use a matching window between 0 and 90 days.");
  if (lines.length > MAX_LINES || documents.length > 1000)
    throw new Error("Split large reconciliation batches.");
  return lines.map((line) => {
    const candidates: StatementMatch["candidates"] = [];
    const issues = [...line.issues];
    if (!issues.length) {
      for (const document of documents) {
        if (document.excluded || !document.source_ref) continue;
        try {
          const expectedDirection = ["PURCHASE", "SALE_CREDIT"].includes(
            document.kind,
          )
            ? "DEBIT"
            : "CREDIT";
          const total = [
            document.taxable_amount,
            document.cgst,
            document.sgst,
            document.igst,
            document.cess,
          ].reduce((sum, component) => {
            const parsed = exact(component);
            if (parsed < 0n) throw new Error("Negative document component");
            return sum + parsed;
          }, 0n);
          if (
            line.direction !== expectedDirection ||
            currencyCode(document.currency) !== line.currency ||
            total !== exact(line.amount)
          )
            continue;
          const days =
            Math.abs(
              new Date(`${date(line.date)}T00:00:00Z`).getTime() -
                new Date(`${date(document.document_date)}T00:00:00Z`).getTime(),
            ) / 86400000;
          if (days > windowDays) continue;
          const evidence = [
            "Exact amount and currency",
            "Direction agrees",
            `Document date within ${windowDays} days`,
          ];
          const reference = compact(document.invoice_number);
          const haystack = compact(`${line.reference} ${line.description}`);
          const referenceMatches =
            reference.length >= 4 && haystack.includes(reference);
          const merchantMatches = merchantWords(document.counterparty).some(
            (word) => merchantWords(line.description).includes(word),
          );
          if (!referenceMatches && !merchantMatches) continue;
          if (referenceMatches)
            evidence.push("Invoice reference appears in payment evidence");
          if (merchantMatches) evidence.push("Merchant name overlaps");
          candidates.push({
            source_ref: document.source_ref,
            invoice_number: document.invoice_number,
            evidence,
          });
        } catch {
          /* Incomplete/malformed invoices cannot become match candidates. */
        }
      }
    }
    if (!candidates.length)
      issues.push(
        "No supported invoice match. Check missing invoices, settlement date, fees, split payments or currency conversion.",
      );
    else if (candidates.length > 1)
      issues.push(
        "Several invoices have the same supporting evidence. Choose the original invoice; do not auto-match.",
      );
    else
      issues.push(
        "Confirm business purpose and settlement against the original documents. This match does not establish GST credit.",
      );
    return {
      line_id: line.id,
      status:
        candidates.length === 0
          ? "UNMATCHED"
          : candidates.length === 1
            ? "CANDIDATE"
            : "AMBIGUOUS",
      candidates,
      issues,
      confirmed: false,
    };
  });
}

/** An arithmetic assertion only. The caller must establish complete, nonduplicated coverage. */
export function checkStatementBalance(
  lines: StatementLine[],
  opening: string,
  closing: string,
  currency: string,
): {
  balanced: boolean;
  calculated_closing: string;
  difference: string;
  issues: string[];
} {
  const selected = currencyCode(currency);
  if (lines.some((line) => line.currency !== selected || line.issues.length))
    throw new Error(
      "Resolve currency and transaction issues before checking balances.",
    );
  const providerIds = lines.map((line) => line.provider_id).filter(Boolean);
  if (
    new Set(providerIds).size !== providerIds.length ||
    new Set(lines.map((line) => line.id)).size !== lines.length
  )
    throw new Error(
      "Resolve duplicate transaction IDs before checking balances.",
    );
  let calculated = exact(opening);
  for (const line of lines) {
    const amount = exact(line.amount);
    if (amount <= 0n || !["CREDIT", "DEBIT"].includes(line.direction))
      throw new Error(
        "Check transaction amounts and directions before checking balances.",
      );
    calculated += (line.direction === "CREDIT" ? 1n : -1n) * amount;
  }
  const difference = calculated - exact(closing);
  return {
    balanced: difference === 0n,
    calculated_closing: render(calculated),
    difference: render(difference),
    issues: [
      "Arithmetic agreement does not establish complete statement coverage or GST eligibility. Card liability statements may use the opposite balance sign.",
    ],
  };
}
