//! Reading a bank statement as people get it: the text of a PDF or a photo, or
//! the rows of a spreadsheet. No model is asked. A line is a date, words and
//! figures; the running balance says which way the money went and proves that
//! nothing was missed or misread. Amounts are exact: whole numbers of
//! ten-thousandths, never floats. What cannot be read is counted, not guessed.

export interface ReadPayment {
  /** ISO day. */
  date: string;
  /** Money out is negative in `signed`, never here: an exact positive amount. */
  amount: string;
  direction: "IN" | "OUT";
  /** What the bank wrote, on one line. */
  description: string;
  /** Whom it was to or from, taken out of the bank's words. */
  payee: string;
  reference: string;
  /** The balance after it, signed; "" when the statement has none. */
  balance: string;
  /** False when the balance before, this amount and the balance after do not
   * add up. */
  proven: boolean;
}

export interface StatementReading {
  /** Oldest first. */
  payments: ReadPayment[];
  /** Every balance follows from the one before it. */
  addsUp: boolean;
  /** Dated lines with a figure that could not be read. */
  unread: number;
  openingBalance: string;
  closingBalance: string;
  bank: string;
  /** The last four digits only. */
  accountLast4: string;
  currency: string;
}

const SCALE = 10_000n;
const MOST_LINES = 10_000;

const toUnits = (text: string): bigint | null => {
  const plain = text.replace(/[,\s₹$€£]/g, "");
  const found = /^(\d{1,18})(?:\.(\d{1,4}))?$/.exec(plain);
  if (!found) return null;
  return BigInt(found[1]!) * SCALE + BigInt((found[2] ?? "").padEnd(4, "0"));
};

const fromUnits = (units: bigint): string => {
  const sign = units < 0n ? "-" : "";
  const size = units < 0n ? -units : units;
  return `${sign}${size / SCALE}.${String(size % SCALE).padStart(4, "0")}`;
};

const abs = (units: bigint) => (units < 0n ? -units : units);

// ---------------------------------------------------------------------------
// dates
// ---------------------------------------------------------------------------

const MONTHS = "jan feb mar apr may jun jul aug sep oct nov dec".split(" ");
const DATE =
  /^(?:(\d{4})[-/.](\d{1,2})[-/.](\d{1,2})|(\d{1,2})[-/.](\d{1,2})[-/.](\d{4}|\d{2})|(\d{1,2})[-/ ]?([A-Za-z]{3})[a-z]*[-/ ,]*(\d{4}|\d{2}))(?![\d])/;

interface RawDate {
  iso?: string;
  /** Two numbers whose order the statement has to tell. */
  first?: number;
  second?: number;
  year?: number;
}

const fullYear = (text: string) =>
  text.length === 2 ? 2000 + Number(text) : Number(text);

const iso = (year: number, month: number, day: number): string | null => {
  const date = new Date(Date.UTC(year, month - 1, day));
  return date.getUTCFullYear() === year &&
    date.getUTCMonth() === month - 1 &&
    date.getUTCDate() === day
    ? date.toISOString().slice(0, 10)
    : null;
};

/** A date at the start of `text`, and how much of the text it takes. */
function dateAt(text: string): { date: RawDate; length: number } | null {
  const found = DATE.exec(text);
  if (!found) return null;
  const length = found[0].length;
  if (found[1]) {
    const day = iso(Number(found[1]), Number(found[2]), Number(found[3]));
    return day ? { date: { iso: day }, length } : null;
  }
  if (found[4])
    return {
      date: {
        first: Number(found[4]),
        second: Number(found[5]),
        year: fullYear(found[6]!),
      },
      length,
    };
  const month = MONTHS.indexOf(found[8]!.toLowerCase());
  if (month < 0) return null;
  const day = iso(fullYear(found[9]!), month + 1, Number(found[7]));
  return day ? { date: { iso: day }, length } : null;
}

/** Day first, unless the dates only make sense the other way round. */
function settleDates(dates: readonly RawDate[]): (string | null)[] {
  const as = (dayFirst: boolean) =>
    dates.map((date) =>
      date.iso
        ? date.iso
        : dayFirst
          ? iso(date.year!, date.second!, date.first!)
          : iso(date.year!, date.first!, date.second!),
    );
  /** Impossible days, then turns: a statement runs one way through time. */
  const cost = (days: (string | null)[]) => {
    const known = days.filter((day): day is string => day !== null);
    let up = 0;
    let down = 0;
    for (let i = 1; i < known.length; i += 1) {
      if (known[i]! > known[i - 1]!) up += 1;
      if (known[i]! < known[i - 1]!) down += 1;
    }
    return (days.length - known.length) * 1000 + Math.min(up, down);
  };
  const dayFirst = as(true);
  const monthFirst = as(false);
  return cost(monthFirst) < cost(dayFirst) ? monthFirst : dayFirst;
}

// ---------------------------------------------------------------------------
// the words
// ---------------------------------------------------------------------------

const squash = (text: string) => text.replace(/\s+/g, " ").trim();

const NOT_A_NAME =
  /^(?:upi|neft|imps|rtgs|ach|nach|ecs|pos|atm|cr|dr|c|d|by|to|from|p2a|p2m|p2v|mb|ib|inb|net|txn|ref|payment|transfer|trf|tfr|collect|pay|request|sent|using|via|p|m|in|inr|na|null)$/i;

const properName = (text: string) =>
  text === text.toUpperCase() || text === text.toLowerCase()
    ? text
        .toLowerCase()
        .replace(
          /(^|[\s.&'-])([a-z])/g,
          (_, gap: string, letter: string) => `${gap}${letter.toUpperCase()}`,
        )
    : text;

/** Whom a payment was to or from. Banks write it between slashes or dashes,
 * among references and codes: the first part that reads like a name. */
export function payeeOf(description: string): string {
  const text = squash(description);
  if (/^int(?:erest)?\b[. ]*(?:pd|paid|cr|credit)/i.test(text))
    return "Interest";
  const parts = text
    .split(/[/|:*]|\s-\s|-(?=[A-Za-z]{2}|[A-Za-z]?\d|\s)/)
    .map((part) => squash(part.replace(/^[\s-]+|[\s-]+$/g, "")));
  if (
    /^(?:upi|neft|imps|rtgs|ach|nach|ecs|mb|ib|pos|bil|vps|ips)\b/i.test(text)
  )
    for (const part of parts) {
      // The channel can stand before the name in the same part ("POS 1234 CAFE").
      const words = part
        .split(" ")
        .filter(
          (word) =>
            !NOT_A_NAME.test(word.replace(/[^A-Za-z0-9]/g, "")) &&
            !/\d{3,}/.test(word),
        );
      const name = words.join(" ").replace(/@.*$/, "").trim();
      const letters = name.replace(/[^A-Za-z]/g, "");
      // Codes such as an IFSC or a bank's four letters are not names.
      if (
        letters.length >= 3 &&
        !/^[A-Z]{4}0/.test(part) &&
        !(name.toUpperCase() in BANKS)
      )
        return properName(name).slice(0, 120);
    }
  const plain = squash(
    text.replace(/[A-Z]*\d[\w-]{5,}/g, " ").replace(/[/|:*]+/g, " "),
  );
  return properName(plain || text).slice(0, 120);
}

function referenceIn(description: string): string {
  return (
    /\b(?:UPI|NEFT|IMPS|RTGS|CHQ|REF)[-:/ ]?([A-Z0-9]*\d{6,}[A-Z0-9]*)\b/i.exec(
      description,
    )?.[1] ??
    /\b(\d{9,})\b/.exec(description)?.[1] ??
    ""
  );
}

const BANKS: Record<string, string> = {
  KKBK: "Kotak Mahindra Bank",
  HDFC: "HDFC Bank",
  ICIC: "ICICI Bank",
  SBIN: "State Bank of India",
  UTIB: "Axis Bank",
  YESB: "Yes Bank",
  IDFB: "IDFC First Bank",
  INDB: "IndusInd Bank",
  PUNB: "Punjab National Bank",
  BARB: "Bank of Baroda",
  CNRB: "Canara Bank",
  UBIN: "Union Bank of India",
  BKID: "Bank of India",
  IOBA: "Indian Overseas Bank",
  IDIB: "Indian Bank",
  FDRL: "Federal Bank",
  RATN: "RBL Bank",
  AUBL: "AU Small Finance Bank",
  CBIN: "Central Bank of India",
  SIBL: "South Indian Bank",
  KVBL: "Karur Vysya Bank",
  DBSS: "DBS Bank",
  SCBL: "Standard Chartered",
  CITI: "Citibank",
  HSBC: "HSBC",
};

function aboutTheAccount(text: string) {
  // The bank's own code is in the heading; the ones in the lines are others'.
  const heading = text.slice(0, 6000);
  const code = /IFSC?\s*(?:Code|No)?[^A-Z0-9]{0,6}([A-Z]{4})0[A-Z0-9]{6}/i.exec(
    heading,
  )?.[1];
  const account =
    /(?:a\/c|acc(?:oun)?t)\s*(?:no|number|num)?\.?\s*[:#-]?\s*([Xx*\d][Xx*\d\s-]{4,24}\d)/i.exec(
      heading,
    )?.[1];
  const digits = account?.replace(/\D/g, "") ?? "";
  // No branch code: the bank's name, above the first payment, where every bank
  // named is this one.
  const lines = heading.split(/\r?\n/);
  const first = lines.findIndex(
    (line) =>
      dateAt(line.trim().replace(/^\d{1,5}[.)]?\s+(?=\d)/, "")) !== null,
  );
  const above = squash(
    lines.slice(0, first < 0 ? 20 : first).join(" "),
  ).toLowerCase();
  const named = Object.values(BANKS)
    .filter((name) => above.includes(name.toLowerCase()))
    // "Bank of India" is also inside "Union Bank of India".
    .sort((a, b) => b.length - a.length)[0];
  const currency = /\bcurrency\s*[:-]?\s*([A-Z]{3})\b/i.exec(heading)?.[1];
  return {
    bank: (code && BANKS[code.toUpperCase()]) || named || "",
    accountLast4: digits.length >= 4 ? digits.slice(-4) : "",
    currency: currency?.toUpperCase() ?? "",
  };
}

// ---------------------------------------------------------------------------
// from figures to payments
// ---------------------------------------------------------------------------

type Side = "IN" | "OUT";
interface RawLine {
  date: RawDate;
  words: string;
  reference: string;
  amount: bigint;
  /** What the statement itself says, when it does. */
  side: Side | null;
  balance: bigint | null;
}

const signedBy = (line: { amount: bigint }, side: Side) =>
  side === "IN" ? line.amount : -line.amount;

/** How many balances follow from the one before, read in this order. */
const agreeing = (lines: readonly RawLine[]) =>
  lines.reduce((count, line, at) => {
    const before = lines[at - 1]?.balance;
    return before != null &&
      line.balance != null &&
      abs(line.balance - before) === line.amount
      ? count + 1
      : count;
  }, 0);

function settle(
  raw: readonly RawLine[],
  unread: number,
  opening: bigint | null,
  about: ReturnType<typeof aboutTheAccount>,
): StatementReading {
  const days = settleDates(raw.map((line) => line.date));
  let dated = raw.map((line, at) => ({ line, day: days[at]! }));
  let missed = unread;
  const impossible = dated.filter(({ day }) => day === null).length;
  missed += impossible;
  dated = dated.filter(({ day }) => day !== null);
  // Newest first is as common as oldest first: the balances say which.
  const forwards = agreeing(dated.map(({ line }) => line));
  const reversed = [...dated].reverse();
  const backwards = agreeing(reversed.map(({ line }) => line));
  const lastDay = dated.at(-1)?.day ?? "";
  if (
    backwards > forwards ||
    (backwards === forwards && (dated[0]?.day ?? "") > lastDay)
  )
    dated = reversed;

  const payments: ReadPayment[] = [];
  let before = opening;
  let first: bigint | null = null;
  for (const { line, day } of dated) {
    const change =
      before !== null && line.balance !== null ? line.balance - before : null;
    const follows = change !== null && abs(change) === line.amount;
    const side: Side | null = follows
      ? change! > 0n
        ? "IN"
        : "OUT"
      : line.side;
    if (side === null) {
      missed += 1;
    } else {
      if (first === null && line.balance !== null)
        first = line.balance - signedBy(line, side);
      const description = squash(line.words) || "Bank payment";
      payments.push({
        date: day!,
        amount: fromUnits(line.amount),
        direction: side,
        description: description.slice(0, 500),
        payee: payeeOf(description),
        reference: line.reference || referenceIn(description),
        balance: line.balance === null ? "" : fromUnits(line.balance),
        // The first line has nothing before it to be checked against.
        proven: follows || (before === null && line.balance !== null),
      });
    }
    if (line.balance !== null) before = line.balance;
  }
  return {
    payments,
    addsUp:
      payments.length > 0 && missed === 0 && payments.every((p) => p.proven),
    unread: missed,
    openingBalance: first === null ? "" : fromUnits(first),
    closingBalance: before === null ? "" : fromUnits(before),
    ...about,
  };
}

// ---------------------------------------------------------------------------
// the text of a PDF or a photo
// ---------------------------------------------------------------------------

// Money has decimals: a reference or a year on its own never does.
const FIGURE =
  /([-+]?)\s?(?:₹|Rs\.?|INR)?\s?(\d{1,3}(?:,\d{2,3})*|\d+)\.(\d{2})(?!\d)\s*(?:\(?\s*(Cr|Dr|CR|DR|C|D)\b\.?\s*\)?)?/g;
/** Beside the date, or just before the figures, never inside the words. */
const VALUE_DATE =
  /^(?:\d{1,2}[-/.]\d{1,2}[-/.]\d{2,4}|\d{1,2}[- ][A-Za-z]{3}[- ]\d{2,4})\s+|(?<!to|from)\s+\d{1,2}[-/.]\d{1,2}[-/.]\d{2,4}$/gi;
const FURNITURE =
  /^(?:page\s*\d+|statement\s+(?:of|generated|summary)|date\s+(?:narration|description|particulars|transaction)|closing balance|opening balance|total\b|grand total|\*+|this is a (?:computer|system)|end of statement|continued|brought forward|carried forward|deposit\(cr\)|balance$)/i;

interface Figure {
  units: bigint;
  side: Side | null;
  at: number;
  end: number;
}

function figuresIn(text: string): Figure[] {
  return [...text.matchAll(FIGURE)].flatMap((found) => {
    const units = toUnits(`${found[2]}.${found[3]}`);
    if (units === null) return [];
    const mark = (found[4] ?? "").toUpperCase()[0];
    return [
      {
        units,
        side:
          mark === "C" || (!mark && found[1] === "+")
            ? ("IN" as const)
            : mark === "D" || (!mark && found[1] === "-")
              ? ("OUT" as const)
              : null,
        at: found.index,
        end: found.index + found[0].length,
      },
    ];
  });
}

/** The figures that end a line, with nothing but space between them. */
function tailOf(text: string): Figure[] {
  const found = figuresIn(text);
  const tail: Figure[] = [];
  let end = text.trimEnd().length;
  for (const figure of [...found].reverse()) {
    if (text.slice(figure.end, end).trim() !== "") break;
    tail.unshift(figure);
    end = figure.at;
  }
  return tail;
}

/** Reads the text of a statement. No payments at all means it is not one. */
export function readStatementText(text: string): StatementReading {
  const raw: RawLine[] = [];
  let unread = 0;
  let opening: bigint | null = null;
  const lines = text.split(/\r?\n/).map((line) => line.trim());

  interface Block {
    date: RawDate;
    parts: string[];
  }
  const blocks: Block[] = [];
  let open: Block | null = null;
  for (const line of lines) {
    if (line === "") continue;
    // A table can leave its number and date as dashes on this row.
    const start =
      /^(?:\d{0,2}[-–—\s]+)?(?:opening balance|b\/?f\b|balance (?:b\/?f|brought))/i.test(
        line,
      );
    if (start) {
      const figure = figuresIn(line).at(-1);
      if (figure && opening === null && blocks.length === 0)
        opening = figure.side === "OUT" ? -figure.units : figure.units;
      continue;
    }
    // A row can be numbered before its date.
    const numbered = /^\d{1,5}[.)]?\s+(?=\d)/.exec(line);
    const body =
      dateAt(line) === null && numbered ? line.slice(numbered[0].length) : line;
    const date = dateAt(body);
    if (date) {
      if (blocks.length >= MOST_LINES)
        throw new Error("Split this statement: it has over 10,000 lines.");
      open = { date: date.date, parts: [body.slice(date.length)] };
      blocks.push(open);
      continue;
    }
    if (FURNITURE.test(line)) {
      open = null;
      continue;
    }
    if (open && open.parts.length < 8) open.parts.push(line);
  }

  for (const { date, parts } of blocks) {
    // The figures end one of the block's lines; what follows is more words.
    const at = parts.findIndex((part) => tailOf(part).length >= 2);
    const single = at < 0 ? parts.findIndex((p) => tailOf(p).length === 1) : at;
    if (single < 0) continue;
    const tail = tailOf(parts[single]!);
    const words = squash(
      [
        ...parts.slice(0, single),
        parts[single]!.slice(0, tail[0]!.at),
        ...parts.slice(single + 1),
      ].join(" "),
    )
      // The value date, beside the date.
      .replace(VALUE_DATE, "");
    if (/^opening balance|^b\/?f\b|brought forward/i.test(words)) {
      const figure = tail.at(-1)!;
      if (raw.length === 0)
        opening = figure.side === "OUT" ? -figure.units : figure.units;
      continue;
    }
    if (/^closing balance/i.test(words)) continue;
    if (tail.length === 1) {
      // A figure and no balance: an amount only when the line says its side.
      if (tail[0]!.side === null) unread += 1;
      else
        raw.push({
          date,
          words,
          reference: "",
          amount: tail[0]!.units,
          side: tail[0]!.side,
          balance: null,
        });
      continue;
    }
    const balance = tail.at(-1)!;
    const amounts = tail.slice(0, -1).filter(({ units }) => units !== 0n);
    if (amounts.length !== 1) {
      unread += 1;
      continue;
    }
    raw.push({
      date,
      words,
      reference: "",
      amount: amounts[0]!.units,
      side:
        amounts[0]!.side ??
        // Withdrawal and deposit side by side, with the empty one as 0.00.
        (tail.length === 3 ? (tail[0]!.units !== 0n ? "OUT" : "IN") : null),
      balance: balance.side === "OUT" ? -balance.units : balance.units,
    });
  }
  return settle(raw, unread, opening, aboutTheAccount(text));
}

// ---------------------------------------------------------------------------
// the rows of a spreadsheet
// ---------------------------------------------------------------------------

type Column =
  | "date"
  | "words"
  | "reference"
  | "out"
  | "in"
  | "amount"
  | "side"
  | "balance";
const HEADINGS: readonly [Column, RegExp][] = [
  ["balance", /balance/i],
  ["side", /^(?:dr\s*\/?\s*cr|cr\s*\/?\s*dr|type|debit\s*\/\s*credit)$/i],
  ["out", /withdrawal|debit|paid out|money out|\bdr\b/i],
  ["in", /deposit|credit|paid in|money in|\bcr\b/i],
  ["amount", /amount/i],
  ["reference", /chq|cheque|ref|utr/i],
  ["words", /narration|description|particular|remark|details|transaction$/i],
  ["date", /date/i],
];

function headingsOf(row: readonly string[]): Map<Column, number> | null {
  const found = new Map<Column, number>();
  row.forEach((cell, at) => {
    const name = squash(cell);
    if (name === "" || name.length > 40) return;
    const column = HEADINGS.find(([, words]) => words.test(name))?.[0];
    // The first date is when it happened; a second is the value date.
    if (column && !found.has(column)) found.set(column, at);
  });
  return found.has("date") &&
    (found.has("amount") || found.has("out") || found.has("in"))
    ? found
    : null;
}

const cellDate = (cell: string): RawDate | null => {
  const found = dateAt(cell.trim());
  if (found) return found.date;
  // A spreadsheet's own day number, counted from 1900.
  const serial = /^(\d{5})(?:\.\d+)?$/.exec(cell.trim());
  if (!serial) return null;
  const day = new Date(Date.UTC(1899, 11, 30) + Number(serial[1]) * 86_400_000);
  return { iso: day.toISOString().slice(0, 10) };
};

const cellMoney = (
  cell: string,
): { units: bigint; side: Side | null } | null => {
  const text = squash(cell);
  const found =
    /^([-+(]?)\s*(?:₹|Rs\.?|INR)?\s*([\d,]+(?:\.\d+)?)\s*\)?\s*(?:\(?\s*(cr|dr)\.?\s*\)?)?$/i.exec(
      text,
    );
  if (!found) return null;
  // Spreadsheets hold 99.99 as 99.9899999999: money has two decimals.
  const [whole, part = ""] = found[2]!.replace(/,/g, "").split(".");
  const scaled = BigInt(whole || "0") * SCALE;
  const digits = part.padEnd(6, "0");
  const cents =
    part.length > 4
      ? BigInt(Math.round(Number(`0.${digits.slice(0, 6)}`) * 100)) * 100n
      : BigInt(part.padEnd(4, "0"));
  const mark = found[3]?.toLowerCase();
  return {
    units: scaled + cents,
    side:
      mark === "cr" || found[1] === "+"
        ? "IN"
        : mark === "dr" || found[1] === "-" || found[1] === "("
          ? "OUT"
          : null,
  };
};

/** Reads the rows of a sheet or a CSV, whatever stands above its headings. Null
 * when no row is headings for a date and an amount. */
export function readStatementRows(
  rows: readonly (readonly string[])[],
): StatementReading | null {
  const top = rows.slice(0, 60).findIndex((row) => headingsOf(row) !== null);
  if (top < 0) return null;
  const columns = headingsOf(rows[top]!)!;
  const raw: RawLine[] = [];
  let unread = 0;
  let opening: bigint | null = null;
  for (const row of rows.slice(top + 1)) {
    const cell = (column: Column) => row[columns.get(column) ?? -1] ?? "";
    const date = cellDate(cell("date"));
    const words = squash(cell("words"));
    const balance = cellMoney(cell("balance"));
    const signed =
      balance && (balance.side === "OUT" ? -balance.units : balance.units);
    if (/^opening balance|^b\/?f\b/i.test(words || squash(cell("date")))) {
      if (raw.length === 0) opening = signed;
      continue;
    }
    if (!date) continue;
    const out = cellMoney(cell("out"));
    const into = cellMoney(cell("in"));
    const one = cellMoney(cell("amount"));
    const said = squash(cell("side")).toLowerCase();
    const side: Side | null = /^c/.test(said)
      ? "IN"
      : /^d/.test(said)
        ? "OUT"
        : null;
    const line =
      out && out.units !== 0n
        ? { amount: out.units, side: "OUT" as const }
        : into && into.units !== 0n
          ? { amount: into.units, side: "IN" as const }
          : one && one.units !== 0n
            ? { amount: one.units, side: side ?? one.side }
            : null;
    if (!line) {
      unread += 1;
      continue;
    }
    if (raw.length >= MOST_LINES)
      throw new Error("Split this statement: it has over 10,000 lines.");
    raw.push({
      date,
      words,
      reference: squash(cell("reference")),
      balance: signed,
      ...line,
    });
  }
  return settle(
    raw,
    unread,
    opening,
    aboutTheAccount(
      rows
        .slice(0, top)
        .map((row) => row.join(" "))
        .join("\n"),
    ),
  );
}

/** The rows of each sheet, from the text the server takes out of a workbook:
 * a line for each cell, "B7", a tab, and what is in it. */
export function sheetRows(text: string): string[][][] {
  const sheets: string[][][] = [];
  for (const line of text.split(/\r?\n/)) {
    if (/^\[Sheet: .+\]$/.test(line)) {
      sheets.push([]);
      continue;
    }
    const cell = /^([A-Z]{1,3})(\d{1,7})\t(.*)$/.exec(line);
    const sheet = sheets.at(-1);
    if (!cell || !sheet) continue;
    const row = Number(cell[2]) - 1;
    const column =
      [...cell[1]!].reduce((at, c) => at * 26 + c.charCodeAt(0) - 64, 0) - 1;
    if (row > 20_000 || column > 127) continue;
    (sheet[row] ??= [])[column] = cell[3]!;
  }
  // Empty rows and cells are holes until here.
  return sheets.map((sheet) =>
    Array.from(sheet, (row) => Array.from(row ?? [], (cell) => cell ?? "")),
  );
}

// ---------------------------------------------------------------------------
// to the bank import
// ---------------------------------------------------------------------------

const quoted = (text: string) => `"${text.replace(/"/g, '""')}"`;

export const READING_COLUMNS = {
  date: "Date",
  payee: "Payee",
  description: "Description",
  reference: "Reference",
  debit: "Money out",
  credit: "Money in",
  id: "Line",
} as const;

/** The payments as the CSV the bank import reads. Where there is a balance, a
 * line's name is its day, amount and balance, which no other line shares and
 * another statement of the same days repeats: it is imported once. */
export function readingToCsv(reading: StatementReading): string {
  const seen = new Map<string, number>();
  const heading = Object.values(READING_COLUMNS).join(",");
  const lines = reading.payments.map((payment) => {
    const name = payment.balance
      ? `${payment.date}:${payment.direction}:${payment.amount}:${payment.balance}`
      : `${payment.date}:${payment.direction}:${payment.amount}:${payment.reference || payment.description}`;
    const again = seen.get(name) ?? 0;
    seen.set(name, again + 1);
    const amount = payment.amount.replace(/\.?0+$/, "");
    return [
      payment.date,
      quoted(payment.payee),
      quoted(payment.description),
      quoted(payment.reference),
      payment.direction === "OUT" ? amount : "",
      payment.direction === "IN" ? amount : "",
      quoted(again ? `${name}#${again + 1}` : name),
    ].join(",");
  });
  return `${heading}\n${lines.join("\n")}\n`;
}

/** What came in and what went out, exactly. */
export function readingTotals(reading: StatementReading): {
  moneyIn: string;
  moneyOut: string;
} {
  const total = (side: Side) =>
    fromUnits(
      reading.payments
        .filter((payment) => payment.direction === side)
        .reduce((sum, payment) => sum + toUnits(payment.amount)!, 0n),
    );
  return { moneyIn: total("IN"), moneyOut: total("OUT") };
}
